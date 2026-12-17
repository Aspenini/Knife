//! Server backups: zip archives of a server folder (or some of its worlds),
//! kept outside the server folder, with a JSON description next to each.
//!
//! Layout: `<backups dir>/<server id>/<backup id>.zip` and `<backup id>.json`.
//! Each zip also carries the description as `knife-backup.json`, so a backup
//! copied elsewhere still explains itself.
//!
//! Restoring never deletes before it has the replacement in hand: the backup
//! is extracted to a temporary folder first, the current files are moved
//! aside, the restored files moved in, and only then is the old copy removed.
//! If anything fails, the old files are moved back.

use crate::error::{Error, Result};
use crate::modpack::safe_relative;
use crate::model::ServerId;
use crate::tasks::TaskHandle;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "knife-backup.json";

/// Top-level entries a full backup leaves out: logs, caches and files the
/// server downloads again by itself. Restores leave them in place too.
pub const FULL_EXCLUDES: [&str; 6] = ["logs", "crash-reports", "cache", "libraries", "versions", "debug"];

/// Files never copied, at any depth.
fn skip_file(name: &str) -> bool {
    name == "session.lock" || name.ends_with(".knife-part") || name.ends_with(".lck")
}

/// Temporary folders Knife creates inside a server folder.
fn is_knife_temp(name: &str) -> bool {
    name.starts_with(".knife-")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BackupScope {
    /// The whole server folder, minus logs, caches and libraries.
    Full,
    /// These world folders (and their Bukkit dimension folders).
    Worlds { names: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupReason {
    Manual,
    Scheduled,
    /// Taken automatically before restoring another backup.
    BeforeRestore,
}

impl BackupReason {
    /// Automatic backups count against the retention limit; manual ones never
    /// get deleted by Knife.
    pub fn automatic(self) -> bool {
        self != BackupReason::Manual
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub id: String,
    pub server_id: ServerId,
    pub server_name: String,
    pub created_at: DateTime<Utc>,
    pub scope: BackupScope,
    pub reason: BackupReason,
    #[serde(default)]
    pub note: String,
    /// Software and version when the backup was taken.
    pub kind: crate::ServerKind,
    pub version: String,
    /// Top-level entries the backup contains.
    pub entries: Vec<String>,
    pub files: u64,
    /// Size of the files before compression.
    pub original_bytes: u64,
    /// Size of the zip file (not stored in the manifest inside the zip).
    #[serde(default)]
    pub size: u64,
    /// Full path of the zip file (filled in when listing).
    #[serde(default)]
    pub path: PathBuf,
}

/// Per-server backup preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupSettings {
    /// Automatic backups to keep; older ones are deleted. 0 keeps all.
    pub keep: u32,
    /// What scheduled backups contain.
    pub scheduled_scope: ScheduledScope,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScheduledScope {
    #[default]
    Full,
    ActiveWorld,
}

impl Default for BackupSettings {
    fn default() -> Self {
        BackupSettings { keep: 10, scheduled_scope: ScheduledScope::Full }
    }
}

pub fn server_dir(backups_root: &Path, server: ServerId) -> PathBuf {
    backups_root.join(server.to_string())
}

/// Top-level entries of `server_dir` that a backup with `scope` contains.
pub fn entries_for(server_dir: &Path, scope: &BackupScope) -> Result<Vec<String>> {
    let mut out = Vec::new();
    match scope {
        BackupScope::Full => {
            for e in std::fs::read_dir(server_dir)?.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if FULL_EXCLUDES.contains(&name.as_str()) || is_knife_temp(&name) || skip_file(&name) {
                    continue;
                }
                out.push(name);
            }
        }
        BackupScope::Worlds { names } => {
            for n in names {
                for f in crate::worlds::world_folders(server_dir, n) {
                    if server_dir.join(&f).is_dir() && !out.contains(&f) {
                        out.push(f);
                    }
                }
            }
            if out.is_empty() {
                return Err(Error::validation("Worlds", "none of the chosen worlds exist yet"));
            }
        }
    }
    out.sort();
    Ok(out)
}

fn walk(base: &Path, rel: &Path, out: &mut Vec<(PathBuf, u64)>) -> Result<()> {
    let path = base.join(rel);
    let meta = std::fs::symlink_metadata(&path)?;
    if meta.is_dir() {
        let mut children: Vec<_> = std::fs::read_dir(&path)?.flatten().collect();
        children.sort_by_key(|e| e.file_name());
        for c in children {
            let name = c.file_name().to_string_lossy().into_owned();
            if skip_file(&name) {
                continue;
            }
            walk(base, &rel.join(&name), out)?;
        }
    } else if meta.is_file() {
        out.push((rel.to_path_buf(), meta.len()));
    }
    // Links are left out on purpose: restoring them could point outside.
    Ok(())
}

/// Already-compressed formats are stored as they are; recompressing them
/// costs time and saves nothing.
fn stored(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("mca" | "mcr" | "mcc" | "jar" | "zip" | "gz" | "png" | "jpg" | "ogg" | "dat" | "dat_old" | "xz" | "7z")
    )
}

fn zip_name(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// Write the backup archive. `info` must have `entries` set; `files` and
/// `original_bytes` are filled in. The zip is written to a temporary name and
/// renamed when complete; a failed or cancelled backup leaves nothing behind.
pub fn write(server_dir: &Path, dest_zip: &Path, info: &mut BackupInfo, task: &TaskHandle) -> Result<()> {
    let mut files = Vec::new();
    for e in &info.entries {
        walk(server_dir, Path::new(e), &mut files)?;
    }
    let total: u64 = files.iter().map(|f| f.1).sum();
    info.files = files.len() as u64;
    info.original_bytes = total;

    std::fs::create_dir_all(dest_zip.parent().unwrap())?;
    let part = dest_zip.with_extension("zip.knife-part");
    let r = (|| -> Result<()> {
        let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(&part)?));
        let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(6));
        let store = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut done = 0u64;
        let mut buf = vec![0u8; 256 * 1024];
        for (rel, size) in &files {
            task.check()?;
            let opts = if stored(rel) { store } else { deflate }.large_file(*size >= u32::MAX as u64);
            let mut f = match std::fs::File::open(server_dir.join(rel)) {
                Ok(f) => f,
                // Files that vanish mid-backup (temporary files) are skipped.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(Error::other(format!("Could not read {}: {e}", rel.display()))),
            };
            zip.start_file(zip_name(rel), opts).map_err(|e| Error::other(e.to_string()))?;
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                zip.write_all(&buf[..n])?;
                done += n as u64;
                task.bytes(done, Some(total));
            }
        }
        let manifest = serde_json::to_vec_pretty(&info)?;
        zip.start_file(MANIFEST, deflate).map_err(|e| Error::other(e.to_string()))?;
        zip.write_all(&manifest)?;
        let mut inner = zip.finish().map_err(|e| Error::other(e.to_string()))?;
        inner.flush()?;
        Ok(())
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, dest_zip)?;
    info.size = std::fs::metadata(dest_zip).map(|m| m.len()).unwrap_or(0);
    info.path = dest_zip.to_path_buf();
    crate::store::write_atomic(&dest_zip.with_extension("json"), &serde_json::to_vec_pretty(&info)?)?;
    Ok(())
}

