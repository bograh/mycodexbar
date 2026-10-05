# mycodexbar v1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Linux Rust tool that shows Codex and Claude Code plan-usage limits as a CLI and Waybar module, a Claude statusline bridge, and a StatusNotifierItem tray icon, without touching any provider credentials.

**Architecture:** A Cargo workspace with three crates. `mycodexbar-core` holds the model, the two sources (Codex via `codex app-server` JSON-RPC, Claude via a snapshot file written by the statusline bridge), the cache, the config, and pure rendering helpers. `mycodexbar` (cli) and `mycodexbar-tray` (ksni) are thin frontends over core. All I/O is synchronous: std processes and threads, no async runtime in core.

**Tech Stack:** Rust 2024 edition, serde/serde_json, chrono, thiserror, dirs, toml, clap 4, libc (SIGTERM), ksni 0.3 (`blocking` feature), tempfile (tests).

**Spec:** `docs/superpowers/specs/2026-10-05-mycodexbar-design.md`

## Global Constraints

- Never read, write, or store provider credentials (`~/.codex/auth.json`, `~/.claude/.credentials.json`, keyrings, cookies).
- Codex is accessed only by spawning `<codex_path> -s read-only -a never app-server` and speaking newline-delimited JSON-RPC (no `jsonrpc` field).
- Claude data comes only from the statusline JSON on stdin of `mycodexbar claude-statusline`. No network calls to Anthropic.
- No PTY scraping, no web dashboards, no undocumented endpoints.
- Codex refresh interval: default 300 s, clamped to at least 60 s. One-shot CLI reuses a cached Codex snapshot younger than 60 s unless `--refresh` is passed.
- Timeouts: `initialize` 15 s, other requests 10 s. Kill sequence: close stdin, wait 2 s, SIGTERM, wait 2 s, SIGKILL.
- Staleness: Codex > 15 min, Claude > 30 min → show "as of <age>". A window with `resets_at` in the past → "reset — awaiting data".
- Waybar classes: `ok` < 70, `warn` 70–89, `crit` ≥ 90.
- Cache: `$MYCODEXBAR_CACHE_DIR` or `$XDG_CACHE_HOME/mycodexbar/` (default `~/.cache/mycodexbar/`), files `codex.json` and `claude.json`, atomic writes, mode 0600.
- Config: `$MYCODEXBAR_CONFIG` or `~/.config/mycodexbar/config.toml`; keys `refresh_secs`, `providers`, `codex_path`; defaults when absent.
- The bridge always exits 0 and never prints errors to stdout.
- Account email and ID are never stored or displayed.

## File Structure

```
Cargo.toml                                  workspace + shared deps
crates/core/Cargo.toml
crates/core/src/lib.rs                      module wiring + re-exports
crates/core/src/error.rs                    SourceError
crates/core/src/model.rs                    Provider, Window, Credits, Snapshot, Source trait, window_label
crates/core/src/cache.rs                    cache_dir, save, load
crates/core/src/config.rs                   Config
crates/core/src/codex/mod.rs                re-exports
crates/core/src/codex/parse.rs              app-server JSON → Snapshot
crates/core/src/codex/rpc.rs                CodexAppServer (process + JSON-RPC session)
crates/core/src/claude.rs                   parse_statusline, ClaudeStatuslineFile
crates/core/src/render.rs                   countdown, age, provider_block, compact_line, waybar_json
crates/core/src/fetch.rs                    fetch_provider, fetch_all (cache-aware orchestration)
crates/core/tests/fixtures/*.json           protocol fixtures
crates/core/tests/fixtures/fake-codex.sh    fake app-server for tests
crates/core/tests/codex_rpc.rs              integration tests against fake-codex
crates/cli/Cargo.toml
crates/cli/src/main.rs                      clap commands: status, waybar, claude-statusline
crates/cli/tests/cli.rs                     end-to-end CLI tests
crates/tray/Cargo.toml
crates/tray/src/icon.rs                     ARGB pixmap rendering (pure)
crates/tray/src/main.rs                     ksni tray + refresh loop
README.md                                   install, setup, compliance notes
```

---

### Task 1: Workspace scaffold and core model

**Files:**
- Create: `Cargo.toml`, `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `crates/core/src/error.rs`, `crates/core/src/model.rs`

**Interfaces:**
- Produces:
  - `enum Provider { Codex, Claude }` with `name(self) -> &'static str` ("Codex"/"Claude"), `id(self) -> &'static str` ("codex"/"claude"), `stale_after(self) -> chrono::Duration`. Serde uses lowercase.
  - `struct Window { label: String, used_percent: f64, duration_mins: Option<u32>, resets_at: Option<DateTime<Utc>> }` with `Window::new(used_percent, duration_mins, resets_at)` and `has_reset(&self, now) -> bool`
  - `fn window_label(duration_mins: Option<u32>) -> String`
  - `struct Credits { has_credits: bool, unlimited: bool, balance: Option<String> }`
  - `struct Snapshot { provider, plan: Option<String>, windows: Vec<Window>, credits: Option<Credits>, fetched_at: DateTime<Utc>, source: String }` with `is_stale(&self, now) -> bool` and `max_used_percent(&self, now) -> Option<f64>`
  - `trait Source { fn provider(&self) -> Provider; fn fetch(&self) -> Result<Snapshot, SourceError>; }`
  - `enum SourceError { NotInstalled, NotLoggedIn, Timeout(&'static str), ProtocolDrift(String), NoData, Io(String) }`: Clone + PartialEq + Display

- [ ] **Step 1: Create workspace manifests**

`Cargo.toml`:
```toml
[workspace]
resolver = "3"
members = ["crates/core", "crates/cli", "crates/tray"]

[workspace.package]
version = "0.1.0"
edition = "2024"
license = "MIT"

[workspace.dependencies]
mycodexbar-core = { path = "crates/core" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
chrono = { version = "0.4", features = ["serde"] }
thiserror = "2"
dirs = "7"
toml = "1"
clap = { version = "4", features = ["derive"] }
libc = "0.2"
ksni = { version = "0.3", features = ["blocking"] }
tempfile = "3"
```

Since `cli` and `tray` don't exist yet, temporarily set `members = ["crates/core"]`. Tasks 7 and 9 add the others.

`crates/core/Cargo.toml`:
```toml
[package]
name = "mycodexbar-core"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
serde.workspace = true
serde_json.workspace = true
chrono.workspace = true
thiserror.workspace = true
dirs.workspace = true
toml.workspace = true
libc.workspace = true

[dev-dependencies]
tempfile.workspace = true
```

`crates/core/src/lib.rs`:
```rust
//! Core library for mycodexbar: usage model, data sources, cache, and rendering.

pub mod error;
pub mod model;

pub use error::SourceError;
pub use model::{Credits, Provider, Snapshot, Source, Window};
```

- [ ] **Step 2: Write `error.rs`**

```rust
use thiserror::Error;

/// Why a provider could not produce a snapshot. Rendered directly to users.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SourceError {
    #[error("`codex` not found; install the Codex CLI or set codex_path in config.toml")]
    NotInstalled,
    #[error("not logged in; run `codex login`")]
    NotLoggedIn,
    #[error("timed out during {0}")]
    Timeout(&'static str),
    #[error("unexpected response: {0}")]
    ProtocolDrift(String),
    #[error("no data yet; set up the Claude statusline bridge (see README)")]
    NoData,
    #[error("I/O error: {0}")]
    Io(String),
}
```

- [ ] **Step 3: Write failing tests at the bottom of `model.rs`**

Create `crates/core/src/model.rs` containing only the test module for now:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn t(secs: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(secs, 0).unwrap()
    }

    #[test]
    fn labels_known_and_derived_durations() {
        assert_eq!(window_label(Some(300)), "5h");
        assert_eq!(window_label(Some(10080)), "Weekly");
        assert_eq!(window_label(Some(43200)), "Monthly");
        assert_eq!(window_label(Some(2880)), "2d");
        assert_eq!(window_label(Some(120)), "2h");
        assert_eq!(window_label(Some(45)), "45m");
        assert_eq!(window_label(None), "Limit");
    }

    #[test]
    fn window_new_clamps_percent() {
        assert_eq!(Window::new(140.0, Some(300), None).used_percent, 100.0);
        assert_eq!(Window::new(-3.0, Some(300), None).used_percent, 0.0);
    }

    #[test]
    fn has_reset_only_when_reset_time_passed() {
        let w = Window::new(50.0, Some(300), Some(t(1000)));
        assert!(!w.has_reset(t(999)));
        assert!(w.has_reset(t(1000)));
        assert!(!Window::new(50.0, Some(300), None).has_reset(t(5000)));
    }

    fn snap(provider: Provider, fetched_at: DateTime<Utc>, windows: Vec<Window>) -> Snapshot {
        Snapshot { provider, plan: None, windows, credits: None, fetched_at, source: "test".into() }
    }

    #[test]
    fn staleness_thresholds_differ_per_provider() {
        let now = t(100_000);
        let codex = snap(Provider::Codex, now - Duration::minutes(16), vec![]);
        let claude = snap(Provider::Claude, now - Duration::minutes(16), vec![]);
        assert!(codex.is_stale(now));
        assert!(!claude.is_stale(now));
        assert!(snap(Provider::Claude, now - Duration::minutes(31), vec![]).is_stale(now));
    }

    #[test]
    fn max_used_percent_ignores_reset_windows() {
        let now = t(10_000);
        let s = snap(
            Provider::Codex,
            now,
            vec![
                Window::new(90.0, Some(300), Some(t(9_000))), // already reset
                Window::new(40.0, Some(10080), Some(t(20_000))),
            ],
        );
        assert_eq!(s.max_used_percent(now), Some(40.0));
        assert_eq!(snap(Provider::Codex, now, vec![]).max_used_percent(now), None);
    }

    #[test]
    fn provider_serializes_lowercase() {
        assert_eq!(serde_json::to_string(&Provider::Codex).unwrap(), "\"codex\"");
        assert_eq!(Provider::Claude.id(), "claude");
        assert_eq!(Provider::Claude.name(), "Claude");
    }
}
```

- [ ] **Step 4: Run tests to verify they fail**

Run: `cargo test -p mycodexbar-core`
Expected: compile errors (`window_label`, `Window`, `Snapshot`, `Provider` not found).

- [ ] **Step 5: Implement the model above the test module in `model.rs`**

```rust
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::SourceError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Codex,
    Claude,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::Codex => "Codex",
            Provider::Claude => "Claude",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Provider::Codex => "codex",
            Provider::Claude => "claude",
        }
    }

    /// Snapshots older than this are rendered as stale.
    pub fn stale_after(self) -> Duration {
        match self {
            Provider::Codex => Duration::minutes(15),
            Provider::Claude => Duration::minutes(30),
        }
    }
}

