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