fn read_manifest(zip_path: &Path) -> Option<BackupInfo> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(zip_path).ok()?).ok()?;
    let mut s = String::new();
    zip.by_name(MANIFEST).ok()?.read_to_string(&mut s).ok()?;
    serde_json::from_str(&s).ok()
}

/// Backups in a server's backup folder, newest first.
pub fn list(dir: &Path) -> Vec<BackupInfo> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().map(|x| x != "zip").unwrap_or(true) {
            continue;
        }
        let side = std::fs::read(path.with_extension("json")).ok().and_then(|b| serde_json::from_slice::<BackupInfo>(&b).ok());
        let Some(mut info) = side.or_else(|| read_manifest(&path)) else { continue };
        info.id = path.file_stem().unwrap().to_string_lossy().into_owned();
        info.size = e.metadata().map(|m| m.len()).unwrap_or(0);
        info.path = path;
        out.push(info);
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.created_at));
    out
}

/// A file-name-safe id for a new backup.
pub fn new_id(now: DateTime<Utc>, reason: BackupReason) -> String {
    let tag = match reason {
        BackupReason::Manual => "manual",
        BackupReason::Scheduled => "scheduled",
        BackupReason::BeforeRestore => "before-restore",
    };
    format!("{}-{tag}-{}", now.format("%Y%m%d-%H%M%S"), &uuid::Uuid::new_v4().simple().to_string()[..6])
}

/// Validate a backup id (it comes from the frontend and names a file).
pub fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(Error::validation("Backup", "is not a valid backup id"));
    }
    Ok(())
}

pub fn delete(dir: &Path, id: &str) -> Result<()> {
    check_id(id)?;
    let zip = dir.join(format!("{id}.zip"));
    if !zip.is_file() {
        return Err(Error::other("This backup no longer exists"));
    }
    std::fs::remove_file(&zip)?;
    let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    Ok(())
}

/// Delete the oldest automatic backups beyond `keep`. Returns the ids removed.
pub fn prune(dir: &Path, keep: u32) -> Vec<String> {
    if keep == 0 {
        return Vec::new();
    }
    let auto: Vec<BackupInfo> = list(dir).into_iter().filter(|b| b.reason.automatic()).collect();
    let mut removed = Vec::new();
    for b in auto.into_iter().skip(keep as usize) {
        if delete(dir, &b.id).is_ok() {
            removed.push(b.id);
        }
    }
    removed
}

