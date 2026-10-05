use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use mycodexbar_core::codex::{CodexAppServer, Timeouts};
use mycodexbar_core::{Provider, Source, SourceError};

fn fake_codex() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fake-codex.sh")
        .to_string_lossy()
        .into_owned()
}

const MODES: [&str; 5] = ["ok", "hang", "error", "noisy", "logged_out"];

/// Writes one wrapper script per mode, all before any test spawns a child. Writing an
/// executable while another thread forks can leak the write fd into that child and make
/// exec fail with ETXTBSY ("Text file busy").
fn wrappers() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("mycodexbar-fake-codex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for mode in MODES {
            let path = dir.join(format!("{mode}.sh"));
            std::fs::write(&path, format!("#!/bin/sh\nFAKE_CODEX_MODE={mode} exec {} \"$@\"\n", fake_codex()))
                .unwrap();
            std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        dir
    })
}

/// Runs the fake server in the given mode; the mode env var is scoped to that child.
fn source(mode: &str) -> CodexAppServer {
    assert!(MODES.contains(&mode), "unknown fake mode {mode}");
    let wrapper = wrappers().join(format!("{mode}.sh"));
    let mut s = CodexAppServer::new(wrapper.to_string_lossy());
    s.timeouts = Timeouts {
        init: Duration::from_millis(1500),
        request: Duration::from_millis(1500),
        kill_grace: Duration::from_millis(200),
    };
    s
}

#[test]
fn fetches_snapshot_from_app_server() {
    let src = source("ok");
    assert_eq!(src.provider(), Provider::Codex);
    let snap = src.fetch().unwrap();
    assert_eq!(snap.plan.as_deref(), Some("free"));
    assert_eq!(snap.windows[0].label, "Monthly");
    assert_eq!(snap.windows[0].used_percent, 39.0);
}

#[test]
fn ignores_notifications_and_garbage_lines() {
    let snap = source("noisy").fetch().unwrap();
    assert_eq!(snap.windows.len(), 1);
}

#[test]
fn server_error_is_reported() {
    let err = source("error").fetch().unwrap_err();
    assert!(matches!(&err, SourceError::ProtocolDrift(m) if m.contains("backend unavailable")), "{err:?}");
}

#[test]
fn logged_out_is_reported() {
    assert_eq!(source("logged_out").fetch().unwrap_err(), SourceError::NotLoggedIn);
}

#[test]
fn hang_times_out_and_kills_child() {
    let started = Instant::now();
    let err = source("hang").fetch().unwrap_err();
    assert_eq!(err, SourceError::Timeout("initialize"));
    assert!(started.elapsed() < Duration::from_secs(5), "took {:?}", started.elapsed());
}

#[test]
fn missing_binary_is_not_installed() {
    let err = CodexAppServer::new("/nonexistent/codex").fetch().unwrap_err();
    assert_eq!(err, SourceError::NotInstalled);
}