/// One rate-limit window, e.g. the 5-hour session or the weekly limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub label: String,
    pub used_percent: f64,
    pub duration_mins: Option<u32>,
    pub resets_at: Option<DateTime<Utc>>,
}

impl Window {
    pub fn new(used_percent: f64, duration_mins: Option<u32>, resets_at: Option<DateTime<Utc>>) -> Self {
        Window {
            label: window_label(duration_mins),
            used_percent: used_percent.clamp(0.0, 100.0),
            duration_mins,
            resets_at,
        }
    }

    /// True once the reset time has passed, i.e. the stored percentage is obsolete.
    pub fn has_reset(&self, now: DateTime<Utc>) -> bool {
        self.resets_at.is_some_and(|r| r <= now)
    }
}

pub fn window_label(duration_mins: Option<u32>) -> String {
    match duration_mins {
        None => "Limit".into(),
        Some(300) => "5h".into(),
        Some(10080) => "Weekly".into(),
        Some(43200) => "Monthly".into(),
        Some(m) if m % 1440 == 0 => format!("{}d", m / 1440),
        Some(m) if m % 60 == 0 => format!("{}h", m / 60),
        Some(m) => format!("{m}m"),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Credits {
    pub has_credits: bool,
    pub unlimited: bool,
    pub balance: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub provider: Provider,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    pub credits: Option<Credits>,
    pub fetched_at: DateTime<Utc>,
    pub source: String,
}

impl Snapshot {
    pub fn is_stale(&self, now: DateTime<Utc>) -> bool {
        now - self.fetched_at > self.provider.stale_after()
    }

    /// Highest usage among windows that have not reset yet.
    pub fn max_used_percent(&self, now: DateTime<Utc>) -> Option<f64> {
        self.windows
            .iter()
            .filter(|w| !w.has_reset(now))
            .map(|w| w.used_percent)
            .reduce(f64::max)
    }
}

/// A provider data source.
pub trait Source {
    fn provider(&self) -> Provider;
    fn fetch(&self) -> Result<Snapshot, SourceError>;
}
```

- [ ] **Step 6: Run tests to verify they pass**

Run: `cargo test -p mycodexbar-core`
Expected: 6 tests pass.

- [ ] **Step 7: Commit**

```bash
git add Cargo.toml Cargo.lock crates/core
git commit -m "feat(core): workspace scaffold and usage model"
```

---

### Task 2: Codex response parsing

**Files:**
- Create: `crates/core/src/codex/mod.rs`, `crates/core/src/codex/parse.rs`, `crates/core/tests/fixtures/codex_rate_limits_free.json`, `crates/core/tests/fixtures/codex_rate_limits_plus.json`, `crates/core/tests/fixtures/codex_account.json`
- Modify: `crates/core/src/lib.rs` (add `pub mod codex;`)

**Interfaces:**
- Consumes: `Snapshot`, `Window::new`, `Credits`, `Provider`, `SourceError` (Task 1)
- Produces:
  - `codex::parse_snapshot(account: Option<&serde_json::Value>, rate_limits: &serde_json::Value, fetched_at: DateTime<Utc>) -> Result<Snapshot, SourceError>`
  - `codex::check_account(account: &serde_json::Value) -> Result<(), SourceError>`

- [ ] **Step 1: Add fixtures**

`crates/core/tests/fixtures/codex_rate_limits_free.json`. This is the real codex-cli 0.155.1 response with `accountId` removed and `resetsAt` moved to 2100-01-01 (4102444800), so tests that compare against the current time never expire:
```json
{"ordinaryUsageAllowed":true,"rateLimits":{"limitId":"codex","limitName":null,"normalModelSlug":null,"primary":{"usedPercent":39,"windowDurationMins":43200,"resetsAt":4102444800},"secondary":null,"credits":{"hasCredits":false,"unlimited":false,"balance":null},"individualLimit":null,"spendControlReached":false,"planType":"free","rateLimitReachedType":null},"rateLimitsByLimitId":{"codex":{"limitId":"codex","limitName":null,"normalModelSlug":null,"primary":{"usedPercent":39,"windowDurationMins":43200,"resetsAt":4102444800},"secondary":null,"credits":{"hasCredits":false,"unlimited":false,"balance":null},"individualLimit":null,"spendControlReached":false,"planType":"free","rateLimitReachedType":null}},"rateLimitResetCredits":{"availableCount":0,"credits":[]},"rateLimitUpsell":null}
```

`crates/core/tests/fixtures/codex_rate_limits_plus.json` is synthetic. It has only `rateLimits`, two windows, a numeric balance, and no plan:
```json
{"rateLimits":{"limitId":"codex","primary":{"usedPercent":12.5,"windowDurationMins":300,"resetsAt":1793000000},"secondary":{"usedPercent":71,"windowDurationMins":10080,"resetsAt":1793500000},"credits":{"hasCredits":true,"unlimited":false,"balance":42},"futureField":{"x":1}},"rateLimitsByLimitId":null}
```

`crates/core/tests/fixtures/codex_account.json`:
```json
{"account":{"type":"chatgpt","email":"user@example.com","planType":"plus"},"requiresOpenaiAuth":true}
```

- [ ] **Step 2: Write failing tests**

`crates/core/src/codex/mod.rs`:
```rust
//! Codex provider: talks to the user's own `codex app-server` over JSON-RPC.

mod parse;

pub use parse::{check_account, parse_snapshot};
```

Add `pub mod codex;` to `crates/core/src/lib.rs` after `pub mod error;`.

`crates/core/src/codex/parse.rs` (test module only for now):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const FREE: &str = include_str!("../../tests/fixtures/codex_rate_limits_free.json");
    const PLUS: &str = include_str!("../../tests/fixtures/codex_rate_limits_plus.json");
    const ACCOUNT: &str = include_str!("../../tests/fixtures/codex_account.json");

    fn json(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    fn now() -> DateTime<Utc> {
        Utc.timestamp_opt(1_790_000_000, 0).unwrap()
    }

    #[test]
    fn parses_real_free_plan_response() {
        let s = parse_snapshot(None, &json(FREE), now()).unwrap();
        assert_eq!(s.provider, Provider::Codex);
        assert_eq!(s.plan.as_deref(), Some("free"));
        assert_eq!(s.windows.len(), 1);
        assert_eq!(s.windows[0].label, "Monthly");
        assert_eq!(s.windows[0].used_percent, 39.0);
        assert_eq!(s.windows[0].resets_at, Some(Utc.timestamp_opt(4_102_444_800, 0).unwrap()));
        assert_eq!(s.credits, Some(Credits { has_credits: false, unlimited: false, balance: None }));
        assert_eq!(s.source, "codex app-server");
        assert_eq!(s.fetched_at, now());
    }

    #[test]
    fn falls_back_to_rate_limits_and_account_plan() {
        let s = parse_snapshot(Some(&json(ACCOUNT)), &json(PLUS), now()).unwrap();
        assert_eq!(s.plan.as_deref(), Some("plus"));
        let labels: Vec<_> = s.windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, ["5h", "Weekly"]);
        assert_eq!(s.windows[1].used_percent, 71.0);
        assert_eq!(s.credits.unwrap().balance.as_deref(), Some("42"));
    }

    #[test]
    fn missing_limits_is_protocol_drift() {
        let err = parse_snapshot(None, &json(r#"{"somethingElse":1}"#), now()).unwrap_err();
        assert!(matches!(err, SourceError::ProtocolDrift(_)), "{err:?}");
    }

    #[test]
    fn wrong_types_are_protocol_drift() {
        let bad = r#"{"rateLimits":{"primary":{"usedPercent":"lots"}}}"#;
        assert!(matches!(parse_snapshot(None, &json(bad), now()), Err(SourceError::ProtocolDrift(_))));
    }

    #[test]
    fn check_account_detects_logged_out() {
        assert_eq!(check_account(&json(ACCOUNT)), Ok(()));
        let logged_out = json(r#"{"account":null,"requiresOpenaiAuth":true}"#);
        assert_eq!(check_account(&logged_out), Err(SourceError::NotLoggedIn));
        let no_auth_needed = json(r#"{"account":null,"requiresOpenaiAuth":false}"#);
        assert_eq!(check_account(&no_auth_needed), Ok(()));
    }
}
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p mycodexbar-core codex`
Expected: compile errors (`parse_snapshot` and `check_account` not found).

- [ ] **Step 4: Implement parsing above the test module in `parse.rs`**

```rust
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::{Credits, Provider, Snapshot, SourceError, Window};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWindow {
    used_percent: f64,
    window_duration_mins: Option<u32>,
    resets_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCredits {
    has_credits: bool,
    unlimited: bool,
    balance: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLimit {
    primary: Option<RawWindow>,
    secondary: Option<RawWindow>,
    credits: Option<RawCredits>,
    plan_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRateLimits {
    rate_limits: Option<RawLimit>,
    rate_limits_by_limit_id: Option<HashMap<String, RawLimit>>,
}

/// Maps `account/rateLimits/read` (and optionally `account/read`) results to a Snapshot.
/// Account email and ID are deliberately ignored.
pub fn parse_snapshot(
    account: Option<&Value>,
    rate_limits: &Value,
    fetched_at: DateTime<Utc>,
) -> Result<Snapshot, SourceError> {
    let raw = RawRateLimits::deserialize(rate_limits)
        .map_err(|e| SourceError::ProtocolDrift(format!("account/rateLimits/read: {e}")))?;
    let limit = raw
        .rate_limits_by_limit_id
        .and_then(|mut by_id| by_id.remove("codex"))
        .or(raw.rate_limits)
        .ok_or_else(|| SourceError::ProtocolDrift("no rate limits in response".into()))?;

    let windows = [limit.primary, limit.secondary]
        .into_iter()
        .flatten()
        .map(|w| {
            let resets_at = w.resets_at.and_then(|s| DateTime::from_timestamp(s, 0));
            Window::new(w.used_percent, w.window_duration_mins, resets_at)
        })
        .collect();

    let plan = limit.plan_type.or_else(|| {
        account
            .and_then(|a| a.pointer("/account/planType"))
            .and_then(Value::as_str)
            .map(String::from)
    });

    let credits = limit.credits.map(|c| Credits {
        has_credits: c.has_credits,
        unlimited: c.unlimited,
        balance: match c.balance {
            Some(Value::String(s)) => Some(s),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        },
    });

    Ok(Snapshot {
        provider: Provider::Codex,
        plan,
        windows,
        credits,
        fetched_at,
        source: "codex app-server".into(),
    })
}

/// `account/read` reports `account: null` plus `requiresOpenaiAuth: true` when logged out.
pub fn check_account(account: &Value) -> Result<(), SourceError> {
    let has_account = account.get("account").is_some_and(|a| !a.is_null());
    let requires_auth = account.get("requiresOpenaiAuth").and_then(Value::as_bool) == Some(true);
    if !has_account && requires_auth {
        Err(SourceError::NotLoggedIn)
    } else {
        Ok(())
    }
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p mycodexbar-core codex`
Expected: 5 tests pass.

- [ ] **Step 6: Commit**

```bash
git add crates/core
git commit -m "feat(core): parse codex app-server rate limit responses"
```

---

### Task 3: Codex app-server client

**Files:**
- Create: `crates/core/src/codex/rpc.rs`, `crates/core/tests/fixtures/fake-codex.sh`, `crates/core/tests/codex_rpc.rs`
- Modify: `crates/core/src/codex/mod.rs`

**Interfaces:**
- Consumes: `parse_snapshot`, `check_account` (Task 2); `Source`, `SourceError` (Task 1)
- Produces:
  - `pub struct Timeouts { pub init: Duration, pub request: Duration, pub kill_grace: Duration }` with `Default` = 15 s / 10 s / 2 s (`std::time::Duration`)
  - `pub struct CodexAppServer { pub codex_path: String, pub timeouts: Timeouts }` with `CodexAppServer::new(codex_path: impl Into<String>) -> Self`, implementing `Source`
  - Re-exported as `mycodexbar_core::codex::{CodexAppServer, Timeouts}`

- [ ] **Step 1: Write the fake app-server script**

`crates/core/tests/fixtures/fake-codex.sh`:
```sh
#!/bin/sh
# Fake `codex app-server` for tests. Ignores its arguments.
# FAKE_CODEX_MODE: ok (default) | hang | error | noisy | logged_out
mode="${FAKE_CODEX_MODE:-ok}"
dir="$(cd "$(dirname "$0")" && pwd)"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      if [ "$mode" = hang ]; then exec sleep 60; fi
      echo "{\"id\":$id,\"result\":{\"userAgent\":\"fake\"}}" ;;
    *'"method":"account/read"'*)
      if [ "$mode" = noisy ]; then
        echo '{"method":"remoteControl/status/changed","params":{"status":"disabled"}}'
        echo 'this line is not json'
      fi
      if [ "$mode" = logged_out ]; then
        echo "{\"id\":$id,\"result\":{\"account\":null,\"requiresOpenaiAuth\":true}}"
      else
        echo "{\"id\":$id,\"result\":$(tr -d '\n' < "$dir/codex_account.json")}"
      fi ;;
    *'"method":"account/rateLimits/read"'*)
      if [ "$mode" = error ]; then
        echo "{\"id\":$id,\"error\":{\"code\":-32000,\"message\":\"backend unavailable\"}}"
      else
        echo "{\"id\":$id,\"result\":$(tr -d '\n' < "$dir/codex_rate_limits_free.json")}"
      fi ;;
  esac
done
```

Run: `chmod +x crates/core/tests/fixtures/fake-codex.sh`

- [ ] **Step 2: Write failing integration tests**

`crates/core/tests/codex_rpc.rs`:
```rust
use std::path::PathBuf;
use std::time::{Duration, Instant};

use mycodexbar_core::codex::{CodexAppServer, Timeouts};
use mycodexbar_core::{Provider, Source, SourceError};

fn fake_codex() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fake-codex.sh")
        .to_string_lossy()
        .into_owned()
}

/// Runs the fake server in the given mode via a tiny wrapper script, so the mode env var
/// is scoped to that child process (tests run in parallel threads).
fn source(mode: &str) -> CodexAppServer {
    let wrapper = std::env::temp_dir().join(format!("fake-codex-{mode}-{}.sh", std::process::id()));
    std::fs::write(&wrapper, format!("#!/bin/sh\nFAKE_CODEX_MODE={mode} exec {} \"$@\"\n", fake_codex())).unwrap();
    std::fs::set_permissions(&wrapper, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p mycodexbar-core --test codex_rpc`
Expected: compile error (`CodexAppServer` and `Timeouts` not found in `codex`).

- [ ] **Step 4: Implement `rpc.rs`**

`crates/core/src/codex/rpc.rs`:
```rust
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
```

Update `crates/core/src/codex/mod.rs`:
```rust
//! Codex provider: talks to the user's own `codex app-server` over JSON-RPC.

mod parse;
mod rpc;

pub use parse::{check_account, parse_snapshot};
pub use rpc::{CodexAppServer, Timeouts};
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p mycodexbar-core`
Expected: all unit tests and the 6 `codex_rpc` tests pass. `hang_times_out_and_kills_child` finishes in about 2 s.

- [ ] **Step 6: Commit**

```bash
git add crates/core
git commit -m "feat(core): codex app-server JSON-RPC client with timeouts and kill escalation"
```

---

### Task 4: Cache and config

**Files:**
- Create: `crates/core/src/cache.rs`, `crates/core/src/config.rs`
- Modify: `crates/core/src/lib.rs`

**Interfaces:**
- Consumes: `Snapshot`, `Provider`, `SourceError` (Task 1)
- Produces:
  - `cache::cache_dir() -> PathBuf` (`$MYCODEXBAR_CACHE_DIR`, else `dirs::cache_dir()/mycodexbar`)
  - `cache::save(dir: &Path, snapshot: &Snapshot) -> Result<(), SourceError>` (atomic, 0600)
  - `cache::load(dir: &Path, provider: Provider) -> Option<Snapshot>` (missing or corrupt → `None`)
  - `config::Config { refresh_secs: u64, providers: Vec<Provider>, codex_path: String }` with `Default`, `Config::load() -> Config`, `Config::load_from(path: &Path) -> Result<Config, String>`, `refresh_interval(&self) -> std::time::Duration`

- [ ] **Step 1: Write failing tests**

Add to `crates/core/src/lib.rs`:
```rust
pub mod cache;
pub mod config;
```
and `pub use config::Config;` alongside the other re-exports.

`crates/core/src/cache.rs` (tests only for now):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Window;
    use chrono::{TimeZone, Utc};
    use std::os::unix::fs::PermissionsExt;

    fn sample() -> Snapshot {
        Snapshot {
            provider: Provider::Claude,
            plan: None,
            windows: vec![Window::new(42.0, Some(300), Some(Utc.timestamp_opt(1_800_000_000, 0).unwrap()))],
            credits: None,
            fetched_at: Utc.timestamp_opt(1_790_000_000, 0).unwrap(),
            source: "claude statusline".into(),
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("nested");
        save(&cache, &sample()).unwrap();
        assert_eq!(load(&cache, Provider::Claude), Some(sample()));
        assert_eq!(load(&cache, Provider::Codex), None);
    }

    #[test]
    fn saved_file_is_private_and_no_temp_left() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &sample()).unwrap();
        let path = dir.path().join("claude.json");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["claude.json"]);
    }

    #[test]
    fn corrupt_file_loads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("codex.json"), "{not json").unwrap();
        assert_eq!(load(dir.path(), Provider::Codex), None);
    }
}
```

`crates/core/src/config.rs` (tests only for now):
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let cfg = Config::load_from(Path::new("/nonexistent/config.toml")).unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.refresh_secs, 300);
        assert_eq!(cfg.providers, [Provider::Codex, Provider::Claude]);
        assert_eq!(cfg.codex_path, "codex");
    }

    #[test]
    fn partial_file_overrides_only_given_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "providers = [\"claude\"]\nrefresh_secs = 10\n").unwrap();
        let cfg = Config::load_from(&path).unwrap();
        assert_eq!(cfg.providers, [Provider::Claude]);
        assert_eq!(cfg.codex_path, "codex");
        assert_eq!(cfg.refresh_interval(), std::time::Duration::from_secs(60)); // clamped
    }

    #[test]
    fn invalid_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "providers = [\"gemini\"]").unwrap();
        assert!(Config::load_from(&path).is_err());
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p mycodexbar-core cache config`
Expected: compile errors (`save`, `load`, and `Config` not found).

