//! Applying a Modrinth modpack to a server that already exists: add the pack's
//! mods that are missing and put the pack's version of those that differ, for
//! example to undo updates so the server matches players' clients again.
//!
//! Installed jars are matched to the pack's files by checksum (already the same),
//! then by Modrinth project or file name (a different version). Everything is
//! downloaded into a staging folder first, so a failed download leaves the server
//! as it was; replaced jars go to the system trash.

use super::{jar, modrinth, ContentStore, InstalledItem, Provider, SourceRef, DISABLED_SUFFIX};
use crate::download::{sha1_file, Http};
use crate::error::{Error, Result};
use crate::kind::ServerKind;
use crate::model::ServerConfig;
use crate::modpack::{self, Download, ServerSupport};
use crate::tasks::TaskHandle;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ApplyAction {
    /// Not on the server yet.
    Add,
    /// On the server in another version.
    Replace,
    /// The server already has exactly this file.
    Unchanged,
}

/// One file of the pack, compared with the server.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyItem {
    /// Path in the pack, e.g. `mods/sodium.jar`.
    pub path: String,
    pub title: Option<String>,
    pub size: u64,
    pub server: ServerSupport,
    pub bundled: bool,
    pub action: ApplyAction,
    /// Installed files this replaces (content keys, or paths for other files).
    pub replaces: Vec<String>,
    /// Version on the server now, when known.
    pub current_version: Option<String>,
    /// Version in the pack, when known.
    pub pack_version: Option<String>,
    /// Applied unless the user turns it off.
    pub included: bool,
    /// Cannot be applied (reason shown to the user).
    pub problem: Option<String>,
    pub client_only_on_modrinth: bool,
}

