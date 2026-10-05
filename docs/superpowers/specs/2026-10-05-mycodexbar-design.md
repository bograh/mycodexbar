# mycodexbar — Design

Date: 2026-10-05
Status: Approved for planning

## Goal

A Linux-native, Rust implementation of the idea behind [CodexBar](https://github.com/steipete/CodexBar):
show how much of your Codex and Claude Code plan usage limits you have consumed, and when each
window resets. Delivered as a shared core library with two frontends:

- a CLI (`mycodexbar`) that also serves as a Waybar/Polybar module and hosts the Claude statusline bridge;
- a system tray app (`mycodexbar-tray`) using the StatusNotifierItem D-Bus protocol.

Out of scope for v1: providers other than Codex and Claude, cost/token accounting, history charts,
notifications, multi-account support, settings UI.

## 1. Compliance rules (hard constraints)

These rules override any feature request. Every data source is checked against them.

1. **No credential access.** The app never reads, writes, or stores any provider credential:
   not `~/.codex/auth.json`, not `~/.claude/.credentials.json`, not keyrings, not browser cookies.
2. **Only documented, vendor-shipped interfaces.**
   - **Codex:** spawn the user's own `codex` binary as `codex -s read-only -a never app-server` and
     speak its documented JSON-RPC protocol ("deep integration inside your own product"). The Codex CLI
     owns authentication. We identify honestly in `clientInfo` and never start threads or turns.
   - **Claude:** an opt-in statusline bridge. Claude Code (v2.1.80+) passes `rate_limits` to the user's
     configured statusline command on stdin — a documented feature. We persist that data locally. No
     network calls to Anthropic, no use of Claude OAuth tokens (which Anthropic's Consumer Terms reserve
     for Claude Code and Claude.ai as of 2026-02-19).
3. **No scraping:** no PTY automation of CLIs, no web dashboards, no undocumented endpoints
   (`chatgpt.com/backend-api/*`, `api.anthropic.com/api/oauth/usage`, etc.).
4. **Polite refresh:** Codex polled no more often than every 60 s (default 300 s).
5. **Fail soft, label provenance:** missing or drifted data shows as unavailable or "as of <time>",
   never guessed. The Claude source is labelled as coming from the user's statusline.
6. **Documented residual risk:** the app-server docs ask *enterprise* integrations to contact OpenAI to be
   added to a known-clients list. A personal tool does not need this, but policies must be re-checked
   before any public release.

References:
- Codex App Server: https://learn.chatgpt.com/docs/app-server
- Claude Code statusline: https://code.claude.com/docs/en/statusline
- Anthropic third-party OAuth policy: https://www.theregister.com/2026/02/20/anthropic_clarifies_ban_third_party_claude_access/
- CodexBar's own rule permitting an opt-in statusline feed: https://github.com/steipete/CodexBar/issues/2733

## 2. Architecture

Cargo workspace:

```
crates/
  core/  mycodexbar-core   model, sources, cache, config — no UI
  cli/   mycodexbar        status, waybar, claude-statusline
  tray/  mycodexbar-tray   StatusNotifierItem via `ksni` (pure Rust, D-Bus, no GTK)
```

### Core model

```rust
enum Provider { Codex, Claude }

struct Window {
    label: String,             // "5h", "Weekly", "Monthly", "3d", ...
    used_percent: f64,         // 0..=100
    duration_mins: Option<u32>,
    resets_at: Option<DateTime<Utc>>,
}

struct Credits { has_credits: bool, unlimited: bool, balance: Option<String> }

struct Snapshot {
    provider: Provider,
    plan: Option<String>,
    windows: Vec<Window>,      // any number; free Codex plans have a single 30-day window
    credits: Option<Credits>,
    fetched_at: DateTime<Utc>,
    source: String,            // "codex app-server", "claude statusline"
}

trait Source { fn provider(&self) -> Provider; fn fetch(&self) -> Result<Snapshot, SourceError>; }
```

Window labels derive from duration: 300 → "5h", 10080 → "Weekly", 43200 → "Monthly",
otherwise whole days as "Nd" or hours as "Nh".

### Cache

`$XDG_CACHE_HOME/mycodexbar/{codex,claude}.json` (default `~/.cache/mycodexbar/`), each a serialized
`Snapshot`. Writes are atomic (temp file + rename) with mode 0600.

- `claude.json` is written only by the statusline bridge; everything else reads it.
- `codex.json` is written after every successful Codex fetch. One-shot CLI invocations reuse it if it is
  younger than 60 s, so a Waybar module polling every few seconds does not spawn app-server each time.

### Config

Optional `~/.config/mycodexbar/config.toml`; defaults apply when absent:

```toml
refresh_secs = 300                  # clamped to >= 60
providers = ["codex", "claude"]
codex_path = "codex"                # binary name or absolute path
```

### CLI (`mycodexbar`)

- `mycodexbar status [--json]` — table per provider (window, used %, reset countdown, staleness), or JSON.
- `mycodexbar waybar` — one JSON line: `{"text","tooltip","class","percentage"}`. `percentage` is the
  highest used % across shown windows; `class` is `ok` (<70), `warn` (70–89), or `crit` (≥90).
- `mycodexbar claude-statusline [-- <cmd> [args...]]` — the bridge (see §3).
- `--refresh` forces a fresh Codex fetch, bypassing the 60 s cache.

### Tray (`mycodexbar-tray`)

Background refresh every `refresh_secs`. The icon is a rendered ARGB pixmap with two horizontal bars
(top: Codex, bottom: Claude), each showing that provider's highest used % in green/amber/red; a
missing provider renders as a grey outline. The tooltip and menu list each window with used % and reset
countdown, the plan, and staleness, followed by "Refresh now" and "Quit".

## 3. Data flow and error handling

### Codex fetch cycle

1. Spawn `<codex_path> -s read-only -a never app-server` with stdin/stdout piped and stderr discarded.
2. Send `{"method":"initialize","id":1,"params":{"clientInfo":{"name":"mycodexbar","title":"mycodexbar","version":<crate version>}}}`,
   then `{"method":"initialized","params":{}}`. The wire format is newline-delimited JSON with no
   `jsonrpc` field.
3. Send `account/read` (id 2) and `account/rateLimits/read` (id 3). Match responses by `id`; ignore
   notifications (messages with `method` and no `id`).
4. Close stdin. If the child is still alive after 2 s, send SIGTERM, then SIGKILL after another 2 s.
5. Timeouts: 15 s for `initialize`, 10 s for each subsequent request.
6. Mapping: use `rateLimitsByLimitId.codex`, falling back to `rateLimits`. `primary`/`secondary` →
   `Window` (`usedPercent`, `windowDurationMins`, `resetsAt` as Unix seconds). Plan comes from the
   rate-limits `planType`, falling back to `account/read` → `account.planType`. `credits` maps directly.
   Account email and ID are never stored or displayed.

Observed response (codex-cli 0.155.1, free plan):

```json
{"id":3,"result":{"rateLimits":{"limitId":"codex","primary":{"usedPercent":39,"windowDurationMins":43200,"resetsAt":1793363124},
 "secondary":null,"credits":{"hasCredits":false,"unlimited":false,"balance":null},"planType":"free"},
 "rateLimitsByLimitId":{"codex":{...same...}}}}
```

### Claude statusline bridge

1. Read stdin to EOF, capped at 1 MiB.
2. Parse JSON leniently. If `rate_limits.five_hour` and/or `rate_limits.seven_day` are present (each with
   `used_percentage` and `resets_at` Unix seconds), build a `Snapshot` with windows "5h" and "Weekly"
   and write `claude.json` atomically. If they are absent, which happens for API-key users and before
   a session's first response, write nothing and keep the previous snapshot.
3. If a wrapped command was given after `--`, run it with the same stdin bytes and print its stdout.
   Otherwise print a compact line, for example `5h 42% · W 15%`.
4. The bridge must never break Claude Code's statusline. Every internal error is swallowed and the
   bridge always exits 0. If the wrapped command fails, print its stdout (possibly empty).

Setup is documented in the README:
`"statusLine": {"type": "command", "command": "mycodexbar claude-statusline"}`, or with
`-- <existing command>` appended to keep an existing statusline.

### Staleness

- A snapshot is stale when older than 15 min (Codex) or 30 min (Claude). Stale snapshots render with
  "as of <relative time>".
- A window whose `resets_at` is in the past renders as "reset — awaiting data" instead of its old
  percentage.

### Errors

```rust
enum SourceError {
    NotInstalled,          // codex binary not found
    NotLoggedIn,           // requiresOpenaiAuth with no account, or auth error → "run `codex login`"
    Timeout(&'static str), // which phase
    ProtocolDrift(String), // unexpected shape; includes a short description
    NoData,                // Claude bridge has never written a snapshot → points to setup docs
    Io(String),
}
```

Each provider is fetched and rendered independently, so one provider's failure never hides the other.
The CLI exits 0 if at least one provider produced data and 1 otherwise. `waybar` always exits 0 and
prints a valid JSON line.

## 4. Testing

- **Unit (core):** parse fixtures. These are the real app-server response (identifiers removed), statusline
  payloads with and without `rate_limits`, and malformed or extra-field variants. Also covered: window
  labelling, staleness, past-reset handling, and Waybar class thresholds.
- **Integration (core):** a fake `codex` script speaking JSONL, run in four modes: normal, hang
  (exercises timeout and kill), error response, and extra notifications interleaved.
- **Bridge (cli):** pipe payloads in and assert on the cache file contents and on stdout passthrough,
  including a failing wrapped command and empty stdin.
- **Manual:** `mycodexbar status` against the real Codex account. The tray is compile-checked only in
  WSL (no SNI host); visual verification needs a desktop session.