- [ ] **Step 3: Implement `cache.rs` above its tests**

```rust
//! Per-provider snapshot files shared by the CLI, the tray, and the Claude bridge.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::{Provider, Snapshot, SourceError};

pub fn cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("MYCODEXBAR_CACHE_DIR") {
        return PathBuf::from(dir);
    }
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".cache")).join("mycodexbar")
}

fn path_for(dir: &Path, provider: Provider) -> PathBuf {
    dir.join(format!("{}.json", provider.id()))
}

/// Atomically writes the snapshot (temp file + rename) with mode 0600.
pub fn save(dir: &Path, snapshot: &Snapshot) -> Result<(), SourceError> {
    let io = |e: std::io::Error| SourceError::Io(e.to_string());
    fs::create_dir_all(dir).map_err(io)?;
    let target = path_for(dir, snapshot.provider);
    let tmp = dir.join(format!(".{}.json.tmp-{}", snapshot.provider.id(), std::process::id()));
    let body = serde_json::to_vec_pretty(snapshot).map_err(|e| SourceError::Io(e.to_string()))?;
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp).map_err(io)?;
    file.write_all(&body).and_then(|()| file.sync_all()).map_err(io)?;
    fs::rename(&tmp, &target).map_err(io)
}

/// Missing or unreadable snapshots are treated as absent.
pub fn load(dir: &Path, provider: Provider) -> Option<Snapshot> {
    let bytes = fs::read(path_for(dir, provider)).ok()?;
    serde_json::from_slice(&bytes).ok()
}
```

