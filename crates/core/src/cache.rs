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
