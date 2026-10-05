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
