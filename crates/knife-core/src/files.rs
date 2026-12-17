//! File access confined to a server's directory.

use crate::error::{Error, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::path::{Component, Path, PathBuf};

pub const MAX_EDITABLE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    /// Path relative to the server root, with `/` separators.
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<DateTime<Utc>>,
}

/// Resolve a relative path inside `root`, rejecting anything that escapes it.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = rel.replace('\\', "/");
    let mut out = root.to_path_buf();
    for comp in Path::new(rel.trim_start_matches('/')).components() {
        match comp {
            Component::Normal(c) => out.push(c),
            Component::CurDir => {}
            _ => return Err(Error::PathOutsideRoot),
        }
    }
    // Follow symlinks only if they stay within the root.
    if out.exists() {
        let canon_root = dunce(root)?;
        let canon = dunce(&out)?;
        if !canon.starts_with(&canon_root) {
            return Err(Error::PathOutsideRoot);
        }
    }
    Ok(out)
}

fn dunce(p: &Path) -> Result<PathBuf> {
    let c = std::fs::canonicalize(p)?;
    // Strip the Windows verbatim prefix so comparisons work consistently.
    let s = c.to_string_lossy();
    Ok(s.strip_prefix(r"\\?\").map(PathBuf::from).unwrap_or(c))
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

pub fn list(root: &Path, rel: &str) -> Result<Vec<FileEntry>> {
    let dir = resolve(root, rel)?;
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let path = entry.path();
        out.push(FileEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            path: rel_of(root, &path),
            dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: meta.modified().ok().map(DateTime::<Utc>::from),
        });
    }
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextFile {
    pub content: String,
    pub modified: Option<DateTime<Utc>>,
}

pub fn read_text(root: &Path, rel: &str) -> Result<TextFile> {
    let path = resolve(root, rel)?;
    let meta = std::fs::metadata(&path)?;
    if meta.len() > MAX_EDITABLE_BYTES {
        return Err(Error::Unsupported("This file is too large to edit in Knife".into()));
    }
    let bytes = std::fs::read(&path)?;
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return Err(Error::Unsupported("This is a binary file and cannot be edited as text".into()));
    }
    Ok(TextFile { content: String::from_utf8_lossy(&bytes).into_owned(), modified: meta.modified().ok().map(DateTime::<Utc>::from) })
}

/// Save a text file. When `expected_modified` is given and the file changed on disk
/// since it was opened, the save is refused instead of silently overwriting.
pub fn write_text(root: &Path, rel: &str, content: &str, expected_modified: Option<DateTime<Utc>>) -> Result<TextFile> {
    let path = resolve(root, rel)?;
    if let (Some(expected), Ok(meta)) = (expected_modified, std::fs::metadata(&path)) {
        if let Ok(m) = meta.modified() {
            let current = DateTime::<Utc>::from(m);
            if (current - expected).num_milliseconds().abs() > 1 {
                return Err(Error::Conflict);
            }
        }
    }
    crate::store::write_atomic(&path, content.as_bytes())?;
    let meta = std::fs::metadata(&path)?;
    Ok(TextFile { content: String::new(), modified: meta.modified().ok().map(DateTime::<Utc>::from) })
}

fn valid_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
        return Err(Error::validation("Name", "cannot be empty or contain slashes"));
    }
    #[cfg(windows)]
    if name.contains(['<', '>', ':', '"', '|', '?', '*']) {
        return Err(Error::validation("Name", "contains characters Windows does not allow"));
    }
    Ok(())
}

pub fn create(root: &Path, parent: &str, name: &str, dir: bool) -> Result<String> {
    valid_name(name)?;
    let path = resolve(root, parent)?.join(name);
    if path.exists() {
        return Err(Error::AlreadyExists { path: PathBuf::from(name) });
    }
    if dir {
        std::fs::create_dir_all(&path)?;
    } else {
        std::fs::write(&path, b"")?;
    }
    Ok(rel_of(root, &path))
}

pub fn rename(root: &Path, rel: &str, new_name: &str) -> Result<String> {
    valid_name(new_name)?;
    let from = resolve(root, rel)?;
    if from == root {
        return Err(Error::PathOutsideRoot);
    }
    let to = from.parent().ok_or(Error::PathOutsideRoot)?.join(new_name);
    if to.exists() {
        return Err(Error::AlreadyExists { path: PathBuf::from(new_name) });
    }
    std::fs::rename(&from, &to)?;
    Ok(rel_of(root, &to))
}

/// Move files to the system trash so deletions can be undone.
pub fn delete(root: &Path, rels: &[String]) -> Result<()> {
    let mut paths = Vec::new();
    for rel in rels {
        let p = resolve(root, rel)?;
        if p == root {
            return Err(Error::PathOutsideRoot);
        }
        paths.push(p);
    }
    trash::delete_all(&paths).map_err(|e| Error::other(format!("Could not move to trash: {e}")))
}

/// Copy files from elsewhere on the computer into a folder of the server.
pub fn import(root: &Path, parent: &str, sources: &[PathBuf]) -> Result<Vec<String>> {
    let dest_dir = resolve(root, parent)?;
    let mut out = Vec::new();
    for src in sources {
        let name = src.file_name().ok_or_else(|| Error::validation("file", "has no name"))?;
        let dest = dest_dir.join(name);
        if dest.exists() {
            return Err(Error::AlreadyExists { path: PathBuf::from(name) });
        }
        copy_recursive(src, &dest, &[])?;
        out.push(rel_of(root, &dest));
    }
    Ok(out)
}

/// Recursively copy a file or folder, skipping names in `skip`.
pub fn copy_recursive(src: &Path, dest: &Path, skip: &[&str]) -> Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.is_dir() {
        std::fs::create_dir_all(dest)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let name = entry.file_name();
            if skip.iter().any(|s| name.to_string_lossy() == *s) {
                continue;
            }
            copy_recursive(&entry.path(), &dest.join(&name), skip)?;
        }
    } else if meta.is_file() {
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::copy(src, dest)?;
    }
    Ok(())
}

pub fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    if let Ok(rd) = std::fs::read_dir(path) {
        for e in rd.flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => total += dir_size(&e.path()),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confinement() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(resolve(root, "../x").is_err());
        assert!(resolve(root, "a/../../x").is_err());
        assert!(resolve(root, "/etc/passwd").unwrap().starts_with(root));
        let p = create(root, "", "config", true).unwrap();
        let f = create(root, &p, "a.yml", false).unwrap();
        assert_eq!(f, "config/a.yml");
        let saved = write_text(root, &f, "a: 1\n", None).unwrap();
        assert_eq!(read_text(root, &f).unwrap().content, "a: 1\n");
        // Stale writes are refused.
        let stale = saved.modified.unwrap() - chrono::Duration::seconds(10);
        assert!(write_text(root, &f, "a: 2\n", Some(stale)).is_err());
        let renamed = rename(root, &f, "b.yml").unwrap();
        assert_eq!(renamed, "config/b.yml");
        assert!(rename(root, &renamed, "../x").is_err());
        let entries = list(root, "config").unwrap();
        assert_eq!(entries.len(), 1);
        std::fs::write(root.join("bin.dat"), [0u8, 1, 2]).unwrap();
        assert!(read_text(root, "bin.dat").is_err());
    }
}
