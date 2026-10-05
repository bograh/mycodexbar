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
