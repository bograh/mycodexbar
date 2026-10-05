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
