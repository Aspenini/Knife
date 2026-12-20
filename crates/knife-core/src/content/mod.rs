//! Plugins and mods: installed content, repository search, compatible
//! installation with dependency resolution, and updates.

pub mod hangar;
pub mod jar;
pub mod modrinth;
pub mod native;
pub mod pack;

use crate::download::{sha1_file, Checksum, Http};
use crate::error::{Error, Result};
use crate::kind::{ContentKind, ServerKind};
use crate::model::ServerConfig;
use crate::store::{read_json, write_json};
use crate::tasks::TaskHandle;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Modrinth,
    Hangar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchSort {
    Relevance,
    Downloads,
    Updated,
}

/// What content a server can run.
#[derive(Debug, Clone)]
pub struct Target {
    pub content: ContentKind,
    pub loaders: Vec<&'static str>,
    pub game_version: Option<String>,
    pub hangar_platform: Option<&'static str>,
}

impl Target {
    pub fn for_server(cfg: &ServerConfig) -> Result<Self> {
        let content = cfg.kind.content().ok_or_else(|| Error::Unsupported(format!("{} servers do not support plugins or mods", cfg.kind.name())))?;
        if cfg.kind == ServerKind::Pumpkin {
            return Err(Error::Unsupported("Pumpkin plugins aren't listed on Modrinth or Hangar. Add them from a file.".into()));
        }
        Ok(Target {
            content,
            loaders: cfg.kind.modrinth_loaders().to_vec(),
            game_version: if cfg.kind.is_proxy() { None } else { Some(cfg.version.clone()) },
            hangar_platform: cfg.kind.hangar_platform(),
        })
    }

