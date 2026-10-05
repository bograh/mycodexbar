//! Codex provider: talks to the user's own `codex app-server` over JSON-RPC.

mod parse;
mod rpc;

pub use parse::{check_account, parse_snapshot};
pub use rpc::{CodexAppServer, Timeouts};
