//! Persistence of settings and server registrations as JSON files.

use crate::error::Result;
use crate::model::{AppSettings, ServerConfig};
use serde::{de::DeserializeOwned, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Paths { root: root.into() }
    }
    pub fn settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn servers_file(&self) -> PathBuf {
        self.root.join("servers.json")
    }
    pub fn default_servers_dir(&self) -> PathBuf {
        self.root.join("servers")
    }
    pub fn java_dir(&self) -> PathBuf {
        self.root.join("java")
    }
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }
    pub fn content_meta_dir(&self) -> PathBuf {
        self.root.join("content")
    }
    pub fn temp_dir(&self) -> PathBuf {
        self.root.join("tmp")
    }
}

/// Write a file atomically: write to a sibling temp file, then rename over the target.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.knife-tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    std::fs::write(&tmp, bytes)?;
    // On Windows rename fails if the target is momentarily locked by a scanner; retry briefly.
    let mut last = None;
    for _ in 0..5 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last.unwrap().into())
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    write_atomic(path, &bytes)
}

/// Read a JSON file, returning `None` when it does not exist.
/// A corrupt file is moved aside (never silently discarded) and treated as missing.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(v) => Ok(Some(v)),
            Err(e) => {
                let backup = path.with_extension(format!(
                    "corrupt-{}.json",
                    chrono::Utc::now().format("%Y%m%d%H%M%S")
                ));
                tracing::error!("{} is corrupt ({e}); moved to {}", path.display(), backup.display());
                std::fs::rename(path, &backup)?;
                Ok(None)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn load_settings(paths: &Paths) -> Result<AppSettings> {
    let mut settings: AppSettings = read_json(&paths.settings_file())?.unwrap_or_default();
    if settings.servers_dir.as_os_str().is_empty() {
        settings.servers_dir = paths.default_servers_dir();
    }
    Ok(settings)
}

pub fn save_settings(paths: &Paths, settings: &AppSettings) -> Result<()> {
    write_json(&paths.settings_file(), settings)
}

pub fn load_servers(paths: &Paths) -> Result<Vec<ServerConfig>> {
    Ok(read_json(&paths.servers_file())?.unwrap_or_default())
}

pub fn save_servers(paths: &Paths, servers: &[ServerConfig]) -> Result<()> {
    write_json(&paths.servers_file(), &servers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_roundtrip_and_corrupt_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let mut s = load_settings(&paths).unwrap();
        assert_eq!(s.servers_dir, paths.default_servers_dir());
        s.default_memory_mb = 1234;
        save_settings(&paths, &s).unwrap();
        assert_eq!(load_settings(&paths).unwrap().default_memory_mb, 1234);

        std::fs::write(paths.servers_file(), b"{not json").unwrap();
        assert!(load_servers(&paths).unwrap().is_empty());
        // The corrupt file was kept aside.
        let kept = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().contains("corrupt"));
        assert!(kept);
    }
}