- [ ] **Step 4: Implement `config.rs` above its tests**

```rust
//! Optional user config at ~/.config/mycodexbar/config.toml.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::Provider;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub refresh_secs: u64,
    pub providers: Vec<Provider>,
    pub codex_path: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            refresh_secs: 300,
            providers: vec![Provider::Codex, Provider::Claude],
            codex_path: "codex".into(),
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        if let Some(p) = std::env::var_os("MYCODEXBAR_CONFIG") {
            return PathBuf::from(p);
        }
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".config")).join("mycodexbar/config.toml")
    }

    /// Loads the user config; on a broken file, warns on stderr and uses defaults.
    pub fn load() -> Config {
        let path = Self::path();
        Self::load_from(&path).unwrap_or_else(|e| {
            eprintln!("mycodexbar: ignoring {}: {e}", path.display());
            Config::default()
        })
    }

    pub fn load_from(path: &Path) -> Result<Config, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Codex polling interval, never faster than once a minute.
    pub fn refresh_interval(&self) -> Duration {
        Duration::from_secs(self.refresh_secs.max(60))
    }
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p mycodexbar-core`
Expected: all tests pass, including 3 new cache tests and 3 new config tests.

- [ ] **Step 6: Commit**

```bash
git add crates/core
git commit -m "feat(core): snapshot cache and config"
```

---

### Task 5: Claude statusline parsing and file source

**Files:**
- Create: `crates/core/src/claude.rs`, `crates/core/tests/fixtures/claude_statusline.json`
- Modify: `crates/core/src/lib.rs` (add `pub mod claude;`)

**Interfaces:**
- Consumes: `cache::load` (Task 4); model (Task 1)
- Produces:
  - `claude::parse_statusline(input: &[u8], fetched_at: DateTime<Utc>) -> Option<Snapshot>`
  - `claude::ClaudeStatuslineFile { pub cache_dir: PathBuf }` with `ClaudeStatuslineFile::new(cache_dir: impl Into<PathBuf>) -> Self`, implementing `Source` (`NoData` when no snapshot is cached)

- [ ] **Step 1: Add fixture**

`crates/core/tests/fixtures/claude_statusline.json` (shape from the Claude Code statusline docs, trimmed; reset times in 2100 so CLI tests never expire):
```json
{
  "hook_event_name": "Status",
  "session_id": "abc123",
  "model": { "id": "claude-opus-5-5", "display_name": "Opus" },
  "workspace": { "current_dir": "/home/user/project" },
  "rate_limits": {
    "five_hour": { "used_percentage": 42.4, "resets_at": 4102444800 },
    "seven_day": { "used_percentage": 15.3, "resets_at": 4102531200 }
  }
}
```

- [ ] **Step 2: Write failing tests**

Add `pub mod claude;` to `crates/core/src/lib.rs`.

