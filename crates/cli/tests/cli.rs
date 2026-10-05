use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    /// A temp cache dir plus a config pointing codex_path at the given program.
    fn new(codex_path: &str) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let env = Env { dir };
        env.set_codex_path(codex_path);
        env
    }

    fn set_codex_path(&self, codex_path: &str) {
        std::fs::write(self.config(), format!("codex_path = {codex_path:?}\n")).unwrap();
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config.toml")
    }

    fn cache(&self) -> PathBuf {
        self.dir.path().join("cache")
    }

    fn run(&self, args: &[&str], stdin: &[u8]) -> Output {
        use std::io::Write;
        let mut child = Command::new(env!("CARGO_BIN_EXE_mycodexbar"))
            .args(args)
            .env("MYCODEXBAR_CONFIG", self.config())
            .env("MYCODEXBAR_CACHE_DIR", self.cache())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Ignore EPIPE: commands like `status` may exit without reading stdin.
        let _ = child.stdin.take().unwrap().write_all(stdin);
        child.wait_with_output().unwrap()
    }
}

fn fake_codex() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../core/tests/fixtures/fake-codex.sh")
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn status_shows_codex_and_missing_claude() {
    let env = Env::new(&fake_codex());
    let out = env.run(&["status"], b"");
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("Codex (free)"), "{text}");
    assert!(text.contains("Monthly") && text.contains("39%"), "{text}");
    assert!(text.contains("Claude: no data yet"), "{text}");
}

#[test]
fn bare_invocation_defaults_to_status() {
    let env = Env::new(&fake_codex());
    assert!(stdout(&env.run(&[], b"")).contains("Codex (free)"));
}

#[test]
fn status_json_is_machine_readable() {
    let env = Env::new(&fake_codex());
    let out = env.run(&["status", "--json"], b"");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v[0]["provider"], "codex");
    assert_eq!(v[0]["snapshot"]["plan"], "free");
    assert!(v[0]["error"].is_null());
    assert_eq!(v[1]["provider"], "claude");
    assert!(v[1]["snapshot"].is_null());
    assert!(v[1]["error"].as_str().unwrap().contains("no data yet"));
}

#[test]
fn waybar_prints_one_json_line() {
    let env = Env::new(&fake_codex());
    let out = env.run(&["waybar"], b"");
    assert!(out.status.success());
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 1, "{text}");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["text"], "Cx 39%");
    assert_eq!(v["class"], "ok");
}

#[test]
fn recent_codex_cache_is_reused_unless_refresh() {
    let env = Env::new(&fake_codex());
    assert!(env.run(&["status"], b"").status.success());
    env.set_codex_path("/nonexistent/codex");
    assert!(stdout(&env.run(&["status"], b"")).contains("39%"));
    let forced = stdout(&env.run(&["status", "--refresh"], b""));
    assert!(forced.contains("Codex: `codex` not found"), "{forced}");
}

#[test]
fn status_fails_when_no_provider_has_data() {
    let env = Env::new("/nonexistent/codex");
    assert_eq!(env.run(&["status"], b"").status.code(), Some(1));
    assert_eq!(env.run(&["waybar"], b"").status.code(), Some(0));
}

const PAYLOAD: &[u8] = include_bytes!("../../core/tests/fixtures/claude_statusline.json");

#[test]
fn bridge_saves_snapshot_and_prints_compact_line() {
    let env = Env::new("/nonexistent/codex");
    let out = env.run(&["claude-statusline"], PAYLOAD);
    assert!(out.status.success());
    assert_eq!(stdout(&out).trim_end(), "5h 42% · W 15%");
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(env.cache().join("claude.json")).unwrap()).unwrap();
    assert_eq!(saved["windows"][0]["used_percent"], 42.4);
    // and the status command now shows Claude
    assert!(stdout(&env.run(&["status"], b"")).contains("Claude"));
}

#[test]
fn bridge_without_rate_limits_keeps_old_snapshot() {
    let env = Env::new("/nonexistent/codex");
    env.run(&["claude-statusline"], PAYLOAD);
    let out = env.run(&["claude-statusline"], br#"{"model":{"id":"x"}}"#);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "");
    assert!(env.cache().join("claude.json").exists());
}

#[test]
fn bridge_passes_stdin_to_wrapped_command() {
    let env = Env::new("/nonexistent/codex");
    let out = env.run(&["claude-statusline", "--", "cat"], PAYLOAD);
    assert!(out.status.success());
    assert_eq!(out.stdout, PAYLOAD);
    assert!(env.cache().join("claude.json").exists());
}

#[test]
fn bridge_never_fails() {
    let env = Env::new("/nonexistent/codex");
    for args in [
        vec!["claude-statusline", "--", "false"],
        vec!["claude-statusline", "--", "/nonexistent/statusline"],
        vec!["claude-statusline"],
    ] {
        let out = env.run(&args, b"garbage");
        assert_eq!(out.status.code(), Some(0), "{args:?}");
    }
}
