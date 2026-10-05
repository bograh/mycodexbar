use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::{Value, json};

use super::{check_account, parse_snapshot};
use crate::{Provider, Snapshot, Source, SourceError};

#[derive(Debug, Clone)]
pub struct Timeouts {
    pub init: Duration,
    pub request: Duration,
    pub kill_grace: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            init: Duration::from_secs(15),
            request: Duration::from_secs(10),
            kill_grace: Duration::from_secs(2),
        }
    }
}

/// Reads usage by spawning the user's own `codex app-server`. Codex owns authentication;
/// this never touches credential files.
#[derive(Debug, Clone)]
pub struct CodexAppServer {
    pub codex_path: String,
    pub timeouts: Timeouts,
}

impl CodexAppServer {
    pub fn new(codex_path: impl Into<String>) -> Self {
        CodexAppServer { codex_path: codex_path.into(), timeouts: Timeouts::default() }
    }
}

impl Source for CodexAppServer {
    fn provider(&self) -> Provider {
        Provider::Codex
    }

    fn fetch(&self) -> Result<Snapshot, SourceError> {
        let mut session = Session::spawn(&self.codex_path)?;
        let t = &self.timeouts;
        let result = (|| {
            let client_info = json!({
                "clientInfo": {
                    "name": "mycodexbar",
                    "title": "mycodexbar",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            });
            session.request(1, "initialize", client_info, t.init, "initialize")?;
            session.notify("initialized")?;
            let account = session.request(2, "account/read", json!({}), t.request, "account/read")?;
            check_account(&account)?;
            let limits = session.request(3, "account/rateLimits/read", json!({}), t.request, "account/rateLimits/read")?;
            parse_snapshot(Some(&account), &limits, Utc::now())
        })();
        session.shutdown(t.kill_grace);
        result
    }
}

struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl Session {
    fn spawn(codex_path: &str) -> Result<Self, SourceError> {
        let mut child = Command::new(codex_path)
            .args(["-s", "read-only", "-a", "never", "app-server"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| match e.kind() {
                ErrorKind::NotFound => SourceError::NotInstalled,
                _ => SourceError::Io(format!("spawn {codex_path}: {e}")),
            })?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let stdin = child.stdin.take();
        let (tx, rx) = mpsc::channel();
        // Reader thread ends when the child's stdout closes or the receiver is dropped.
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Session { child, stdin, lines: rx })
    }

    fn send(&mut self, msg: &Value) -> Result<(), SourceError> {
        let stdin = self.stdin.as_mut().ok_or_else(|| SourceError::Io("codex stdin closed".into()))?;
        writeln!(stdin, "{msg}")
            .and_then(|()| stdin.flush())
            .map_err(|e| SourceError::Io(format!("write to codex: {e}")))
    }

    fn notify(&mut self, method: &str) -> Result<(), SourceError> {
        self.send(&json!({ "method": method, "params": {} }))
    }

    fn request(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        timeout: Duration,
        phase: &'static str,
    ) -> Result<Value, SourceError> {
        self.send(&json!({ "method": method, "id": id, "params": params }))?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(remaining) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => return Err(SourceError::Timeout(phase)),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(SourceError::ProtocolDrift(format!("codex exited during {phase}")));
                }
            };
            // Skip notifications, other responses, and anything that isn't JSON.
            let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
            if msg.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(err) = msg.get("error") {
                return Err(classify_error(err));
            }
            return msg
                .get("result")
                .cloned()
                .ok_or_else(|| SourceError::ProtocolDrift(format!("{phase}: response without result")));
        }
    }

    /// Close stdin, then escalate SIGTERM → SIGKILL so no child outlives the fetch.
    fn shutdown(mut self, grace: Duration) {
        drop(self.stdin.take());
        if wait_for_exit(&mut self.child, grace) {
            return;
        }
        // SAFETY: plain kill(2) on our own child's pid; it has not been reaped yet.
        unsafe {
            libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM);
        }
        if wait_for_exit(&mut self.child, grace) {
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_for_exit(child: &mut Child, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return true,
            Ok(None) if Instant::now() >= deadline => return false,
            Ok(None) => thread::sleep(Duration::from_millis(25)),
        }
    }
}

fn classify_error(err: &Value) -> SourceError {
    let message = err.get("message").and_then(Value::as_str).unwrap_or("unknown error");
    let lower = message.to_lowercase();
    if lower.contains("not logged in") || lower.contains("login") || lower.contains("unauthorized") {
        SourceError::NotLoggedIn
    } else {
        SourceError::ProtocolDrift(format!("server error: {message}"))
    }
}