`crates/core/src/claude.rs` (tests only for now):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const PAYLOAD: &str = include_str!("../tests/fixtures/claude_statusline.json");

    fn now() -> DateTime<Utc> {
        Utc.timestamp_opt(1_790_000_000, 0).unwrap()
    }

    #[test]
    fn parses_both_windows() {
        let s = parse_statusline(PAYLOAD.as_bytes(), now()).unwrap();
        assert_eq!(s.provider, Provider::Claude);
        assert_eq!(s.source, "claude statusline");
        assert_eq!(s.windows.len(), 2);
        assert_eq!(s.windows[0].label, "5h");
        assert_eq!(s.windows[0].used_percent, 42.4);
        assert_eq!(s.windows[0].resets_at, Some(Utc.timestamp_opt(4_102_444_800, 0).unwrap()));
        assert_eq!(s.windows[1].label, "Weekly");
        assert_eq!(s.fetched_at, now());
    }

    #[test]
    fn accepts_a_single_window_and_float_reset() {
        let p = br#"{"rate_limits":{"seven_day":{"used_percentage":5,"resets_at":1793500000.0}}}"#;
        let s = parse_statusline(p, now()).unwrap();
        assert_eq!(s.windows.len(), 1);
        assert_eq!(s.windows[0].label, "Weekly");
        assert!(s.windows[0].resets_at.is_some());
    }

    #[test]
    fn absent_or_malformed_rate_limits_yield_none() {
        assert!(parse_statusline(br#"{"model":{"id":"x"}}"#, now()).is_none());
        assert!(parse_statusline(br#"{"rate_limits":{}}"#, now()).is_none());
        assert!(parse_statusline(br#"{"rate_limits":{"five_hour":{"used_percentage":"high"}}}"#, now()).is_none());
        assert!(parse_statusline(b"", now()).is_none());
        assert!(parse_statusline(b"not json", now()).is_none());
    }

    #[test]
    fn file_source_reads_cache_or_reports_no_data() {
        let dir = tempfile::tempdir().unwrap();
        let src = ClaudeStatuslineFile::new(dir.path());
        assert_eq!(src.provider(), Provider::Claude);
        assert_eq!(src.fetch(), Err(SourceError::NoData));
        let snap = parse_statusline(PAYLOAD.as_bytes(), now()).unwrap();
        crate::cache::save(dir.path(), &snap).unwrap();
        assert_eq!(src.fetch(), Ok(snap));
    }
}
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p mycodexbar-core claude`
Expected: compile errors (`parse_statusline` and `ClaudeStatuslineFile` not found).

- [ ] **Step 4: Implement above the tests**

```rust
//! Claude provider: data comes only from the JSON that Claude Code passes to the user's
//! statusline command. No credentials, no network.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::{Provider, Snapshot, Source, SourceError, Window, cache};

/// Extracts `rate_limits.five_hour` / `rate_limits.seven_day` leniently.
/// Returns `None` when there is nothing usable (API-key users, first prompt, format drift).
pub fn parse_statusline(input: &[u8], fetched_at: DateTime<Utc>) -> Option<Snapshot> {
    let payload: Value = serde_json::from_slice(input).ok()?;
    let limits = payload.get("rate_limits")?;
    let windows: Vec<Window> = [("five_hour", 300), ("seven_day", 10080)]
        .into_iter()
        .filter_map(|(key, mins)| {
            let w = limits.get(key)?;
            let used = w.get("used_percentage")?.as_f64()?;
            let resets_at = w
                .get("resets_at")
                .and_then(Value::as_f64)
                .and_then(|s| DateTime::from_timestamp(s as i64, 0));
            Some(Window::new(used, Some(mins), resets_at))
        })
        .collect();
    if windows.is_empty() {
        return None;
    }
    Some(Snapshot {
        provider: Provider::Claude,
        plan: None,
        windows,
        credits: None,
        fetched_at,
        source: "claude statusline".into(),
    })
}

/// Reads the snapshot last written by `mycodexbar claude-statusline`.
#[derive(Debug, Clone)]
pub struct ClaudeStatuslineFile {
    pub cache_dir: PathBuf,
}

impl ClaudeStatuslineFile {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        ClaudeStatuslineFile { cache_dir: cache_dir.into() }
    }
}

impl Source for ClaudeStatuslineFile {
    fn provider(&self) -> Provider {
        Provider::Claude
    }

    fn fetch(&self) -> Result<Snapshot, SourceError> {
        cache::load(&self.cache_dir, Provider::Claude).ok_or(SourceError::NoData)
    }
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p mycodexbar-core`
Expected: all tests pass, including 4 new claude tests.

- [ ] **Step 6: Commit**

```bash
git add crates/core
git commit -m "feat(core): claude statusline parsing and snapshot file source"
```

---

### Task 6: Rendering helpers and fetch orchestration

**Files:**
- Create: `crates/core/src/render.rs`, `crates/core/src/fetch.rs`
- Modify: `crates/core/src/lib.rs` (add `pub mod render; pub mod fetch;`)

**Interfaces:**
- Consumes: everything from Tasks 1–5
- Produces:
  - `type ProviderResult = (Provider, Result<Snapshot, SourceError>)`, defined in `fetch.rs` and re-exported from the crate root
  - `render::countdown(resets_at: DateTime<Utc>, now) -> String`, e.g. `"in 2h 05m"`, `"in 3d 4h"`, `"in 12m"`, `"now"`
  - `render::age(fetched_at, now) -> String`, e.g. `"just now"`, `"5m ago"`, `"2h ago"`, `"3d ago"`
  - `render::usage_class(percent: f64) -> &'static str` returning `"ok" | "warn" | "crit"`
  - `render::provider_block(result: &ProviderResult, now) -> Vec<String>` (header line + one line per window + optional credits)
  - `render::compact_line(snapshot: &Snapshot, now) -> String`, e.g. `"5h 42% · W 15%"`
  - `render::waybar_json(results: &[ProviderResult], now) -> serde_json::Value`
  - `fetch::fetch_provider(cfg: &Config, cache_dir: &Path, provider: Provider, max_cache_age: Option<chrono::Duration>) -> Result<Snapshot, SourceError>`
  - `fetch::fetch_all(cfg: &Config, cache_dir: &Path, max_cache_age: Option<chrono::Duration>) -> Vec<ProviderResult>`
  - `fetch::CLI_CACHE_MAX_AGE_SECS: i64 = 60`

- [ ] **Step 1: Write failing tests**

Add to `crates/core/src/lib.rs`:
```rust
pub mod fetch;
pub mod render;
```
and `pub use fetch::ProviderResult;`.

`crates/core/src/render.rs` (tests only for now):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Credits, Window};
    use chrono::{Duration, TimeZone};

    fn now() -> DateTime<Utc> {
        Utc.timestamp_opt(1_790_000_000, 0).unwrap()
    }

    fn codex(fetched_ago: Duration) -> Snapshot {
        Snapshot {
            provider: Provider::Codex,
            plan: Some("plus".into()),
            windows: vec![
                Window::new(12.4, Some(300), Some(now() + Duration::minutes(125))),
                Window::new(71.0, Some(10080), Some(now() + Duration::hours(76))),
            ],
            credits: Some(Credits { has_credits: true, unlimited: false, balance: Some("42".into()) }),
            fetched_at: now() - fetched_ago,
            source: "codex app-server".into(),
        }
    }

    #[test]
    fn countdown_formats() {
        assert_eq!(countdown(now() + Duration::minutes(125), now()), "in 2h 05m");
        assert_eq!(countdown(now() + Duration::hours(76), now()), "in 3d 4h");
        assert_eq!(countdown(now() + Duration::minutes(12), now()), "in 12m");
        assert_eq!(countdown(now() - Duration::minutes(1), now()), "now");
    }

    #[test]
    fn age_formats() {
        assert_eq!(age(now() - Duration::seconds(20), now()), "just now");
        assert_eq!(age(now() - Duration::minutes(5), now()), "5m ago");
        assert_eq!(age(now() - Duration::hours(2), now()), "2h ago");
        assert_eq!(age(now() - Duration::days(3), now()), "3d ago");
    }

    #[test]
    fn usage_class_thresholds() {
        assert_eq!(usage_class(69.9), "ok");
        assert_eq!(usage_class(70.0), "warn");
        assert_eq!(usage_class(89.9), "warn");
        assert_eq!(usage_class(90.0), "crit");
    }

    #[test]
    fn provider_block_fresh() {
        let lines = provider_block(&(Provider::Codex, Ok(codex(Duration::zero()))), now());
        assert_eq!(
            lines,
            [
                "Codex (plus)",
                "  5h        12%  resets in 2h 05m",
                "  Weekly    71%  resets in 3d 4h",
                "  Credits  42",
            ]
        );
    }

    #[test]
    fn provider_block_stale_and_reset() {
        let mut s = codex(Duration::hours(2));
        s.windows[0].resets_at = Some(now() - Duration::minutes(1));
        s.credits = None;
        let lines = provider_block(&(Provider::Codex, Ok(s)), now());
        assert_eq!(lines[0], "Codex (plus) — as of 2h ago");
        assert_eq!(lines[1], "  5h       reset — awaiting data");
    }

    #[test]
    fn provider_block_error() {
        let lines = provider_block(&(Provider::Claude, Err(SourceError::NoData)), now());
        assert_eq!(lines, ["Claude: no data yet; set up the Claude statusline bridge (see README)"]);
    }

    #[test]
    fn compact_line_abbreviates() {
        assert_eq!(compact_line(&codex(Duration::zero()), now()), "5h 12% · W 71%");
    }

    #[test]
    fn waybar_output() {
        let results = vec![
            (Provider::Codex, Ok(codex(Duration::zero()))),
            (Provider::Claude, Err(SourceError::NoData)),
        ];
        let v = waybar_json(&results, now());
        assert_eq!(v["text"], "Cx 71%");
        assert_eq!(v["class"], "warn");
        assert_eq!(v["percentage"], 71);
        let tooltip = v["tooltip"].as_str().unwrap();
        assert!(tooltip.contains("Codex (plus)") && tooltip.contains("Claude: no data yet"));

        let v = waybar_json(&[(Provider::Claude, Err(SourceError::NoData))], now());
        assert_eq!(v["text"], "—");
        assert_eq!(v["class"], "none");
        assert_eq!(v["percentage"], 0);
    }
}
```

`crates/core/src/fetch.rs` (tests only for now):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Window, cache};
    use chrono::Utc;

    fn cached_codex(age: Duration) -> Snapshot {
        Snapshot {
            provider: Provider::Codex,
            plan: Some("cached".into()),
            windows: vec![Window::new(10.0, Some(300), None)],
            credits: None,
            fetched_at: Utc::now() - age,
            source: "codex app-server".into(),
        }
    }

    fn cfg_without_codex_binary() -> Config {
        Config { codex_path: "/nonexistent/codex".into(), ..Config::default() }
    }

    #[test]
    fn fresh_cache_is_reused_for_codex() {
        let dir = tempfile::tempdir().unwrap();
        cache::save(dir.path(), &cached_codex(Duration::seconds(10))).unwrap();
        let max_age = Some(Duration::seconds(CLI_CACHE_MAX_AGE_SECS));
        let snap = fetch_provider(&cfg_without_codex_binary(), dir.path(), Provider::Codex, max_age).unwrap();
        assert_eq!(snap.plan.as_deref(), Some("cached"));
    }

    #[test]
    fn old_cache_or_forced_refresh_hits_codex() {
        let dir = tempfile::tempdir().unwrap();
        cache::save(dir.path(), &cached_codex(Duration::seconds(120))).unwrap();
        let cfg = cfg_without_codex_binary();
        let max_age = Some(Duration::seconds(CLI_CACHE_MAX_AGE_SECS));
        assert_eq!(fetch_provider(&cfg, dir.path(), Provider::Codex, max_age), Err(SourceError::NotInstalled));
        cache::save(dir.path(), &cached_codex(Duration::seconds(10))).unwrap();
        assert_eq!(fetch_provider(&cfg, dir.path(), Provider::Codex, None), Err(SourceError::NotInstalled));
    }

    #[test]
    fn fetch_all_follows_config_order() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config { providers: vec![Provider::Claude, Provider::Codex], ..cfg_without_codex_binary() };
        let results = fetch_all(&cfg, dir.path(), None);
        assert_eq!(results[0], (Provider::Claude, Err(SourceError::NoData)));
        assert_eq!(results[1], (Provider::Codex, Err(SourceError::NotInstalled)));
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p mycodexbar-core render fetch`
Expected: compile errors (functions not found).

- [ ] **Step 3: Implement `render.rs` above its tests**

```rust
//! Pure text formatting shared by the CLI, the Waybar module, and the tray.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::{Provider, ProviderResult, Snapshot, SourceError};

pub fn countdown(resets_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let mins = (resets_at - now).num_minutes();
    if mins <= 0 {
        return "now".into();
    }
    let (d, h, m) = (mins / 1440, (mins % 1440) / 60, mins % 60);
    if d > 0 {
        format!("in {d}d {h}h")
    } else if h > 0 {
        format!("in {h}h {m:02}m")
    } else {
        format!("in {m}m")
    }
}

pub fn age(fetched_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let mins = (now - fetched_at).num_minutes();
    if mins < 1 {
        "just now".into()
    } else if mins < 60 {
        format!("{mins}m ago")
    } else if mins < 1440 {
        format!("{}h ago", mins / 60)
    } else {
        format!("{}d ago", mins / 1440)
    }
}

pub fn usage_class(percent: f64) -> &'static str {
    if percent >= 90.0 {
        "crit"
    } else if percent >= 70.0 {
        "warn"
    } else {
        "ok"
    }
}

fn header(snapshot: &Snapshot, now: DateTime<Utc>) -> String {
    let mut line = snapshot.provider.name().to_string();
    if let Some(plan) = &snapshot.plan {
        line.push_str(&format!(" ({plan})"));
    }
    if snapshot.is_stale(now) {
        line.push_str(&format!(" — as of {}", age(snapshot.fetched_at, now)));
    }
    line
}

/// Header plus one line per window, e.g. `"  5h       12%  resets in 2h 05m"`.
pub fn provider_block(result: &ProviderResult, now: DateTime<Utc>) -> Vec<String> {
    let (provider, outcome) = result;
    let snapshot = match outcome {
        Ok(s) => s,
        Err(e) => return vec![error_line(*provider, e)],
    };
    let mut lines = vec![header(snapshot, now)];
    for w in &snapshot.windows {
        let detail = if w.has_reset(now) {
            "reset — awaiting data".to_string()
        } else {
            let pct = format!("{:>3.0}%", w.used_percent);
            match w.resets_at {
                Some(r) => format!("{pct}  resets {}", countdown(r, now)),
                None => pct,
            }
        };
        lines.push(format!("  {:<8} {detail}", w.label));
    }
    if let Some(c) = &snapshot.credits {
        if c.unlimited {
            lines.push(format!("  {:<8} unlimited", "Credits"));
        } else if c.has_credits {
            lines.push(format!("  {:<8} {}", "Credits", c.balance.as_deref().unwrap_or("yes")));
        }
    }
    lines
}

fn error_line(provider: Provider, err: &SourceError) -> String {
    format!("{}: {err}", provider.name())
}

fn short_label(label: &str) -> &str {
    match label {
        "Weekly" => "W",
        "Monthly" => "M",
        other => other,
    }
}

/// One-line summary for the Claude statusline, e.g. `"5h 42% · W 15%"`.
pub fn compact_line(snapshot: &Snapshot, now: DateTime<Utc>) -> String {
    snapshot
        .windows
        .iter()
        .filter(|w| !w.has_reset(now))
        .map(|w| format!("{} {:.0}%", short_label(&w.label), w.used_percent))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn provider_tag(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "Cx",
        Provider::Claude => "Cl",
    }
}

/// A Waybar custom-module JSON object: text, tooltip, class, percentage.
pub fn waybar_json(results: &[ProviderResult], now: DateTime<Utc>) -> Value {
    let mut parts = Vec::new();
    let mut max: Option<f64> = None;
    for (provider, outcome) in results {
        if let Ok(s) = outcome {
            if let Some(p) = s.max_used_percent(now) {
                parts.push(format!("{} {p:.0}%", provider_tag(*provider)));
                max = Some(max.map_or(p, |m: f64| m.max(p)));
            }
        }
    }
    let tooltip = results
        .iter()
        .map(|r| provider_block(r, now).join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n");
    json!({
        "text": if parts.is_empty() { "—".to_string() } else { parts.join(" · ") },
        "tooltip": tooltip,
        "class": max.map_or("none", usage_class),
        "percentage": max.map_or(0, |p| p.round() as i64),
    })
}
```

- [ ] **Step 4: Implement `fetch.rs` above its tests**

```rust
//! Cache-aware fetching used by both frontends.

use std::path::Path;

use chrono::{Duration, Utc};

use crate::claude::ClaudeStatuslineFile;
use crate::codex::CodexAppServer;
use crate::{Config, Provider, Snapshot, Source, SourceError, cache};

pub type ProviderResult = (Provider, Result<Snapshot, SourceError>);

/// One-shot CLI calls reuse a Codex snapshot younger than this.
pub const CLI_CACHE_MAX_AGE_SECS: i64 = 60;

/// Codex: reuse a cached snapshot younger than `max_cache_age`, otherwise query app-server
/// and cache the result. Claude: always read the bridge's snapshot file.
pub fn fetch_provider(
    cfg: &Config,
    cache_dir: &Path,
    provider: Provider,
    max_cache_age: Option<Duration>,
) -> Result<Snapshot, SourceError> {
    match provider {
        Provider::Codex => {
            if let Some(max_age) = max_cache_age {
                if let Some(s) = cache::load(cache_dir, Provider::Codex) {
                    if Utc::now() - s.fetched_at < max_age {
                        return Ok(s);
                    }
                }
            }
            let snapshot = CodexAppServer::new(&cfg.codex_path).fetch()?;
            if let Err(e) = cache::save(cache_dir, &snapshot) {
                eprintln!("mycodexbar: could not write codex cache: {e}");
            }
            Ok(snapshot)
        }
        Provider::Claude => ClaudeStatuslineFile::new(cache_dir).fetch(),
    }
}

pub fn fetch_all(cfg: &Config, cache_dir: &Path, max_cache_age: Option<Duration>) -> Vec<ProviderResult> {
    cfg.providers
        .iter()
        .map(|&p| (p, fetch_provider(cfg, cache_dir, p, max_cache_age)))
        .collect()
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p mycodexbar-core`
Expected: all tests pass, including 8 new render tests and 3 new fetch tests.

- [ ] **Step 6: Commit**

```bash
git add crates/core
git commit -m "feat(core): text/waybar rendering and cache-aware fetch orchestration"
```

---

### Task 7: CLI `status` and `waybar`

**Files:**
- Create: `crates/cli/Cargo.toml`, `crates/cli/src/main.rs`, `crates/cli/tests/cli.rs`
- Modify: `Cargo.toml` (members += `crates/cli`)

**Interfaces:**
- Consumes: `Config::load`, `cache::cache_dir`, `fetch::{fetch_all, CLI_CACHE_MAX_AGE_SECS}`, `render::{provider_block, waybar_json}`, `ProviderResult`
- Produces: binary `mycodexbar` with subcommands `status [--json] [--refresh]` (the default), `waybar [--refresh]`, and `claude-statusline` (stubbed here, implemented in Task 8). Environment: `MYCODEXBAR_CACHE_DIR`, `MYCODEXBAR_CONFIG`.

- [ ] **Step 1: Manifest and workspace member**

Set `members = ["crates/core", "crates/cli"]` in the root `Cargo.toml`.

`crates/cli/Cargo.toml`:
```toml
[package]
name = "mycodexbar"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
mycodexbar-core.workspace = true
clap.workspace = true
chrono.workspace = true
serde_json.workspace = true

[dev-dependencies]
tempfile.workspace = true
serde_json.workspace = true
```

- [ ] **Step 2: Write failing end-to-end tests**

`crates/cli/tests/cli.rs`:
```rust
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
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p mycodexbar`
Expected: compile error, because `crates/cli/src/main.rs` does not exist.

- [ ] **Step 4: Implement `main.rs`**

```rust
use std::process::ExitCode;

use chrono::{Duration, Utc};
use clap::{Parser, Subcommand};
use mycodexbar_core::fetch::{CLI_CACHE_MAX_AGE_SECS, fetch_all};
use mycodexbar_core::{Config, ProviderResult, cache, render};
use serde_json::json;

#[derive(Parser)]
#[command(name = "mycodexbar", version, about = "Show Codex and Claude Code usage limits")]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show usage for each provider (default)
    Status {
        /// Print JSON instead of text
        #[arg(long)]
        json: bool,
        /// Ignore the 60 s Codex cache
        #[arg(long)]
        refresh: bool,
    },
    /// Print one JSON line for a Waybar custom module
    Waybar {
        /// Ignore the 60 s Codex cache
        #[arg(long)]
        refresh: bool,
    },
    /// Claude Code statusline bridge: reads statusline JSON on stdin and saves usage
    ClaudeStatusline {
        /// Existing statusline command to run with the same stdin, after `--`
        #[arg(last = true)]
        wrapped: Vec<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command.unwrap_or(Cmd::Status { json: false, refresh: false }) {
        Cmd::Status { json, refresh } => status(json, refresh),
        Cmd::Waybar { refresh } => waybar(refresh),
        Cmd::ClaudeStatusline { wrapped: _ } => ExitCode::SUCCESS, // Task 8
    }
}

fn collect(refresh: bool) -> Vec<ProviderResult> {
    let max_age = (!refresh).then(|| Duration::seconds(CLI_CACHE_MAX_AGE_SECS));
    fetch_all(&Config::load(), &cache::cache_dir(), max_age)
}

fn status(as_json: bool, refresh: bool) -> ExitCode {
    let results = collect(refresh);
    let now = Utc::now();
    if as_json {
        let items: Vec<_> = results
            .iter()
            .map(|(provider, outcome)| match outcome {
                Ok(s) => json!({ "provider": provider, "snapshot": s, "error": null }),
                Err(e) => json!({ "provider": provider, "snapshot": null, "error": e.to_string() }),
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&items).expect("serializable"));
    } else {
        let blocks: Vec<String> = results.iter().map(|r| render::provider_block(r, now).join("\n")).collect();
        println!("{}", blocks.join("\n\n"));
    }
    if results.iter().any(|(_, r)| r.is_ok()) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn waybar(refresh: bool) -> ExitCode {
    let results = collect(refresh);
    println!("{}", render::waybar_json(&results, Utc::now()));
    ExitCode::SUCCESS
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p mycodexbar`
Expected: 6 tests pass.

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml Cargo.lock crates/cli
git commit -m "feat(cli): status and waybar commands"
```

---

### Task 8: Claude statusline bridge

**Files:**
- Modify: `crates/cli/src/main.rs`, `crates/cli/tests/cli.rs`

**Interfaces:**
- Consumes: `claude::parse_statusline`, `cache::{cache_dir, save}`, `render::compact_line`
- Produces: `mycodexbar claude-statusline [-- <cmd> [args...]]`, which always exits 0

- [ ] **Step 1: Write failing tests (append to `crates/cli/tests/cli.rs`)**

```rust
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
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p mycodexbar bridge`
Expected: `bridge_saves_snapshot_and_prints_compact_line` and `bridge_passes_stdin_to_wrapped_command` FAIL (empty stdout, no `claude.json`). `bridge_never_fails` and `bridge_without_rate_limits_keeps_old_snapshot` may pass or fail; the stub prints nothing.

- [ ] **Step 3: Implement the bridge in `main.rs`**

Replace the `Cmd::ClaudeStatusline` match arm with:
```rust
        Cmd::ClaudeStatusline { wrapped } => claude_statusline(&wrapped),
```

Add these imports at the top:
```rust
use std::io::{Read, Write};
use std::process::{Command, Stdio};

use mycodexbar_core::claude;
```

Add these functions:
```rust
/// Must never break Claude Code's statusline: every error is swallowed and we exit 0.
fn claude_statusline(wrapped: &[String]) -> ExitCode {
    let mut input = Vec::new();
    let _ = std::io::stdin().take(1 << 20).read_to_end(&mut input);
    let now = Utc::now();
    let snapshot = claude::parse_statusline(&input, now);
    if let Some(s) = &snapshot {
        let _ = cache::save(&cache::cache_dir(), s);
    }
    let mut out = std::io::stdout();
    if wrapped.is_empty() {
        if let Some(s) = &snapshot {
            let _ = writeln!(out, "{}", render::compact_line(s, now));
        }
    } else {
        let _ = out.write_all(&run_wrapped(wrapped, input));
    }
    let _ = out.flush();
    ExitCode::SUCCESS
}

/// Runs the user's own statusline command with the same stdin and returns its stdout.
fn run_wrapped(cmd: &[String], input: Vec<u8>) -> Vec<u8> {
    let Ok(mut child) = Command::new(&cmd[0])
        .args(&cmd[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
    else {
        return Vec::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        // Write on a thread so a command that prints before reading can't deadlock us.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    child.wait_with_output().map(|o| o.stdout).unwrap_or_default()
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p mycodexbar`
Expected: 10 tests pass.

- [ ] **Step 5: Commit**

```bash
git add crates/cli
git commit -m "feat(cli): claude statusline bridge"
```

---

### Task 9: Tray icon rendering and tray app

**Files:**
- Create: `crates/tray/Cargo.toml`, `crates/tray/src/icon.rs`, `crates/tray/src/main.rs`
- Modify: `Cargo.toml` (members += `crates/tray`)

**Interfaces:**
- Consumes: `Config::load`, `cache::cache_dir`, `fetch::fetch_provider`, `render::{provider_block, usage_class}`, `ProviderResult`, `Provider`
- Produces: `icon::render(codex: Option<f64>, claude: Option<f64>, scale: i32) -> ksni::Icon` (22·scale square, ARGB32 big-endian) and binary `mycodexbar-tray`

- [ ] **Step 1: Manifest and workspace member**

Set `members = ["crates/core", "crates/cli", "crates/tray"]` in the root `Cargo.toml`.

`crates/tray/Cargo.toml`:
```toml
[package]
name = "mycodexbar-tray"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
mycodexbar-core.workspace = true
chrono.workspace = true
ksni.workspace = true
```

- [ ] **Step 2: Write failing icon tests**

`crates/tray/src/main.rs` (temporary, just enough to compile the test module):
```rust
mod icon;

fn main() {}
```

`crates/tray/src/icon.rs` (tests only for now):
```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(icon: &ksni::Icon, x: i32, y: i32) -> [u8; 4] {
        let i = ((y * icon.width + x) * 4) as usize;
        icon.data[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn size_scales() {
        let i = render(None, None, 1);
        assert_eq!((i.width, i.height, i.data.len()), (22, 22, 22 * 22 * 4));
        let i = render(None, None, 2);
        assert_eq!((i.width, i.height, i.data.len()), (44, 44, 44 * 44 * 4));
    }

    #[test]
    fn bars_fill_proportionally_with_class_colors() {
        let i = render(Some(50.0), Some(95.0), 1);
        // Codex bar: rows 4..10, x 2..20; 50% → first 9 px filled green.
        assert_eq!(pixel(&i, 2, 5), [0xff, 0x4c, 0xaf, 0x50]);
        assert_eq!(pixel(&i, 10, 5), [0xff, 0x4c, 0xaf, 0x50]);
        assert_eq!(pixel(&i, 11, 5), TRACK);
        // Claude bar: rows 12..18; 95% → red, nearly full.
        assert_eq!(pixel(&i, 18, 13), [0xff, 0xe5, 0x39, 0x35]);
        // Outside the bars stays transparent.
        assert_eq!(pixel(&i, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&i, 5, 11), [0, 0, 0, 0]);
    }

    #[test]
    fn missing_provider_is_track_only() {
        let i = render(None, Some(75.0), 1);
        assert_eq!(pixel(&i, 2, 5), TRACK);
        assert_eq!(pixel(&i, 2, 13), [0xff, 0xff, 0xa0, 0x00]); // amber
    }
}
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p mycodexbar-tray`
Expected: compile errors (`render` and `TRACK` not found).

- [ ] **Step 4: Implement `icon.rs` above its tests**

```rust
//! Renders the tray icon: two horizontal usage bars (top Codex, bottom Claude).

use mycodexbar_core::render::usage_class;

const BASE: i32 = 22;
/// ARGB of the unfilled bar track.
pub const TRACK: [u8; 4] = [0x60, 0x9e, 0x9e, 0x9e];

fn color(percent: f64) -> [u8; 4] {
    match usage_class(percent) {
        "crit" => [0xff, 0xe5, 0x39, 0x35],
        "warn" => [0xff, 0xff, 0xa0, 0x00],
        _ => [0xff, 0x4c, 0xaf, 0x50],
    }
}

/// `scale` 1 → 22×22, 2 → 44×44. Data is ARGB32 in network byte order, as SNI expects.
pub fn render(codex: Option<f64>, claude: Option<f64>, scale: i32) -> ksni::Icon {
    let size = BASE * scale;
    let mut data = vec![0u8; (size * size * 4) as usize];
    let (x0, bar_w) = (2 * scale, 18 * scale);
    for (value, y0) in [(codex, 4 * scale), (claude, 12 * scale)] {
        let filled = value.map_or(0, |p| ((bar_w as f64) * p.clamp(0.0, 100.0) / 100.0).round() as i32);
        for y in y0..y0 + 6 * scale {
            for x in x0..x0 + bar_w {
                let px = match value {
                    Some(p) if x - x0 < filled => color(p),
                    _ => TRACK,
                };
                let i = ((y * size + x) * 4) as usize;
                data[i..i + 4].copy_from_slice(&px);
            }
        }
    }
    ksni::Icon { width: size, height: size, data }
}
```

Check of the test arithmetic: at 50%, `filled = round(18 × 0.5) = 9`, so x = 2..=10 are filled and x = 11 is track. At 95%, `filled = round(17.1) = 17`, so x = 2..=18 are filled.

- [ ] **Step 5: Run icon tests to verify they pass**

Run: `cargo test -p mycodexbar-tray`
Expected: 3 tests pass.

- [ ] **Step 6: Implement the tray in `main.rs`**

Replace `crates/tray/src/main.rs`:
```rust
mod icon;

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use chrono::Utc;
use ksni::blocking::TrayMethods;
use ksni::menu::StandardItem;
use ksni::{MenuItem, ToolTip};
use mycodexbar_core::fetch::fetch_provider;
use mycodexbar_core::{Config, Provider, ProviderResult, SourceError, Snapshot, cache, render};

/// How often the Claude snapshot file is re-read; Codex follows `refresh_secs`.
const TICK: Duration = Duration::from_secs(30);

struct UsageTray {
    results: Vec<ProviderResult>,
    refresh: Sender<()>,
}

impl UsageTray {
    fn level(&self, provider: Provider) -> Option<f64> {
        let now = Utc::now();
        self.results
            .iter()
            .find(|(p, _)| *p == provider)
            .and_then(|(_, r)| r.as_ref().ok())
            .and_then(|s| s.max_used_percent(now))
    }

    fn text(&self) -> String {
        let now = Utc::now();
        self.results.iter().map(|r| render::provider_block(r, now).join("\n")).collect::<Vec<_>>().join("\n\n")
    }
}

/// Menu labels treat `_` as an access-key marker; double it to show it literally.
fn label(text: &str) -> String {
    text.replace('_', "__")
}

impl ksni::Tray for UsageTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "mycodexbar".into()
    }

    fn title(&self) -> String {
        "AI usage".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let (codex, claude) = (self.level(Provider::Codex), self.level(Provider::Claude));
        vec![icon::render(codex, claude, 1), icon::render(codex, claude, 2)]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip { title: "mycodexbar".into(), description: self.text(), ..Default::default() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let now = Utc::now();
        let mut items: Vec<MenuItem<Self>> = Vec::new();
        for result in &self.results {
            for line in render::provider_block(result, now) {
                items.push(StandardItem { label: label(line.trim_start()), enabled: false, ..Default::default() }.into());
            }
            items.push(MenuItem::Separator);
        }
        items.push(
            StandardItem {
                label: "Refresh now".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.refresh.send(());
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|_: &mut Self| std::process::exit(0)),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

fn main() {
    let cfg = Config::load();
    let dir = cache::cache_dir();
    let (tx, rx) = mpsc::channel();
    let tray = UsageTray { results: Vec::new(), refresh: tx };
    let handle = match tray.spawn() {
        Ok(h) => h,
        Err(e) => {
            eprintln!(
                "mycodexbar-tray: could not register tray icon: {e}\n\
                 Is a StatusNotifierItem host running? (GNOME needs the AppIndicator extension.)"
            );
            std::process::exit(1);
        }
    };

    let mut codex: Option<Result<Snapshot, SourceError>> = None;
    let mut last_codex: Option<Instant> = None;
    let mut force = true;
    loop {
        let codex_due = force || last_codex.is_none_or(|t| t.elapsed() >= cfg.refresh_interval());
        if codex_due && cfg.providers.contains(&Provider::Codex) {
            codex = Some(fetch_provider(&cfg, &dir, Provider::Codex, None));
            last_codex = Some(Instant::now());
        }
        let results: Vec<ProviderResult> = cfg
            .providers
            .iter()
            .filter_map(|&p| match p {
                Provider::Codex => codex.clone().map(|r| (p, r)),
                Provider::Claude => Some((p, fetch_provider(&cfg, &dir, p, None))),
            })
            .collect();
        if handle.update(|t| t.results = results).is_none() {
            break; // tray service shut down
        }
        force = match rx.recv_timeout(TICK) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => break,
        };
    }
}
```

- [ ] **Step 7: Build and lint the whole workspace**

Run: `cargo build --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: clean build, no clippy warnings, all tests pass. If clippy flags `collapsible_if` in `render.rs` or `fetch.rs`, rewrite those `if let` chains with let-chains (`if let Some(x) = a && let Some(y) = b`, stable in edition 2024).

- [ ] **Step 8: Smoke-check the tray failure path (no SNI host in WSL)**

Run: `timeout 5 cargo run -q -p mycodexbar-tray; echo "exit=$?"`
Expected: either the "could not register tray icon" message with `exit=1`, or (if a D-Bus session exists without a watcher) the process keeps running until `timeout` kills it (`exit=124`). Both are acceptable in WSL. Visual verification needs a desktop session.

- [ ] **Step 9: Commit**

```bash
git add Cargo.toml Cargo.lock crates/tray
git commit -m "feat(tray): StatusNotifierItem tray with usage bar icon"
```

---

### Task 10: README and manual verification

**Files:**
- Create: `README.md`

- [ ] **Step 1: Write `README.md`**

````markdown
# mycodexbar

See your Codex and Claude Code plan usage limits on Linux: in the terminal, in Waybar/Polybar,
or as a system tray icon. Inspired by [CodexBar](https://github.com/steipete/CodexBar).

## How it gets data (and what it never touches)

- **Codex:** runs your own `codex` CLI as `codex -s read-only -a never app-server` and asks it for
  `account/rateLimits/read` over its documented JSON-RPC protocol. The Codex CLI handles login.
- **Claude Code:** Claude Code passes your plan's rate limits to your statusline command. Opt in by
  using `mycodexbar claude-statusline` as your statusline; it saves those numbers locally.
- mycodexbar **never reads credentials** (`~/.codex/auth.json`, `~/.claude/.credentials.json`,
  keyrings, browser cookies), never calls undocumented endpoints, and never scrapes CLI screens.

## Install

```sh
cargo install --path crates/cli    # mycodexbar
cargo install --path crates/tray   # mycodexbar-tray (optional)
```

## Usage

```sh
mycodexbar                 # same as `mycodexbar status`
mycodexbar status --json
mycodexbar status --refresh   # skip the 60 s Codex cache
```

### Claude Code setup

In `~/.claude/settings.json`:

```json
{ "statusLine": { "type": "command", "command": "mycodexbar claude-statusline" } }
```

Already have a statusline? Keep it by wrapping it. It receives the same input, and its output is shown:

```json
{ "statusLine": { "type": "command", "command": "mycodexbar claude-statusline -- bash ~/.claude/statusline.sh" } }
```

Claude usage is only as fresh as your last Claude Code response. It requires a Pro/Max subscription and
Claude Code v2.1.80 or later.

### Waybar

```json
"custom/ai-usage": {
  "exec": "mycodexbar waybar",
  "return-type": "json",
  "interval": 60
}
```

CSS classes: `ok`, `warn` (≥70%), `crit` (≥90%), `none`.

### Tray

Run `mycodexbar-tray` (add it to your session autostart). This needs a StatusNotifierItem host. KDE,
XFCE, Cinnamon, and Waybar's `tray` module have one built in; GNOME needs the AppIndicator extension.

## Config (optional)

`~/.config/mycodexbar/config.toml`:

```toml
refresh_secs = 300            # Codex polling in the tray; minimum 60
providers = ["codex", "claude"]
codex_path = "codex"
```

Cache files live in `~/.cache/mycodexbar/`. Override with `MYCODEXBAR_CACHE_DIR`; override the config
path with `MYCODEXBAR_CONFIG`.

## Terms of service notes

Data access follows each provider's documented interfaces (Codex App Server, Claude Code statusline).
Anthropic's Consumer Terms (as of 2026-02-19) reserve Claude subscription OAuth tokens for Claude Code
and Claude.ai, so mycodexbar does not use them. Re-check provider policies before redistributing.
````

- [ ] **Step 2: Manual verification against the real Codex account**

Run: `cargo run -q -p mycodexbar -- status --refresh`
Expected: a `Codex (free)` block with a `Monthly` line showing the real used percentage and reset countdown, and `Claude: no data yet…`. The command must not leave a `codex app-server` process behind. Check with `pgrep -af "codex.*app-server" || echo none`, which should print `none`.

Run: `cargo run -q -p mycodexbar -- waybar`
Expected: one JSON line, `"text":"Cx <n>%"`.

- [ ] **Step 3: Full test suite**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: all pass, no warnings.

- [ ] **Step 4: Commit**

```bash
git add README.md
git commit -m "docs: README with setup, waybar, tray, and compliance notes"
```