/// Replace the server's files with the backup's. For a full backup, every
/// top-level entry not in the backup is moved aside too (except logs, caches
/// and libraries), so the folder ends up as it was. For a worlds backup, only
/// the backed-up worlds are replaced.
pub fn restore(server_dir: &Path, zip_path: &Path, info: &BackupInfo, task: &TaskHandle) -> Result<()> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let staging = server_dir.join(format!(".knife-restore-{token}"));
    let old = server_dir.join(format!(".knife-replaced-{token}"));

    // 1. Extract into a staging folder.
    task.stage("Extracting backup");
    let extract = (|| -> Result<()> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(zip_path)?).map_err(|e| Error::Incompatible(format!("The backup file is damaged: {e}")))?;
        let total: u64 = (0..zip.len()).filter_map(|i| zip.by_index_raw(i).ok().map(|f| f.size())).sum::<u64>().max(1);
        let mut done = 0u64;
        for i in 0..zip.len() {
            task.check()?;
            let mut f = zip.by_index(i).map_err(|e| Error::Incompatible(format!("The backup file is damaged: {e}")))?;
            let name = f.name().to_string();
            if name == MANIFEST || f.is_dir() {
                continue;
            }
            if f.unix_mode().map(|m| m & 0o170000 == 0o120000).unwrap_or(false) {
                return Err(Error::Incompatible(format!("The backup contains a link ({name}), which is not allowed.")));
            }
            let out = staging.join(safe_relative(&name)?);
            std::fs::create_dir_all(out.parent().unwrap())?;
            let mut w = std::fs::File::create(&out)?;
            done += std::io::copy(&mut f, &mut w)?;
            task.bytes(done, Some(total));
        }
        Ok(())
    })();
    if let Err(e) = extract {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }

    // 2. Swap: move what will be replaced aside, then move the restored files in.
    task.stage("Replacing files");
    task.set_cancellable(false);
    let mut to_replace: Vec<String> = info.entries.clone();
    if matches!(info.scope, BackupScope::Full) {
        for e in std::fs::read_dir(server_dir)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !FULL_EXCLUDES.contains(&name.as_str()) && !is_knife_temp(&name) && !to_replace.contains(&name) {
                to_replace.push(name);
            }
        }
    }
    let mut moved: Vec<String> = Vec::new();
    let mut placed: Vec<String> = Vec::new();
    let swap = (|| -> Result<()> {
        std::fs::create_dir_all(&old)?;
        for name in &to_replace {
            let src = server_dir.join(name);
            if src.exists() {
                std::fs::rename(&src, old.join(name)).map_err(|e| Error::other(format!("Could not move {name} aside (is a file open in another program?): {e}")))?;
                moved.push(name.clone());
            }
        }
        for e in std::fs::read_dir(&staging)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            std::fs::rename(e.path(), server_dir.join(&name))?;
            placed.push(name);
        }
        Ok(())
    })();
    if let Err(e) = swap {
        // Roll back: take out what was placed, put the originals back.
        for name in &placed {
            let _ = std::fs::rename(server_dir.join(name), staging.join(name));
        }
        for name in &moved {
            let _ = std::fs::rename(old.join(name), server_dir.join(name));
        }
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_dir_all(&old);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&staging);
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(scope: BackupScope, reason: BackupReason, entries: Vec<String>) -> BackupInfo {
        BackupInfo {
            id: String::new(),
            server_id: uuid::Uuid::nil(),
            server_name: "t".into(),
            created_at: Utc::now(),
            scope,
            reason,
            note: String::new(),
            kind: crate::ServerKind::Paper,
            version: "26.4.1".into(),
            entries,
            files: 0,
            original_bytes: 0,
            size: 0,
            path: PathBuf::new(),
        }
    }

    fn server() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for (f, c) in [
            ("server.properties", "level-name=world\n"),
            ("world/level.dat", "level"),
            ("world/region/r.0.0.mca", "region"),
            ("world/session.lock", "lock"),
            ("world_nether/level.dat", "nether"),
            ("plugins/a.jar", "jar"),
            ("logs/latest.log", "log"),
            ("libraries/lib.jar", "lib"),
        ] {
            std::fs::create_dir_all(p.join(f).parent().unwrap()).unwrap();
            std::fs::write(p.join(f), c).unwrap();
        }
        d
    }

    #[test]
    fn full_backup_and_restore_round_trip() {
        let s = server();
        let backups = tempfile::tempdir().unwrap();
        let entries = entries_for(s.path(), &BackupScope::Full).unwrap();
        assert_eq!(entries, vec!["plugins", "server.properties", "world", "world_nether"]);
        let mut i = info(BackupScope::Full, BackupReason::Manual, entries);
        let zip = backups.path().join("b1.zip");
        write(s.path(), &zip, &mut i, &TaskHandle::detached()).unwrap();
        assert_eq!(i.files, 5, "session.lock and excluded folders are left out");
        assert!(i.size > 0);
        assert!(!backups.path().join("b1.zip.knife-part").exists());

        // Change things after the backup.
        std::fs::write(s.path().join("world/level.dat"), "changed").unwrap();
        std::fs::write(s.path().join("plugins/b.jar"), "new plugin").unwrap();
        std::fs::write(s.path().join("added.txt"), "new file").unwrap();
        std::fs::write(s.path().join("logs/latest.log"), "newer log").unwrap();

        let listed = list(backups.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "b1");
        restore(s.path(), &zip, &listed[0], &TaskHandle::detached()).unwrap();
        assert_eq!(std::fs::read_to_string(s.path().join("world/level.dat")).unwrap(), "level");
        assert!(!s.path().join("plugins/b.jar").exists(), "full restore returns the folder to the backed-up state");
        assert!(!s.path().join("added.txt").exists());
        assert_eq!(std::fs::read_to_string(s.path().join("logs/latest.log")).unwrap(), "newer log", "logs are left alone");
        assert!(s.path().join("libraries/lib.jar").is_file());
        assert!(std::fs::read_dir(s.path()).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".knife-")));
    }

    #[test]
    fn world_backup_restores_only_that_world() {
        let s = server();
        let backups = tempfile::tempdir().unwrap();
        let scope = BackupScope::Worlds { names: vec!["world".into()] };
        let entries = entries_for(s.path(), &scope).unwrap();
        assert_eq!(entries, vec!["world", "world_nether"], "Bukkit dimension folders come along");
        let mut i = info(scope, BackupReason::Scheduled, entries);
        let zip = backups.path().join("w.zip");
        write(s.path(), &zip, &mut i, &TaskHandle::detached()).unwrap();
        std::fs::write(s.path().join("world/level.dat"), "changed").unwrap();
        std::fs::write(s.path().join("plugins/b.jar"), "kept").unwrap();
        restore(s.path(), &zip, &list(backups.path())[0], &TaskHandle::detached()).unwrap();
        assert_eq!(std::fs::read_to_string(s.path().join("world/level.dat")).unwrap(), "level");
        assert!(s.path().join("plugins/b.jar").is_file(), "a world restore leaves the rest alone");
    }

    #[test]
    fn cancelled_backup_leaves_nothing_and_retention_keeps_manual() {
        let s = server();
        let backups = tempfile::tempdir().unwrap();
        let task = TaskHandle::detached();
        task.token().cancel();
        let mut i = info(BackupScope::Full, BackupReason::Manual, entries_for(s.path(), &BackupScope::Full).unwrap());
        assert!(write(s.path(), &backups.path().join("c.zip"), &mut i, &task).is_err());
        assert_eq!(std::fs::read_dir(backups.path()).unwrap().count(), 0);

        let entries = entries_for(s.path(), &BackupScope::Full).unwrap();
        for (n, reason) in [("a", BackupReason::Scheduled), ("b", BackupReason::Manual), ("c", BackupReason::Scheduled), ("d", BackupReason::Scheduled)] {
            let mut i = info(BackupScope::Full, reason, entries.clone());
            i.created_at = Utc::now() + chrono::Duration::seconds(n.as_bytes()[0] as i64);
            write(s.path(), &backups.path().join(format!("{n}.zip")), &mut i, &TaskHandle::detached()).unwrap();
        }
        let removed = prune(backups.path(), 2);
        assert_eq!(removed, vec!["a"], "oldest automatic backup goes");
        let left: Vec<String> = list(backups.path()).into_iter().map(|b| b.id).collect();
        assert_eq!(left, vec!["d", "c", "b"]);
        assert!(check_id("../x").is_err());
        assert!(delete(backups.path(), "nope").is_err());
    }

    #[test]
    fn unsafe_backup_is_refused_without_touching_files() {
        let s = server();
        let backups = tempfile::tempdir().unwrap();
        let zip = backups.path().join("evil.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("world/level.dat", o).unwrap();
            z.write_all(b"x").unwrap();
            z.start_file("../outside.txt", o).unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        let i = info(BackupScope::Worlds { names: vec!["world".into()] }, BackupReason::Manual, vec!["world".into()]);
        assert!(restore(s.path(), &zip, &i, &TaskHandle::detached()).is_err());
        assert_eq!(std::fs::read_to_string(s.path().join("world/level.dat")).unwrap(), "level");
        assert!(!s.path().parent().unwrap().join("outside.txt").exists());
    }
}