/// An installed mod the pack does not have.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraItem {
    pub key: String,
    pub title: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyPreview {
    pub name: String,
    pub version_id: String,
    pub minecraft: String,
    pub kind: ServerKind,
    pub loader: Option<String>,
    pub items: Vec<ApplyItem>,
    pub extra: Vec<ExtraItem>,
    /// Files other than jars in the pack's overrides (mostly configs).
    pub config_files: usize,
    pub warnings: Vec<String>,
    /// Why this pack cannot be applied to this server, if it cannot.
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyModpack {
    pub path: PathBuf,
    /// Pack paths the user turned off.
    #[serde(default)]
    pub excluded: Vec<String>,
    /// Also copy the pack's other override files (configs), replacing the server's.
    #[serde(default)]
    pub overrides: bool,
    /// Move installed mods the pack does not have to the trash.
    #[serde(default)]
    pub remove_extra: bool,
}

/// The comparison, plus what applying needs to record sources.
struct Analysis {
    preview: ApplyPreview,
    sources: HashMap<String, SourceRef>,
    installed: Vec<InstalledItem>,
}

/// The project ID in a Modrinth CDN link (`cdn.modrinth.com/data/<project>/versions/...`).
fn project_from_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://cdn.modrinth.com/data/")?;
    let id = rest.split('/').next()?;
    (!id.is_empty()).then(|| id.to_string())
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether a pack path is a jar directly in the server's mods or plugins folder.
fn in_content_dir(path: &str, dir: &str) -> bool {
    match path.split_once('/') {
        Some((first, rest)) => first.eq_ignore_ascii_case(dir) && !rest.contains('/') && rest.to_ascii_lowercase().ends_with(".jar"),
        None => false,
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Error::other(e.to_string()))?
}

/// Compare a pack with the server. Nothing is written.
pub async fn preview(http: &Http, store: &ContentStore, cfg: &ServerConfig, pack: &Path) -> Result<ApplyPreview> {
    Ok(analyze(http, store, cfg, pack).await?.preview)
}

async fn analyze(http: &Http, store: &ContentStore, cfg: &ServerConfig, pack: &Path) -> Result<Analysis> {
    if !pack.is_file() {
        return Err(Error::validation("Modpack", "file does not exist"));
    }
    let content_dir = cfg.kind.content_dir().ok_or_else(|| Error::Unsupported("This server type has no mods".into()))?;
    let (p, p2) = (pack.to_path_buf(), pack.to_path_buf());
    let mut info = blocking(move || modpack::inspect(&p)).await?;
    modpack::check_with_modrinth(http, &mut info).await;
    let index = modpack::read_pack_index(pack).await?;
    let override_keys = blocking(move || modpack::override_keys(&p2)).await?;

    // Installed files with their hashes.
    let (store_dir, c) = (store.meta_dir.clone(), cfg.clone());
    let installed: Vec<(InstalledItem, String)> = blocking(move || {
        let items = ContentStore::new(store_dir).installed(&c)?;
        Ok(items.into_iter().filter_map(|i| sha1_file(&c.path.join(&i.path)).ok().map(|h| (i, h))).collect())
    })
    .await?;

    // Ask Modrinth which project each file belongs to: the pack's and untracked installed ones.
    let mut hashes: Vec<String> = info.files.iter().filter_map(|f| f.sha1.clone()).collect();
    hashes.extend(installed.iter().filter(|(i, _)| i.source.is_none()).map(|(_, h)| h.clone()));
    hashes.sort();
    hashes.dedup();
    let identified = modrinth::identify(http, &hashes).await.unwrap_or_default();
    let mut project_ids: Vec<String> = identified.values().map(|v| v.project_id.clone()).collect();
    project_ids.sort();
    project_ids.dedup();
    let mut projects = HashMap::new();
    for chunk in project_ids.chunks(100) {
        if let Ok(list) = modrinth::projects(http, chunk).await {
            projects.extend(list.into_iter().map(|p| (p.id.clone(), p)));
        }
    }
    let project_of_installed = |i: &InstalledItem, hash: &str| -> Option<String> {
        i.source.as_ref().filter(|s| s.provider == Provider::Modrinth).map(|s| s.project_id.clone()).or_else(|| identified.get(hash).map(|v| v.project_id.clone()))
    };
    let version_of_installed = |i: &InstalledItem, hash: &str| -> Option<String> {
        i.source.as_ref().map(|s| s.version_number.clone()).or_else(|| identified.get(hash).map(|v| v.version_number.clone())).or(i.meta.version.clone())
    };
    let urls: HashMap<&str, &Vec<String>> = index.files.iter().map(|f| (f.path.as_str(), &f.downloads)).collect();

    let mut matched: HashSet<String> = HashSet::new();
    let mut items = Vec::new();
    let mut sources = HashMap::new();
    for f in &info.files {
        // Never installed on a server, so nothing to compare.
        if f.server == ServerSupport::Unsupported {
            continue;
        }
        let version = f.sha1.as_ref().and_then(|h| identified.get(h));
        let project = version.map(|v| v.project_id.clone()).or_else(|| urls.get(f.path.as_str()).and_then(|u| u.iter().find_map(|u| project_from_url(u))));
        if let (Some(v), Some(p)) = (version, projects.get(&version.map(|v| v.project_id.clone()).unwrap_or_default())) {
            sources.insert(
                f.path.clone(),
                SourceRef {
                    provider: Provider::Modrinth,
                    project_id: v.project_id.clone(),
                    version_id: v.id.clone(),
                    version_number: v.version_number.clone(),
                    title: p.title.clone(),
                    icon_url: p.icon_url.clone(),
                },
            );
        }

        let (action, replaces, current_version) = if in_content_dir(&f.path, content_dir) {
            let same: Vec<&(InstalledItem, String)> = installed.iter().filter(|(_, h)| Some(h) == f.sha1.as_ref()).collect();
            if !same.is_empty() {
                for (i, _) in &same {
                    matched.insert(i.key.clone());
                }
                (ApplyAction::Unchanged, Vec::new(), version.map(|v| v.version_number.clone()))
            } else {
                let name = file_name(&f.path);
                let others: Vec<&(InstalledItem, String)> = installed
                    .iter()
                    .filter(|(i, h)| !matched.contains(&i.key) && (i.key.eq_ignore_ascii_case(name) || (project.is_some() && project_of_installed(i, h) == project)))
                    .collect();
                if others.is_empty() {
                    (ApplyAction::Add, Vec::new(), None)
                } else {
                    for (i, _) in &others {
                        matched.insert(i.key.clone());
                    }
                    let current = others.first().and_then(|(i, h)| version_of_installed(i, h));
                    (ApplyAction::Replace, others.iter().map(|(i, _)| i.key.clone()).collect(), current)
                }
            }
        } else {
            // Another file, such as a resource pack or config: compare by path.
            match modpack::safe_relative(&f.path).map(|rel| cfg.path.join(rel)) {
                Ok(target) if target.is_file() => {
                    if sha1_file(&target).ok().as_ref() == f.sha1.as_ref() {
                        (ApplyAction::Unchanged, Vec::new(), None)
                    } else {
                        (ApplyAction::Replace, vec![f.path.clone()], None)
                    }
                }
                _ => (ApplyAction::Add, Vec::new(), None),
            }
        };
        items.push(ApplyItem {
            path: f.path.clone(),
            title: f.title.clone().or_else(|| sources.get(&f.path).map(|s| s.title.clone())),
            size: f.size,
            server: f.server,
            bundled: f.bundled,
            action,
            replaces,
            current_version,
            pack_version: version.map(|v| v.version_number.clone()),
            included: f.problem.is_none() && !f.client_only_on_modrinth && action != ApplyAction::Unchanged,
            problem: f.problem.clone(),
            client_only_on_modrinth: f.client_only_on_modrinth,
        });
    }

    let extra = installed
        .iter()
        .filter(|(i, _)| !matched.contains(&i.key))
        .map(|(i, h)| ExtraItem {
            key: i.key.clone(),
            title: i.source.as_ref().map(|s| s.title.clone()).or(i.meta.name.clone()).unwrap_or(i.key.clone()),
            version: version_of_installed(i, h),
        })
        .collect();

    let blocked = if info.kind != cfg.kind {
        Some(format!("This modpack is for {} servers, but {} runs {}.", info.kind.name(), cfg.name, cfg.kind.name()))
    } else if cfg.version != "latest" && cfg.version != info.minecraft {
        Some(format!(
            "This modpack is for Minecraft {}, but {} runs {}. Change the server's version under Settings, Software, first.",
            info.minecraft, cfg.name, cfg.version
        ))
    } else {
        None
    };
    let mut warnings = info.warnings.clone();
    if let (Some(pack), Some(server)) = (&info.loader, &cfg.build) {
        if blocked.is_none() && pack != server {
            warnings.insert(0, format!("The pack was made for {} {pack}; this server has {server}. Mods usually still work, but you can match it under Settings, Software.", info.kind.name()));
        }
    }
    let config_files = override_keys.iter().filter(|k| !modpack::is_jar(Path::new(k))).count();

    Ok(Analysis {
        preview: ApplyPreview {
            name: info.name,
            version_id: info.version_id,
            minecraft: info.minecraft,
            kind: info.kind,
            loader: info.loader,
            items,
            extra,
            config_files,
            warnings,
            blocked,
        },
        sources,
        installed: installed.into_iter().map(|(i, _)| i).collect(),
    })
}

/// Move a file to the system trash, or delete it where there is none.
fn discard(path: &Path) -> Result<()> {
    trash::delete(path)
        .or_else(|_| std::fs::remove_file(path).map_err(|e| trash::Error::Unknown { description: e.to_string() }))
        .map_err(|e| Error::other(format!("Could not remove {}: {e}", path.display())))
}

/// Move `from` to `to`, across volumes too.
fn put(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if to.exists() {
        std::fs::remove_file(to)?;
    }
    if std::fs::rename(from, to).is_err() {
        std::fs::copy(from, to)?;
        let _ = std::fs::remove_file(from);
    }
    Ok(())
}

/// Apply a pack to a stopped server. `tmp` holds the staging folder.
pub async fn apply(http: &Http, store: &ContentStore, cfg: &ServerConfig, req: &ApplyModpack, tmp: &Path, task: &TaskHandle) -> Result<()> {
    task.stage("Comparing the modpack with the server");
    // Compare again: the server may have changed since the preview.
    let Analysis { preview, sources, installed } = analyze(http, store, cfg, &req.path).await?;
    if let Some(why) = preview.blocked {
        return Err(Error::Incompatible(why));
    }
    let excluded: HashSet<&str> = req.excluded.iter().map(String::as_str).collect();
    let chosen: Vec<&ApplyItem> =
        preview.items.iter().filter(|i| i.action != ApplyAction::Unchanged && i.problem.is_none() && !excluded.contains(i.path.as_str())).collect();
    let content_dir = cfg.kind.content_dir().unwrap_or("mods");

    let staging = tmp.join(format!("apply-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&staging)?;
    let result = async {
        // 1. Download and extract everything into the staging folder.
        let index = modpack::read_pack_index(&req.path).await?;
        let wanted: HashSet<&str> = chosen.iter().filter(|i| !i.bundled).map(|i| i.path.as_str()).collect();
        let jobs = modpack::server_downloads(&index, |f| wanted.contains(f.path.as_str()))
            .into_iter()
            .map(|(f, rel)| Download::new(f, staging.join(rel)))
            .collect();
        modpack::download_all(http, jobs, task, 0.8).await?;
        task.stage("Applying modpack files");
        let bundled: HashSet<String> = chosen.iter().filter(|i| i.bundled).map(|i| i.path.clone()).collect();
        let (pack, stage_dir, configs, progress) = (req.path.clone(), staging.clone(), req.overrides, task.clone());
        blocking(move || {
            modpack::extract_overrides(&pack, &stage_dir, |key| bundled.contains(key) || (configs && !modpack::is_jar(Path::new(key))), &progress, 0.8, 0.1)
        })
        .await?;
        task.check()?;

        // 2. Swap the files in. Nothing on the server has changed until here.
        let (cfg, store_dir, staging, chosen): (ServerConfig, PathBuf, PathBuf, Vec<ApplyItem>) =
            (cfg.clone(), store.meta_dir.clone(), staging.clone(), chosen.into_iter().cloned().collect());
        let (remove_extra, extra, configs) = (req.remove_extra, preview.extra.clone(), req.overrides);
        blocking(move || {
            let store = ContentStore::new(store_dir);
            let dir = cfg.path.join(content_dir);
            let by_key: HashMap<&str, &InstalledItem> = installed.iter().map(|i| (i.key.as_str(), i)).collect();
            let mut meta = store.load_meta(&cfg);
            let mut replaced: HashSet<String> = HashSet::new();
            for item in &chosen {
                let staged = staging.join(modpack::safe_relative(&item.path)?);
                if !staged.is_file() {
                    continue;
                }
                if in_content_dir(&item.path, content_dir) {
                    let name = file_name(&item.path).to_string();
                    let mut olds: Vec<String> = item.replaces.clone();
                    // A jar with the same mod ID is the same mod, even when Modrinth did not know it.
                    if let Some(id) = jar::read(&staged).id {
                        for i in &installed {
                            if i.meta.id.as_deref() == Some(id.as_str()) && !olds.contains(&i.key) && extra.iter().any(|e| e.key == i.key) {
                                olds.push(i.key.clone());
                            }
                        }
                    }
                    // Keep a mod the user disabled disabled.
                    let enabled = olds.iter().filter_map(|k| by_key.get(k.as_str())).all(|i| i.enabled);
                    for old in &olds {
                        if let Some(i) = by_key.get(old.as_str()) {
                            discard(&cfg.path.join(&i.path))?;
                        }
                        meta.files.remove(old);
                        replaced.insert(old.clone());
                    }
                    let dest = if enabled { dir.join(&name) } else { dir.join(format!("{name}{DISABLED_SUFFIX}")) };
                    put(&staged, &dest)?;
                    match sources.get(&item.path) {
                        Some(src) => meta.files.insert(name, src.clone()),
                        None => meta.files.remove(&name),
                    };
                } else {
                    let dest = cfg.path.join(modpack::safe_relative(&item.path)?);
                    if dest.is_file() {
                        discard(&dest)?;
                    }
                    put(&staged, &dest)?;
                }
            }
            store.save_meta(&cfg, &meta)?;
            // What is left in the staging folder are the configs and other override files
            // the user asked for.
            if configs {
                for entry in walk(&staging)? {
                    let rel = entry.strip_prefix(&staging).unwrap_or(&entry).to_path_buf();
                    put(&entry, &cfg.path.join(rel))?;
                }
            }
            if remove_extra {
                for e in &extra {
                    if !replaced.contains(&e.key) {
                        store.remove(&cfg, &e.key)?;
                    }
                }
            }
            Ok(())
        })
        .await?;
        task.fraction(1.0);
        Ok(())
    }
    .await;
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Every file under `root`, after the chosen items have been moved out.
fn walk(root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)?.flatten() {
            let t = e.file_type()?;
            if t.is_dir() {
                stack.push(e.path());
            } else if t.is_file() {
                out.push(e.path());
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert!(in_content_dir("mods/a.jar", "mods"));
        assert!(in_content_dir("Mods/A.JAR", "mods"));
        assert!(!in_content_dir("mods/sub/a.jar", "mods"));
        assert!(!in_content_dir("config/a.jar", "mods"));
        assert!(!in_content_dir("mods/readme.txt", "mods"));
        assert_eq!(project_from_url("https://cdn.modrinth.com/data/AANobbMI/versions/x/sodium.jar").as_deref(), Some("AANobbMI"));
        assert_eq!(project_from_url("https://github.com/x/y.jar"), None);
        assert_eq!(file_name("mods/a.jar"), "a.jar");
    }
}
