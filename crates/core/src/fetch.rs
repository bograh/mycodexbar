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
            if let Some(max_age) = max_cache_age
                && let Some(s) = cache::load(cache_dir, Provider::Codex)
                && Utc::now() - s.fetched_at < max_age
            {
                return Ok(s);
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