    pub fn providers(kind: ServerKind) -> Vec<Provider> {
        if kind == ServerKind::Pumpkin {
            return Vec::new();
        }
        let mut v = vec![Provider::Modrinth];
        if kind.hangar_platform().is_some() {
            v.push(Provider::Hangar);
        }
        v
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChecksumInfo {
    pub algorithm: String,
    pub value: String,
}

impl From<Checksum> for ChecksumInfo {
    fn from(c: Checksum) -> Self {
        let (algorithm, value) = match c {
            Checksum::Sha1(v) => ("sha1", v),
            Checksum::Sha256(v) => ("sha256", v),
            Checksum::Sha512(v) => ("sha512", v),
            Checksum::Md5(v) => ("md5", v),
        };
        ChecksumInfo { algorithm: algorithm.into(), value }
    }
}

impl ChecksumInfo {
    fn to_checksum(&self) -> Option<Checksum> {
        Some(match self.algorithm.as_str() {
            "sha1" => Checksum::Sha1(self.value.clone()),
            "sha256" => Checksum::Sha256(self.value.clone()),
            "sha512" => Checksum::Sha512(self.value.clone()),
            "md5" => Checksum::Md5(self.value.clone()),
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRef {
    pub url: String,
    pub filename: String,
    pub size: u64,
    pub checksum: Option<ChecksumInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyKind {
    Required,
    Optional,
    Incompatible,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub name: Option<String>,
    pub kind: DependencyKind,
    pub external_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentVersion {
    pub provider: Provider,
    pub project_id: String,
    pub id: String,
    pub name: String,
    pub version_number: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    /// release, beta or alpha.
    pub channel: String,
    pub published: String,
    pub file: FileRef,
    pub sha1: Option<String>,
    pub dependencies: Vec<Dependency>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectHit {
    pub provider: Provider,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub updated: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchPage {
    pub hits: Vec<ProjectHit>,
    pub total: u64,
}

/// Where an installed file came from, recorded by Knife.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceRef {
    pub provider: Provider,
    pub project_id: String,
    pub version_id: String,
    pub version_number: String,
    pub title: String,
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ContentMeta {
    /// Keyed by enabled file name (`Foo.jar`).
    files: HashMap<String, SourceRef>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledItem {
    /// Stable key: the enabled file name.
    pub key: String,
    /// Current path relative to the server root.
    pub path: String,
    pub enabled: bool,
    pub size: u64,
    pub meta: jar::JarMeta,
    pub source: Option<SourceRef>,
}

pub struct ContentStore {
    meta_dir: PathBuf,
}

const DISABLED_SUFFIX: &str = ".disabled";
/// Folder Fork used for disabled plugins.
const FORK_DISABLED_DIR: &str = "plugins_disabled";

impl ContentStore {
    pub fn new(meta_dir: PathBuf) -> Self {
        ContentStore { meta_dir }
    }

    fn meta_path(&self, cfg: &ServerConfig) -> PathBuf {
        self.meta_dir.join(format!("{}.json", cfg.id))
    }

    fn load_meta(&self, cfg: &ServerConfig) -> ContentMeta {
        read_json(&self.meta_path(cfg)).ok().flatten().unwrap_or_default()
    }

    fn save_meta(&self, cfg: &ServerConfig, meta: &ContentMeta) -> Result<()> {
        write_json(&self.meta_path(cfg), meta)
    }

    pub fn remove_meta(&self, cfg: &ServerConfig) {
        let _ = std::fs::remove_file(self.meta_path(cfg));
    }

    pub fn copy_meta(&self, from: &ServerConfig, to: &ServerConfig) {
        let _ = std::fs::copy(self.meta_path(from), self.meta_path(to));
    }

    fn dir(cfg: &ServerConfig) -> Result<PathBuf> {
        let rel = cfg.kind.content_dir().ok_or_else(|| Error::Unsupported("This server type has no plugins or mods".into()))?;
        Ok(cfg.path.join(rel))
    }

    /// List installed plugins or mods (blocking).
    pub fn installed(&self, cfg: &ServerConfig) -> Result<Vec<InstalledItem>> {
        let dir = Self::dir(cfg)?;
        let meta = self.load_meta(cfg);
        let off = disabled_suffix(cfg.kind);
        let mut out = Vec::new();
        let mut scan = |folder: &Path, forced_disabled: bool| -> Result<()> {
            let Ok(rd) = std::fs::read_dir(folder) else { return Ok(()) };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let lower = name.to_ascii_lowercase();
                let (key, enabled) = if is_content_file(cfg.kind, &lower) {
                    (name.clone(), !forced_disabled)
                } else if lower.strip_suffix(off).is_some_and(|base| is_content_file(cfg.kind, base)) {
                    (name[..name.len() - off.len()].to_string(), false)
                } else {
                    continue;
                };
                let path = e.path();
                if !path.is_file() {
                    continue;
                }
                out.push(InstalledItem {
                    source: meta.files.get(&key).cloned(),
                    key,
                    path: path.strip_prefix(&cfg.path).unwrap_or(&path).to_string_lossy().replace('\\', "/"),
                    enabled,
                    size: e.metadata().map(|m| m.len()).unwrap_or(0),
                    meta: if cfg.kind == ServerKind::Pumpkin { native::read(&path) } else { jar::read(&path) },
                });
            }
            Ok(())
        };
        scan(&dir, false)?;
        if cfg.kind.content() == Some(ContentKind::Plugins) && cfg.kind != ServerKind::Pumpkin {
            scan(&cfg.path.join(FORK_DISABLED_DIR), true)?;
        }
        out.sort_by(|a, b| {
            let an = a.source.as_ref().map(|s| s.title.clone()).or(a.meta.name.clone()).unwrap_or(a.key.clone());
            let bn = b.source.as_ref().map(|s| s.title.clone()).or(b.meta.name.clone()).unwrap_or(b.key.clone());
            an.to_lowercase().cmp(&bn.to_lowercase())
        });
        Ok(out)
    }

    fn find(&self, cfg: &ServerConfig, key: &str) -> Result<InstalledItem> {
        self.installed(cfg)?.into_iter().find(|i| i.key == key).ok_or_else(|| Error::other(format!("{key} is not installed")))
    }

    pub fn set_enabled(&self, cfg: &ServerConfig, key: &str, enabled: bool) -> Result<()> {
        let item = self.find(cfg, key)?;
        if item.enabled == enabled {
            return Ok(());
        }
        let dir = Self::dir(cfg)?;
        let current = cfg.path.join(&item.path);
        let target = if enabled { dir.join(&item.key) } else { dir.join(format!("{}{}", item.key, disabled_suffix(cfg.kind))) };
        if target.exists() {
            return Err(Error::AlreadyExists { path: target.file_name().unwrap().into() });
        }
        std::fs::create_dir_all(&dir)?;
        std::fs::rename(current, target)?;
        Ok(())
    }

    /// Remove an installed file (moved to the system trash).
    pub fn remove(&self, cfg: &ServerConfig, key: &str) -> Result<()> {
        let item = self.find(cfg, key)?;
        let path = cfg.path.join(&item.path);
        trash::delete(&path).or_else(|_| std::fs::remove_file(&path).map_err(|e| trash::Error::Unknown { description: e.to_string() }))
            .map_err(|e| Error::other(format!("Could not remove {key}: {e}")))?;
        let mut meta = self.load_meta(cfg);
        if meta.files.remove(key).is_some() {
            self.save_meta(cfg, &meta)?;
        }
        Ok(())
    }

    fn record(&self, cfg: &ServerConfig, key: &str, source: SourceRef) -> Result<()> {
        let mut meta = self.load_meta(cfg);
        meta.files.insert(key.to_string(), source);
        self.save_meta(cfg, &meta)
    }

    /// Copy a local jar into the content folder (e.g. dragged in by the user).
    pub fn add_local(&self, cfg: &ServerConfig, src: &Path) -> Result<String> {
        let name = src.file_name().map(|n| n.to_string_lossy().to_string()).ok_or_else(|| Error::validation("file", "has no name"))?;
        if cfg.kind == ServerKind::Pumpkin {
            native::check(src, &name).map_err(Error::Incompatible)?;
        } else if !name.to_ascii_lowercase().ends_with(".jar") {
            return Err(Error::validation("file", "must be a .jar file"));
        }
        let meta = if cfg.kind == ServerKind::Pumpkin { jar::JarMeta::default() } else { jar::read(src) };
        if let Some(p) = meta.platform.as_deref() {
            if !platform_compatible(cfg.kind, p) {
                return Err(Error::Incompatible(format!(
                    "{name} is made for {p} and will not work on a {} server",
                    cfg.kind.name()
                )));
            }
        }
        let dir = Self::dir(cfg)?;
        std::fs::create_dir_all(&dir)?;
        let dest = dir.join(&name);
        if dest.exists() || dir.join(format!("{name}{}", disabled_suffix(cfg.kind))).exists() {
            return Err(Error::AlreadyExists { path: name.into() });
        }
        std::fs::copy(src, dest)?;
        Ok(name)
    }
}

/// Whether a file in the content folder is a plugin or mod (lowercase name).
fn is_content_file(kind: ServerKind, lower: &str) -> bool {
    if kind == ServerKind::Pumpkin {
        native::by_name(lower).is_some()
    } else {
        lower.ends_with(".jar")
    }
}

/// What Knife appends to switch a plugin or mod off: Pumpkin skips `.deactivated`.
fn disabled_suffix(kind: ServerKind) -> &'static str {
    if kind == ServerKind::Pumpkin {
        native::DEACTIVATED_SUFFIX
    } else {
        DISABLED_SUFFIX
    }
}

/// Whether a jar declaring `platform` can run on a server type.
pub fn platform_compatible(kind: ServerKind, platform: &str) -> bool {
    match platform {
        "bukkit" => kind.is_bukkit(),
        "paper" => kind.is_paper_family(),
        "velocity" => kind == ServerKind::Velocity,
        "bungee" => kind.is_bungee_family(),
        "fabric" => kind == ServerKind::Fabric,
        "quilt" => false,
        "forge" => kind == ServerKind::Forge,
        "neoforge" => kind == ServerKind::NeoForge,
        _ => true,
    }
}

pub async fn search(http: &Http, cfg: &ServerConfig, provider: Provider, query: &str, sort: SearchSort, offset: u32) -> Result<SearchPage> {
    let target = Target::for_server(cfg)?;
    match provider {
        Provider::Modrinth => modrinth::search(http, &target, query, sort, offset, 30).await,
        Provider::Hangar => hangar::search(http, &target, query, sort, offset, 30).await,
    }
}

/// Versions of a project that are compatible with the server, newest first.
pub async fn compatible_versions(http: &Http, cfg: &ServerConfig, provider: Provider, project: &str) -> Result<Vec<ContentVersion>> {
    let target = Target::for_server(cfg)?;
    let mut list = match provider {
        Provider::Modrinth => modrinth::versions(http, &target, project).await?,
        Provider::Hangar => hangar::versions(http, &target, project).await?,
    };
    // Defensive re-check: never offer content the repository marks for another loader or version.
    list.retain(|v| {
        let loader_ok = provider == Provider::Hangar || v.loaders.iter().any(|l| target.loaders.contains(&l.as_str()));
        let version_ok = match (&target.game_version, provider) {
            (Some(gv), Provider::Modrinth) => v.game_versions.iter().any(|g| g == gv),
            _ => true,
        };
        loader_ok && version_ok
    });
    Ok(list)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub title: String,
    pub icon_url: Option<String>,
    pub version: ContentVersion,
    /// `true` for the item the user picked, `false` for dependencies.
    pub requested: bool,
    /// Installed file this replaces (for updates).
    pub replaces: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
    pub id: uuid::Uuid,
    pub server_id: uuid::Uuid,
    pub items: Vec<PlanItem>,
    /// Problems that block installation.
    pub problems: Vec<String>,
    /// Informational notes (optional dependencies, external downloads).
    pub notes: Vec<String>,
}

async fn project_title(http: &Http, provider: Provider, project: &str) -> (String, Option<String>) {
    match provider {
        Provider::Modrinth => match modrinth::project(http, project).await {
            Ok(p) => (p.title, p.icon_url),
            Err(_) => (project.to_string(), None),
        },
        Provider::Hangar => (project.to_string(), None),
    }
}

/// Build an install plan: the chosen version plus every required dependency that
/// is not already installed. Problems are reported rather than silently skipped.
pub async fn plan_install(
    http: &Http,
    store: &ContentStore,
    cfg: &ServerConfig,
    version: ContentVersion,
    title: String,
    icon_url: Option<String>,
) -> Result<InstallPlan> {
    let installed = store.installed(cfg)?;
    let installed_projects: HashSet<String> = installed.iter().filter_map(|i| i.source.as_ref().map(|s| s.project_id.clone())).collect();
    let installed_ids: HashSet<String> = installed
        .iter()
        .filter_map(|i| i.meta.id.as_ref().map(|s| s.to_ascii_lowercase()))
        .chain(installed.iter().filter_map(|i| i.meta.name.as_ref().map(|s| s.to_ascii_lowercase())))
        .collect();
    let mut plan = InstallPlan { id: uuid::Uuid::new_v4(), server_id: cfg.id, items: Vec::new(), problems: Vec::new(), notes: Vec::new() };
    let replaces = installed
        .iter()
        .find(|i| i.source.as_ref().map(|s| s.project_id == version.project_id).unwrap_or(false))
        .map(|i| i.key.clone());
    // (version, title, icon, requested by the user, file it replaces)
    type Pending = (ContentVersion, String, Option<String>, bool, Option<String>);
    let mut queue: VecDeque<Pending> = VecDeque::new();
    queue.push_back((version, title, icon_url, true, replaces));
    let mut seen: HashSet<String> = HashSet::new();
    while let Some((v, title, icon, requested, replaces)) = queue.pop_front() {
        if !seen.insert(v.project_id.clone()) {
            continue;
        }
        if v.file.filename.is_empty() {
            plan.problems.push(format!("{title} is only available from an external website and must be installed manually."));
            continue;
        }
        for dep in &v.dependencies {
            let label = dep.name.clone().or(dep.project_id.clone()).unwrap_or_else(|| "a dependency".into());
            match dep.kind {
                DependencyKind::Incompatible => {
                    if dep.project_id.as_ref().map(|p| installed_projects.contains(p)).unwrap_or(false) {
                        let (t, _) = project_title(http, v.provider, dep.project_id.as_deref().unwrap()).await;
                        plan.problems.push(format!("{title} is incompatible with {t}, which is installed."));
                    }
                }
                DependencyKind::Optional => {
                    if v.provider == Provider::Hangar {
                        plan.notes.push(format!("{title} can optionally use {label}."));
                    }
                }
                DependencyKind::Required => {
                    let already = dep.project_id.as_ref().map(|p| installed_projects.contains(p) || seen.contains(p)).unwrap_or(false)
                        || dep.name.as_ref().map(|n| installed_ids.contains(&n.to_ascii_lowercase())).unwrap_or(false);
                    if already {
                        continue;
                    }
                    if let Some(url) = &dep.external_url {
                        plan.problems.push(format!("{title} requires {label}, which must be downloaded manually from {url}."));
                        continue;
                    }
                    match resolve_dependency(http, cfg, v.provider, dep).await? {
                        Some((dv, dtitle, dicon)) => queue.push_back((dv, dtitle, dicon, false, None)),
                        None => plan.problems.push(format!(
                            "{title} requires {label}, but no version compatible with {} {} is available.",
                            cfg.kind.name(),
                            cfg.version
                        )),
                    }
                }
            }
        }
        plan.items.push(PlanItem { title, icon_url: icon, version: v, requested, replaces });
    }
    Ok(plan)
}

async fn resolve_dependency(
    http: &Http,
    cfg: &ServerConfig,
    provider: Provider,
    dep: &Dependency,
) -> Result<Option<(ContentVersion, String, Option<String>)>> {
    match provider {
        Provider::Modrinth => {
            let target = Target::for_server(cfg)?;
            if let Some(vid) = &dep.version_id {
                if let Some(v) = modrinth::version(http, vid).await? {
                    let compatible = v.loaders.iter().any(|l| target.loaders.contains(&l.as_str()))
                        && target.game_version.as_ref().map(|g| v.game_versions.contains(g)).unwrap_or(true);
                    if compatible {
                        let (t, i) = project_title(http, provider, &v.project_id).await;
                        return Ok(Some((v, t, i)));
                    }
                }
            }
            let Some(pid) = &dep.project_id else { return Ok(None) };
            let list = compatible_versions(http, cfg, provider, pid).await?;
            let best = list.iter().find(|v| v.channel == "release").or(list.first()).cloned();
            match best {
                Some(v) => {
                    let (t, i) = project_title(http, provider, pid).await;
                    Ok(Some((v, t, i)))
                }
                None => Ok(None),
            }
        }
        Provider::Hangar => {
            let Some(pid) = &dep.project_id else { return Ok(None) };
            let Some((slug, title)) = hangar::slug_for(http, pid).await? else { return Ok(None) };
            let list = compatible_versions(http, cfg, provider, &slug).await?;
            Ok(list.into_iter().next().map(|v| (v, title, None)))
        }
    }
}

/// Download every item of a plan. Each file is verified before it is moved into
/// place; replaced files are removed only after their replacement succeeded.
pub async fn execute_plan(http: &Http, store: &ContentStore, cfg: &ServerConfig, plan: &InstallPlan, tmp: &Path, task: &TaskHandle) -> Result<()> {
    if !plan.problems.is_empty() {
        return Err(Error::Incompatible(plan.problems.join("\n")));
    }
    let dir = ContentStore::dir(cfg)?;
    tokio::fs::create_dir_all(&dir).await?;
    let total = plan.items.len();
    for (i, item) in plan.items.iter().enumerate() {
        task.check()?;
        let v = &item.version;
        let name = sanitize_file_name(&v.file.filename)?;
        task.stage(format!("Downloading {} {} ({}/{total})", item.title, v.version_number, i + 1));
        let staged = tmp.join(format!("{}-{name}", uuid::Uuid::new_v4()));
        let checksum = v.file.checksum.as_ref().and_then(|c| c.to_checksum());
        http.download(&v.file.url, &staged, checksum.as_ref(), task).await?;
        let dest = dir.join(&name);
        if let Some(old) = &item.replaces {
            if old != &name {
                // Remove the old file (enabled or disabled variant).
                for p in [dir.join(old), dir.join(format!("{old}{DISABLED_SUFFIX}"))] {
                    if p.exists() {
                        tokio::fs::remove_file(p).await?;
                    }
                }
            }
        }
        if dest.exists() {
            tokio::fs::remove_file(&dest).await?;
        }
        tokio::fs::rename(&staged, &dest).await.or_else(|_| std::fs::copy(&staged, &dest).map(|_| ()))?;
        let _ = tokio::fs::remove_file(&staged).await;
        if let Some(old) = &item.replaces {
            let mut meta = store.load_meta(cfg);
            meta.files.remove(old);
            store.save_meta(cfg, &meta)?;
        }
        store.record(
            cfg,
            &name,
            SourceRef {
                provider: v.provider,
                project_id: v.project_id.clone(),
                version_id: v.id.clone(),
                version_number: v.version_number.clone(),
                title: item.title.clone(),
                icon_url: item.icon_url.clone(),
            },
        )?;
    }
    Ok(())
}

fn sanitize_file_name(name: &str) -> Result<String> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if name.is_empty() || name == "." || name == ".." || !name.to_ascii_lowercase().ends_with(".jar") {
        return Err(Error::Install(format!("Refusing to install unexpected file {name:?}")));
    }
    Ok(name.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub key: String,
    pub title: String,
    pub current: Option<String>,
    pub latest: ContentVersion,
    pub icon_url: Option<String>,
}

/// Identify untracked files via Modrinth and find newer compatible versions.
pub async fn check_updates(http: &Http, store: &ContentStore, cfg: &ServerConfig) -> Result<Vec<UpdateInfo>> {
    // Nothing to check against when no repository lists this server's plugins.
    if Target::providers(cfg.kind).is_empty() {
        return Ok(Vec::new());
    }
    let target = Target::for_server(cfg)?;
    let installed = {
        let (store_dir, cfg2) = (store.meta_dir.clone(), cfg.clone());
        tokio::task::spawn_blocking(move || -> Result<Vec<(InstalledItem, String)>> {
            let s = ContentStore::new(store_dir);
            let items = s.installed(&cfg2)?;
            Ok(items.into_iter().filter_map(|i| sha1_file(&cfg2.path.join(&i.path)).ok().map(|h| (i, h))).collect())
        })
        .await
        .map_err(|e| Error::other(e.to_string()))??
    };
    // Learn the source of files Knife did not install itself.
    let untracked: Vec<String> = installed.iter().filter(|(i, _)| i.source.is_none()).map(|(_, h)| h.clone()).collect();
    let identified = modrinth::identify(http, &untracked).await.unwrap_or_default();
    if !identified.is_empty() {
        let ids: Vec<String> = identified.values().map(|v| v.project_id.clone()).collect::<HashSet<_>>().into_iter().collect();
        let projects = modrinth::projects(http, &ids).await.unwrap_or_default();
        for (item, hash) in &installed {
            if let Some(v) = identified.get(hash) {
                let p = projects.iter().find(|p| p.id == v.project_id);
                store.record(
                    cfg,
                    &item.key,
                    SourceRef {
                        provider: Provider::Modrinth,
                        project_id: v.project_id.clone(),
                        version_id: v.id.clone(),
                        version_number: v.version_number.clone(),
                        title: p.map(|p| p.title.clone()).or(item.meta.name.clone()).unwrap_or(item.key.clone()),
                        icon_url: p.and_then(|p| p.icon_url.clone()),
                    },
                )?;
            }
        }
    }
    let meta = store.load_meta(cfg);
    let mut updates = Vec::new();
    // Modrinth: batch lookup by hash.
    let mr_hashes: Vec<String> = installed
        .iter()
        .filter(|(i, _)| meta.files.get(&i.key).map(|s| s.provider == Provider::Modrinth).unwrap_or(false))
        .map(|(_, h)| h.clone())
        .collect();
    let latest = modrinth::latest_for(http, &target, &mr_hashes).await?;
    for (item, hash) in &installed {
        let Some(src) = meta.files.get(&item.key) else { continue };
        match src.provider {
            Provider::Modrinth => {
                if let Some(v) = latest.get(hash) {
                    if v.id != src.version_id && v.sha1.as_deref() != Some(hash.as_str()) {
                        updates.push(UpdateInfo { key: item.key.clone(), title: src.title.clone(), current: Some(src.version_number.clone()), latest: v.clone(), icon_url: src.icon_url.clone() });
                    }
                }
            }
            Provider::Hangar => {
                if let Ok(list) = hangar::versions(http, &target, &src.project_id).await {
                    if let Some(v) = list.into_iter().find(|v| v.channel == "release").filter(|v| v.version_number != src.version_number && !v.file.filename.is_empty()) {
                        updates.push(UpdateInfo { key: item.key.clone(), title: src.title.clone(), current: Some(src.version_number.clone()), latest: v, icon_url: src.icon_url.clone() });
                    }
                }
            }
        }
    }
    Ok(updates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn cfg(dir: &Path, kind: ServerKind) -> ServerConfig {
        ServerConfig {
            id: uuid::Uuid::new_v4(),
            name: "t".into(),
            path: dir.to_path_buf(),
            kind,
            version: "1.21.4".into(),
            build: None,
            launch: LaunchTarget::default(),
            jvm: JvmSettings::default(),
            server_args: vec![],
            auto_start: false,
            restart_on_crash: false,
            schedule: vec![],
            network: None,
            java_major: None,
            created_at: chrono::Utc::now(),
            imported: false,
            order: 0,
            pending_worlds: Vec::new(),
            backup: Default::default(),
        }
    }

    #[test]
    fn enable_disable_remove_and_fork_folder() {
        let dir = tempfile::tempdir().unwrap();
        let meta = tempfile::tempdir().unwrap();
        let store = ContentStore::new(meta.path().to_path_buf());
        let c = cfg(dir.path(), ServerKind::Paper);
        std::fs::create_dir_all(dir.path().join("plugins")).unwrap();
        std::fs::create_dir_all(dir.path().join(FORK_DISABLED_DIR)).unwrap();
        std::fs::write(dir.path().join("plugins/A.jar"), b"x").unwrap();
        std::fs::write(dir.path().join("plugins/B.jar.disabled"), b"x").unwrap();
        std::fs::write(dir.path().join("plugins_disabled/C.jar"), b"x").unwrap();
        std::fs::write(dir.path().join("plugins/readme.txt"), b"x").unwrap();
        let items = store.installed(&c).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items.iter().filter(|i| i.enabled).count(), 1);
        store.set_enabled(&c, "A.jar", false).unwrap();
        assert!(dir.path().join("plugins/A.jar.disabled").exists());
        store.set_enabled(&c, "C.jar", true).unwrap();
        assert!(dir.path().join("plugins/C.jar").exists());
        store.set_enabled(&c, "B.jar", true).unwrap();
        store.set_enabled(&c, "A.jar", true).unwrap();
        assert!(store.installed(&c).unwrap().iter().all(|i| i.enabled));
        assert!(sanitize_file_name("../../evil.jar").unwrap() == "evil.jar");
        assert!(sanitize_file_name("x.exe").is_err());
    }

    #[test]
    fn pumpkin_plugin_files() {
        let dir = tempfile::tempdir().unwrap();
        let meta = tempfile::tempdir().unwrap();
        let store = ContentStore::new(meta.path().to_path_buf());
        let c = cfg(dir.path(), ServerKind::Pumpkin);
        assert!(Target::providers(ServerKind::Pumpkin).is_empty());
        assert!(Target::for_server(&c).is_err(), "no repository search for Pumpkin");
        let plugins = dir.path().join("plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        std::fs::write(plugins.join("hello.wasm"), b"\0asm\x01\0\0\0").unwrap();
        std::fs::write(plugins.join("old.wasm.deactivated"), b"\0asm\x01\0\0\0").unwrap();
        std::fs::write(plugins.join("permission_cache.json"), b"{}").unwrap();
        std::fs::write(plugins.join("paper.jar"), b"PK").unwrap();
        let items = store.installed(&c).unwrap();
        let keys: Vec<(&str, bool)> = items.iter().map(|i| (i.key.as_str(), i.enabled)).collect();
        assert_eq!(keys, vec![("hello.wasm", true), ("old.wasm", false)]);
        assert_eq!(items[0].meta.platform.as_deref(), Some("wasm"));

        store.set_enabled(&c, "hello.wasm", false).unwrap();
        assert!(plugins.join("hello.wasm.deactivated").is_file(), "switched off the way Pumpkin skips");
        store.set_enabled(&c, "old.wasm", true).unwrap();
        assert!(plugins.join("old.wasm").is_file());

        // Adding: a real .wasm is copied; a jar and a fake are refused.
        let src = dir.path().join("new.wasm");
        std::fs::write(&src, b"\0asm\x01\0\0\0").unwrap();
        assert_eq!(store.add_local(&c, &src).unwrap(), "new.wasm");
        assert!(plugins.join("new.wasm").is_file());
        let jar = dir.path().join("x.jar");
        std::fs::write(&jar, b"PK\x03\x04").unwrap();
        assert!(matches!(store.add_local(&c, &jar), Err(Error::Incompatible(_))));
        let fake = dir.path().join("fake.dll");
        std::fs::write(&fake, b"not a library").unwrap();
        assert!(store.add_local(&c, &fake).is_err());
        // Paper servers still take jars only.
        let paper = cfg(dir.path(), ServerKind::Paper);
        assert!(store.add_local(&paper, &src).is_err());
    }

    #[test]
    fn rejects_wrong_platform_jar() {
        let dir = tempfile::tempdir().unwrap();
        let meta = tempfile::tempdir().unwrap();
        let store = ContentStore::new(meta.path().to_path_buf());
        let c = cfg(dir.path(), ServerKind::Paper);
        let src = dir.path().join("mod.jar");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&src).unwrap());
            w.start_file::<_, ()>("fabric.mod.json", Default::default()).unwrap();
            std::io::Write::write_all(&mut w, br#"{"id":"x","version":"1"}"#).unwrap();
            w.finish().unwrap();
        }
        assert!(matches!(store.add_local(&c, &src), Err(Error::Incompatible(_))));
        assert!(platform_compatible(ServerKind::Purpur, "paper"));
        assert!(!platform_compatible(ServerKind::Spigot, "paper"));
    }
}
