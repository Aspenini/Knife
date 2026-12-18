//! Modrinth modpacks (`.mrpack`), following the Modrinth modpack format
//! (<https://support.modrinth.com/en/articles/8802351-modrinth-modpack-format-mrpack>).
//!
//! A pack is a zip archive with a `modrinth.index.json` manifest listing files to
//! download (with hashes and client/server support), plus `overrides/`,
//! `server-overrides/` and `client-overrides/` folders copied over the instance.
//! A dedicated server gets the downloads that do not declare the server
//! unsupported, then `overrides/`, then `server-overrides/` (which wins).

use crate::download::{Checksum, Http};
use crate::error::{Error, Result};
use crate::kind::ServerKind;
use crate::tasks::TaskHandle;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub const INDEX_FILE: &str = "modrinth.index.json";
/// Hosts the format allows for downloads. Others are flagged to the user.
pub const TRUSTED_HOSTS: &[&str] = &["cdn.modrinth.com", "github.com", "raw.githubusercontent.com", "gitlab.com"];
/// Parallel downloads while installing a pack.
const CONCURRENCY: usize = 6;
/// Upper bound on extracted override data, to stop decompression bombs.
const MAX_EXTRACT_BYTES: u64 = 16 * 1024 * 1024 * 1024;

// -- manifest -----------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    pub format_version: u32,
    pub game: String,
    pub version_id: String,
    pub name: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub files: Vec<IndexFile>,
    #[serde(default)]
    pub dependencies: HashMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexFile {
    pub path: String,
    #[serde(default)]
    pub hashes: HashMap<String, String>,
    #[serde(default)]
    pub env: Option<Env>,
    #[serde(default)]
    pub downloads: Vec<String>,
    #[serde(default)]
    pub file_size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Env {
    #[serde(default)]
    pub client: Option<EnvSupport>,
    #[serde(default)]
    pub server: Option<EnvSupport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnvSupport {
    Required,
    Optional,
    Unsupported,
    #[serde(other)]
    Unknown,
}

/// How a file relates to a dedicated server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ServerSupport {
    Required,
    Optional,
    /// Client-only: never installed on a server.
    Unsupported,
    /// The pack does not say; installed by default, with a warning.
    Unknown,
}

impl IndexFile {
    pub fn server_support(&self) -> ServerSupport {
        match self.env.as_ref().and_then(|e| e.server) {
            Some(EnvSupport::Required) => ServerSupport::Required,
            Some(EnvSupport::Optional) => ServerSupport::Optional,
            Some(EnvSupport::Unsupported) => ServerSupport::Unsupported,
            Some(EnvSupport::Unknown) | None => ServerSupport::Unknown,
        }
    }

    /// The strongest checksum the pack provides.
    fn checksum(&self) -> Option<Checksum> {
        if let Some(h) = self.hashes.get("sha512") {
            return Some(Checksum::Sha512(h.to_ascii_lowercase()));
        }
        self.hashes.get("sha1").map(|h| Checksum::Sha1(h.to_ascii_lowercase()))
    }
}

// -- safety -------------------------------------------------------------------

/// Validate a path from the pack (manifest or archive entry) and return it as a
/// relative path. Rejects absolute paths, `..`, drive letters,
/// alternate data streams and Windows device names.
pub fn safe_relative(raw: &str) -> Result<PathBuf> {
    let bad = |why: &str| Error::Incompatible(format!("The modpack contains an unsafe path {raw:?} ({why})"));
    if raw.is_empty() {
        return Err(bad("empty"));
    }
    // Some packers on Windows write backslashes; treat them as separators and
    // validate the result like any other path.
    let normalized = raw.replace('\\', "/");
    let raw = normalized.as_str();
    if raw.contains(':') {
        return Err(bad("drive or stream separator"));
    }
    if raw.contains('\0') {
        return Err(bad("null byte"));
    }
    if raw.starts_with('/') {
        return Err(bad("absolute"));
    }
    let mut out = PathBuf::new();
    for part in raw.split('/') {
        match part {
            "" => continue, // tolerate "a//b" and a trailing slash
            "." | ".." => return Err(bad("parent reference")),
            _ => {}
        }
        let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
        if reserved || part.ends_with('.') || part.ends_with(' ') {
            return Err(bad("name not allowed on Windows"));
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        return Err(bad("empty"));
    }
    // Belt and braces: the result must only contain normal components.
    if !out.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(bad("not relative"));
    }
    Ok(out)
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase))
}

// -- inspection ---------------------------------------------------------------

/// One downloadable file, as shown before installing.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackFile {
    pub path: String,
    pub size: u64,
    pub server: ServerSupport,
    /// Installed unless the user excludes it.
    pub included: bool,
    /// Cannot be installed at all (reason shown to the user).
    pub problem: Option<String>,
    /// Download hosts outside the format's trusted list.
    pub untrusted_hosts: Vec<String>,
    /// SHA-1 from the manifest, used to look the file up on Modrinth.
    pub sha1: Option<String>,
    /// Project name on Modrinth, when known.
    pub title: Option<String>,
    /// Modrinth lists the project as client-only although the pack does not.
    pub client_only_on_modrinth: bool,
    /// Shipped inside the pack (in `overrides/` or `server-overrides/`) rather than downloaded.
    pub bundled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverrideSummary {
    pub files: usize,
    pub bytes: u64,
    /// Jars bundled directly in the pack (mods or plugins).
    pub jars: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackInfo {
    pub path: PathBuf,
    pub name: String,
    pub version_id: String,
    pub summary: Option<String>,
    pub minecraft: String,
    pub kind: ServerKind,
    /// Loader version as written in the pack (e.g. Forge `47.2.0`).
    pub loader: Option<String>,
    pub files: Vec<PackFile>,
    pub overrides: OverrideSummary,
    pub server_overrides: OverrideSummary,
    /// Files in `client-overrides/`, which are never installed.
    pub client_override_files: usize,
    pub warnings: Vec<String>,
}

/// Map the pack's dependencies to a server type and loader version.
pub fn server_kind(deps: &HashMap<String, String>) -> Result<(String, ServerKind, Option<String>)> {
    let minecraft = deps
        .get("minecraft")
        .cloned()
        .ok_or_else(|| Error::Incompatible("The modpack does not say which Minecraft version it needs".into()))?;
    let mut loaders = Vec::new();
    for (key, value) in deps {
        match key.as_str() {
            "minecraft" => {}
            "forge" => loaders.push((ServerKind::Forge, value.clone())),
            "neoforge" => loaders.push((ServerKind::NeoForge, value.clone())),
            "fabric-loader" => loaders.push((ServerKind::Fabric, value.clone())),
            "quilt-loader" => {
                return Err(Error::Unsupported(
                    "This modpack uses the Quilt loader. Knife can run Fabric, Forge and NeoForge modpacks.".into(),
                ))
            }
            other => return Err(Error::Unsupported(format!("This modpack needs {other:?}, which Knife does not support"))),
        }
    }
    match loaders.len() {
        0 => Ok((minecraft, ServerKind::Vanilla, None)),
        1 => {
            let (kind, v) = loaders.pop().unwrap();
            Ok((minecraft, kind, Some(v)))
        }
        _ => Err(Error::Incompatible("The modpack lists more than one mod loader".into())),
    }
}

fn read_index(archive: &mut zip::ZipArchive<std::fs::File>) -> Result<Index> {
    let mut entry = archive
        .by_name(INDEX_FILE)
        .map_err(|_| Error::Incompatible(format!("This is not a Modrinth modpack: {INDEX_FILE} is missing")))?;
    if entry.size() > 64 * 1024 * 1024 {
        return Err(Error::Incompatible("The modpack manifest is unreasonably large".into()));
    }
    let mut text = String::new();
    entry.read_to_string(&mut text)?;
    let index: Index = serde_json::from_str(&text).map_err(|e| Error::Incompatible(format!("The modpack manifest is invalid: {e}")))?;
    if index.game != "minecraft" {
        return Err(Error::Incompatible(format!("This modpack is for {:?}, not Minecraft", index.game)));
    }
    if index.format_version != 1 {
        return Err(Error::Unsupported(format!("Modpack format version {} is not supported", index.format_version)));
    }
    Ok(index)
}

fn open(path: &Path) -> Result<zip::ZipArchive<std::fs::File>> {
    let file = std::fs::File::open(path)?;
    zip::ZipArchive::new(file).map_err(|e| Error::Incompatible(format!("The file is not a valid .mrpack archive: {e}")))
}

/// Archive entries under `prefix`, as (index, relative path). Directories are
/// skipped; unsafe names and links are errors.
fn entries_under(archive: &mut zip::ZipArchive<std::fs::File>, prefix: &str) -> Result<Vec<(usize, PathBuf, u64)>> {
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).map_err(|e| Error::Incompatible(format!("The modpack archive is damaged: {e}")))?;
        let name = entry.name().to_string();
        let Some(rest) = name.strip_prefix(prefix) else { continue };
        if entry.is_dir() || rest.is_empty() || rest.ends_with('/') {
            continue;
        }
        if entry.unix_mode().map(|m| m & 0o170000 == 0o120000).unwrap_or(false) {
            return Err(Error::Incompatible(format!("The modpack contains a symbolic link ({name}), which Knife will not extract")));
        }
        out.push((i, safe_relative(rest)?, entry.size()));
    }
    Ok(out)
}

pub(crate) fn is_jar(p: &Path) -> bool {
    p.extension().map(|x| x.eq_ignore_ascii_case("jar")).unwrap_or(false)
}

/// A relative path as a `/`-separated key, matching manifest paths.
pub(crate) fn rel_key(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

fn entry_sha1(archive: &mut zip::ZipArchive<std::fs::File>, index: usize) -> Result<String> {
    use sha1::{Digest, Sha1};
    let mut entry = archive.by_index(index).map_err(|e| Error::Incompatible(format!("The modpack archive is damaged: {e}")))?;
    if entry.size() > 512 * 1024 * 1024 {
        return Err(Error::Incompatible("Bundled file is too large".into()));
    }
    let mut hasher = Sha1::new();
    std::io::copy(&mut entry, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

fn summarize(entries: &[(usize, PathBuf, u64)]) -> OverrideSummary {
    OverrideSummary {
        files: entries.len(),
        bytes: entries.iter().map(|e| e.2).sum(),
        jars: entries.iter().filter(|e| is_jar(&e.1)).count(),
    }
}

/// Read a pack and describe what installing it would do. Nothing is written.
pub fn inspect(path: &Path) -> Result<ModpackInfo> {
    let mut archive = open(path)?;
    let index = read_index(&mut archive)?;
    let (minecraft, kind, loader) = server_kind(&index.dependencies)?;
    let overrides = entries_under(&mut archive, "overrides/")?;
    let server_overrides = entries_under(&mut archive, "server-overrides/")?;
    let client_override_files = entries_under(&mut archive, "client-overrides/").map(|e| e.len()).unwrap_or(0);

    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for f in &index.files {
        let server = f.server_support();
        let mut problem = None;
        if let Err(e) = safe_relative(&f.path) {
            problem = Some(e.to_string());
        } else if !seen.insert(f.path.to_ascii_lowercase()) {
            problem = Some("Listed twice in the modpack".into());
        } else if f.checksum().is_none() {
            problem = Some("The modpack gives no checksum for this file".into());
        } else if f.downloads.is_empty() {
            problem = Some("The modpack gives no download for this file".into());
        } else if f.downloads.iter().any(|u| !u.starts_with("https://")) {
            problem = Some("Download is not over HTTPS".into());
        }
        let untrusted_hosts: Vec<String> = {
            let mut hosts: Vec<String> = f.downloads.iter().filter_map(|u| host_of(u)).filter(|h| !TRUSTED_HOSTS.contains(&h.as_str())).collect();
            hosts.sort();
            hosts.dedup();
            hosts
        };
        let included = problem.is_none() && server != ServerSupport::Unsupported;
        files.push(PackFile {
            path: f.path.clone(),
            size: f.file_size,
            server,
            included,
            problem,
            untrusted_hosts,
            sha1: f.hashes.get("sha1").map(|h| h.to_ascii_lowercase()),
            title: None,
            client_only_on_modrinth: false,
            bundled: false,
        });
    }
    // Jars shipped in the pack itself can be reviewed and excluded too.
    for (i, rel, size) in overrides.iter().chain(server_overrides.iter()) {
        if !is_jar(rel) {
            continue;
        }
        let key = rel_key(rel);
        if !seen.insert(key.to_ascii_lowercase()) {
            continue;
        }
        files.push(PackFile {
            path: key,
            size: *size,
            server: ServerSupport::Required,
            included: true,
            problem: None,
            untrusted_hosts: Vec::new(),
            sha1: entry_sha1(&mut archive, *i).ok(),
            title: None,
            client_only_on_modrinth: false,
            bundled: true,
        });
    }
    files.sort_by(|a, b| a.path.to_ascii_lowercase().cmp(&b.path.to_ascii_lowercase()));
    let warnings = file_warnings(&files);

    Ok(ModpackInfo {
        path: path.to_path_buf(),
        name: index.name.clone(),
        version_id: index.version_id.clone(),
        summary: index.summary.clone().filter(|s| !s.trim().is_empty()),
        minecraft,
        kind,
        loader,
        files,
        overrides: summarize(&overrides),
        server_overrides: summarize(&server_overrides),
        client_override_files,
        warnings,
    })
}

fn file_warnings(files: &[PackFile]) -> Vec<String> {
    let mut warnings = Vec::new();
    let client_only: Vec<&str> =
        files.iter().filter(|f| f.client_only_on_modrinth).map(|f| f.title.as_deref().unwrap_or(&f.path)).collect();
    if !client_only.is_empty() {
        warnings.push(format!(
            "Modrinth lists {} as client-only, so {} unticked even though the pack includes {} for servers: {}.",
            if client_only.len() == 1 { "1 mod" } else { "some mods" },
            if client_only.len() == 1 { "it was" } else { "they were" },
            if client_only.len() == 1 { "it" } else { "them" },
            client_only.join(", ")
        ));
    }
    let unknown = files.iter().filter(|f| f.server == ServerSupport::Unknown && f.problem.is_none()).count();
    if unknown > 0 {
        warnings.push(format!(
            "{unknown} file{} do{} not say whether they work on a server. They are installed; exclude any that are client-only.",
            if unknown == 1 { "" } else { "s" },
            if unknown == 1 { "es" } else { "" }
        ));
    }
    let broken = files.iter().filter(|f| f.problem.is_some()).count();
    if broken > 0 {
        warnings.push(format!("{broken} file{} cannot be installed safely and will be skipped.", if broken == 1 { "" } else { "s" }));
    }
    let mut untrusted: Vec<&str> = files.iter().filter(|f| f.included).flat_map(|f| f.untrusted_hosts.iter().map(String::as_str)).collect();
    untrusted.sort();
    untrusted.dedup();
    if !untrusted.is_empty() {
        warnings.push(format!("Some files download from hosts Modrinth does not vouch for: {}.", untrusted.join(", ")));
    }
    warnings
}

/// Packs often mark every file as required on servers. Cross-check the files
/// against Modrinth's own project data: client-only projects are unticked (the
/// user can still include them), and files whose support the pack leaves open
/// take Modrinth's answer. Network failures leave the manifest's view as is.
pub async fn check_with_modrinth(http: &Http, info: &mut ModpackInfo) {
    use crate::content::modrinth;
    let hashes: Vec<String> = info.files.iter().filter(|f| f.problem.is_none()).filter_map(|f| f.sha1.clone()).collect();
    let Ok(versions) = modrinth::identify(http, &hashes).await else { return };
    let mut ids: Vec<String> = versions.values().map(|v| v.project_id.clone()).collect();
    ids.sort();
    ids.dedup();
    let mut projects = HashMap::new();
    for chunk in ids.chunks(100) {
        match modrinth::projects(http, chunk).await {
            Ok(list) => projects.extend(list.into_iter().map(|p| (p.id.clone(), p))),
            Err(_) => return,
        }
    }
    for f in &mut info.files {
        let Some(project) = f.sha1.as_ref().and_then(|h| versions.get(h)).and_then(|v| projects.get(&v.project_id)) else { continue };
        f.title = Some(project.title.clone());
        if f.problem.is_some() || f.server == ServerSupport::Unsupported {
            continue;
        }
        match project.server_side.as_deref() {
            Some("unsupported") => {
                f.client_only_on_modrinth = true;
                f.included = false;
            }
            Some("required") if f.server == ServerSupport::Unknown => f.server = ServerSupport::Required,
            Some("optional") if f.server == ServerSupport::Unknown => f.server = ServerSupport::Optional,
            _ => {}
        }
    }
    info.warnings = file_warnings(&info.files);
}

// -- installation -------------------------------------------------------------

/// Download the pack's server files into `dir`, then apply `overrides/` and
/// `server-overrides/`. `excluded` lists manifest paths the user turned off.
/// Progress: downloads take the first 85%, extraction the rest.
pub async fn install(http: &Http, pack: &Path, dir: &Path, excluded: &HashSet<String>, task: &TaskHandle) -> Result<()> {
    let index = read_pack_index(pack).await?;
    let jobs = server_downloads(&index, |f| !excluded.contains(&f.path))
        .into_iter()
        .map(|(f, rel)| Download::new(f, dir.join(rel)))
        .collect();
    download_all(http, jobs, task, 0.85).await?;

    // Overrides, then server overrides (later layers win). client-overrides are ignored.
    task.stage("Applying modpack files");
    let (pack, dest, skip, progress) = (pack.to_path_buf(), dir.to_path_buf(), excluded.clone(), task.clone());
    // Bundled jars the user excluded are not extracted.
    tokio::task::spawn_blocking(move || extract_overrides(&pack, &dest, |key| !skip.contains(key), &progress, 0.85, 0.15))
        .await
        .map_err(|e| Error::other(e.to_string()))??;
    Ok(())
}

/// Read a pack's manifest off the async runtime.
pub(crate) async fn read_pack_index(pack: &Path) -> Result<Index> {
    let p = pack.to_path_buf();
    tokio::task::spawn_blocking(move || open(&p).and_then(|mut a| read_index(&mut a)))
        .await
        .map_err(|e| Error::other(e.to_string()))?
}

/// Paths (as `/`-separated keys) of every file in `overrides/` and `server-overrides/`.
pub(crate) fn override_keys(pack: &Path) -> Result<Vec<String>> {
    let mut archive = open(pack)?;
    let mut keys: Vec<String> = entries_under(&mut archive, "overrides/")?
        .into_iter()
        .chain(entries_under(&mut archive, "server-overrides/")?)
        .map(|(_, rel, _)| rel_key(&rel))
        .collect();
    keys.sort();
    keys.dedup();
    Ok(keys)
}

/// The manifest's downloads a server gets: not client-only, with a safe path, a
/// checksum and HTTPS links, each path once. `keep` filters further.
pub(crate) fn server_downloads(index: &Index, keep: impl Fn(&IndexFile) -> bool) -> Vec<(&IndexFile, PathBuf)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for f in &index.files {
        if f.server_support() == ServerSupport::Unsupported || !keep(f) {
            continue;
        }
        let Ok(rel) = safe_relative(&f.path) else { continue };
        if f.checksum().is_none() || f.downloads.is_empty() || f.downloads.iter().any(|u| !u.starts_with("https://")) {
            continue;
        }
        if seen.insert(f.path.to_ascii_lowercase()) {
            out.push((f, rel));
        }
    }
    out
}

/// One manifest file to fetch into `dest`.
pub(crate) struct Download {
    dest: PathBuf,
    urls: Vec<String>,
    checksum: Checksum,
    size: u64,
    name: String,
}

impl Download {
    /// `f` must come from [`server_downloads`], which guarantees a checksum.
    pub(crate) fn new(f: &IndexFile, dest: PathBuf) -> Download {
        Download { dest, urls: f.downloads.clone(), checksum: f.checksum().expect("checked by server_downloads"), size: f.file_size.max(1), name: f.path.clone() }
    }
}

/// Download `jobs` in parallel, each verified against the pack's checksum.
/// Progress runs from 0 to `span`.
pub(crate) async fn download_all(http: &Http, jobs: Vec<Download>, task: &TaskHandle, span: f64) -> Result<()> {
    let total: u64 = jobs.iter().map(|j| j.size).sum::<u64>().max(1);
    let done = Arc::new(AtomicU64::new(0));
    let count = jobs.len();
    task.stage(format!("Downloading {count} modpack file{}", if count == 1 { "" } else { "s" }));
    task.fraction(0.0);
    let mut stream = futures_util::stream::iter(jobs.into_iter().map(|job| {
        let child = task.quiet_child();
        let done = done.clone();
        async move {
            let mut last_err = None;
            for url in &job.urls {
                match http.download(url, &job.dest, Some(&job.checksum), &child).await {
                    Ok(()) => {
                        done.fetch_add(job.size, Ordering::Relaxed);
                        return Ok(());
                    }
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(e) => last_err = Some(e),
                }
            }
            let e = last_err.unwrap_or_else(|| Error::other("no download"));
            let name = job.name;
            Err(match e {
                Error::ChecksumMismatch { .. } => Error::Install(format!("{name} did not match the checksum in the modpack")),
                other => Error::Install(format!("Could not download {name}: {other}")),
            })
        }
    }))
    .buffer_unordered(CONCURRENCY);
    while let Some(r) = stream.next().await {
        // Dropping the stream on an error cancels the downloads still running.
        r?;
        task.fraction(span * done.load(Ordering::Relaxed) as f64 / total as f64);
    }
    drop(stream);
    task.check()
}

/// Extract `overrides/`, then `server-overrides/` (later layers win), into `dest`:
/// the entries whose key `keep` accepts. Blocking. Progress runs from `from` by `span`.
pub(crate) fn extract_overrides(pack: &Path, dest: &Path, keep: impl Fn(&str) -> bool, task: &TaskHandle, from: f64, span: f64) -> Result<()> {
    let token = task.token().clone();
    let mut archive = open(pack)?;
    let layers = [entries_under(&mut archive, "overrides/")?, entries_under(&mut archive, "server-overrides/")?];
    let layers = layers.map(|l| l.into_iter().filter(|(_, rel, _)| keep(&rel_key(rel))).collect::<Vec<_>>());
    let total: u64 = layers.iter().flatten().map(|e| e.2).sum::<u64>().max(1);
    if total > MAX_EXTRACT_BYTES {
        return Err(Error::Incompatible("The modpack's bundled files are too large to extract".into()));
    }
    let mut written: u64 = 0;
    for layer in &layers {
        for (i, rel, _) in layer {
            if token.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let target = dest.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            // Never write through something that is not a plain file.
            if let Ok(meta) = std::fs::symlink_metadata(&target) {
                if meta.file_type().is_symlink() || meta.is_dir() {
                    return Err(Error::Incompatible(format!("Cannot overwrite {} with a modpack file", rel.display())));
                }
            }
            let entry = archive.by_index(*i).map_err(|e| Error::Incompatible(format!("The modpack archive is damaged: {e}")))?;
            let mut limited = entry.take(MAX_EXTRACT_BYTES - written + 1);
            let tmp = target.with_file_name(format!(
                "{}.knife-part",
                target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            ));
            let mut out = std::fs::File::create(&tmp)?;
            let n = std::io::copy(&mut limited, &mut out);
            drop(out);
            let n = match n {
                Ok(n) => n,
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(Error::Incompatible(format!("Could not extract {}: {e}", rel.display())));
                }
            };
            written += n;
            if written > MAX_EXTRACT_BYTES {
                let _ = std::fs::remove_file(&tmp);
                return Err(Error::Incompatible("The modpack's bundled files are too large to extract".into()));
            }
            if target.exists() {
                std::fs::remove_file(&target)?;
            }
            std::fs::rename(&tmp, &target)?;
            task.fraction(from + span * (written as f64 / total as f64).min(1.0));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn index_json(files: serde_json::Value, deps: serde_json::Value) -> String {
        serde_json::json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": "1.2.3",
            "name": "Test Pack",
            "summary": "A pack",
            "files": files,
            "dependencies": deps,
        })
        .to_string()
    }

    fn write_pack(path: &Path, index: &str, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let opts = SimpleFileOptions::default();
        zip.start_file(INDEX_FILE, opts).unwrap();
        zip.write_all(index.as_bytes()).unwrap();
        for (name, data) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn file(path: &str, server: Option<&str>) -> serde_json::Value {
        let mut v = serde_json::json!({
            "path": path,
            "hashes": { "sha1": "a".repeat(40), "sha512": "b".repeat(128) },
            "downloads": [format!("https://cdn.modrinth.com/data/x/{path}")],
            "fileSize": 100,
        });
        if let Some(s) = server {
            v["env"] = serde_json::json!({ "client": "required", "server": s });
        }
        v
    }

    #[test]
    fn safe_paths() {
        assert_eq!(safe_relative("mods/a.jar").unwrap(), PathBuf::from("mods").join("a.jar"));
        assert!(safe_relative("config//x.toml").is_ok());
        for bad in [
            "../evil.jar",
            "mods/../../evil.jar",
            "/etc/passwd",
            "C:/Windows/evil.dll",
            "C:evil",
            "mods\\..\\evil.jar",
            "mods/./a.jar",
            "",
            "mods/CON",
            "mods/nul.txt",
            "mods/com1.jar",
            "mods/a.jar:stream",
            "mods/trailing. ",
        ] {
            assert!(safe_relative(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(safe_relative("mods/console.jar").is_ok());
        assert_eq!(safe_relative("config\\a.toml").unwrap(), PathBuf::from("config").join("a.toml"));
        assert!(safe_relative("\\evil").is_err());
        assert!(safe_relative("mods/com10.jar").is_ok());
    }

    #[test]
    fn loader_detection() {
        let deps = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        let (mc, kind, l) = server_kind(&deps(&[("minecraft", "1.20.1"), ("forge", "47.2.0")])).unwrap();
        assert_eq!((mc.as_str(), kind, l.as_deref()), ("1.20.1", ServerKind::Forge, Some("47.2.0")));
        assert_eq!(server_kind(&deps(&[("minecraft", "1.21.1"), ("neoforge", "21.1.77")])).unwrap().1, ServerKind::NeoForge);
        assert_eq!(server_kind(&deps(&[("minecraft", "1.21.4"), ("fabric-loader", "0.16.9")])).unwrap().1, ServerKind::Fabric);
        assert_eq!(server_kind(&deps(&[("minecraft", "1.21.4")])).unwrap().1, ServerKind::Vanilla);
        assert_eq!(server_kind(&deps(&[("minecraft", "1.21"), ("quilt-loader", "0.26")])).unwrap_err().code(), "unsupported");
        assert!(server_kind(&deps(&[("forge", "47.2.0")])).is_err());
        assert!(server_kind(&deps(&[("minecraft", "1.20.1"), ("forge", "1"), ("fabric-loader", "2")])).is_err());
    }

    #[test]
    fn inspect_classifies_files() {
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("p.mrpack");
        let mut bad_host = file("mods/elsewhere.jar", Some("required"));
        bad_host["downloads"] = serde_json::json!(["https://example.org/elsewhere.jar"]);
        let mut insecure = file("mods/insecure.jar", Some("required"));
        insecure["downloads"] = serde_json::json!(["http://cdn.modrinth.com/insecure.jar"]);
        let files = serde_json::json!([
            file("mods/server.jar", Some("required")),
            file("mods/optional.jar", Some("optional")),
            file("mods/client.jar", Some("unsupported")),
            file("mods/unknown.jar", None),
            file("../escape.jar", Some("required")),
            bad_host,
            insecure,
        ]);
        let index = index_json(files, serde_json::json!({ "minecraft": "1.20.1", "fabric-loader": "0.15.0" }));
        write_pack(
            &pack,
            &index,
            &[
                ("overrides/config/a.toml", b"a"),
                ("overrides/mods/bundled.jar", b"jar"),
                ("server-overrides/server.properties", b"motd=x"),
                ("client-overrides/options.txt", b"client"),
            ],
        );
        let info = inspect(&pack).unwrap();
        assert_eq!(info.name, "Test Pack");
        assert_eq!(info.kind, ServerKind::Fabric);
        assert_eq!(info.loader.as_deref(), Some("0.15.0"));
        let get = |p: &str| info.files.iter().find(|f| f.path == p).unwrap();
        assert!(get("mods/server.jar").included);
        assert!(get("mods/optional.jar").included);
        assert!(!get("mods/client.jar").included, "client-only mods are excluded");
        assert_eq!(get("mods/unknown.jar").server, ServerSupport::Unknown);
        assert!(get("mods/unknown.jar").included);
        assert!(get("../escape.jar").problem.is_some() && !get("../escape.jar").included);
        assert!(get("mods/insecure.jar").problem.is_some());
        assert_eq!(get("mods/elsewhere.jar").untrusted_hosts, vec!["example.org".to_string()]);
        assert_eq!(info.overrides.files, 2);
        assert_eq!(info.overrides.jars, 1);
        let bundled = get("mods/bundled.jar");
        assert!(bundled.bundled && bundled.included);
        // SHA-1 of the bytes "jar", so the file can be looked up on Modrinth.
        assert_eq!(bundled.sha1.as_deref(), Some("f92e777f4341930bad9b2422283c4680d00dbc06"));
        assert_eq!(info.server_overrides.files, 1);
        assert_eq!(info.client_override_files, 1);
        assert!(info.warnings.iter().any(|w| w.contains("do not say") || w.contains("does not say")));
        assert!(info.warnings.iter().any(|w| w.contains("example.org")));
    }

    #[test]
    fn rejects_unsafe_archive_entries() {
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("p.mrpack");
        let index = index_json(serde_json::json!([]), serde_json::json!({ "minecraft": "1.21.4" }));
        write_pack(&pack, &index, &[("overrides/../../evil.txt", b"x")]);
        assert!(inspect(&pack).is_err());

        // Symbolic links are refused.
        let pack2 = dir.path().join("link.mrpack");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&pack2).unwrap());
        zip.start_file(INDEX_FILE, SimpleFileOptions::default()).unwrap();
        zip.write_all(index.as_bytes()).unwrap();
        zip.add_symlink("overrides/link", "/etc/passwd", SimpleFileOptions::default()).unwrap();
        zip.finish().unwrap();
        assert!(inspect(&pack2).is_err());

        // Not a pack at all.
        let plain = dir.path().join("plain.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&plain).unwrap());
        zip.start_file("hello.txt", SimpleFileOptions::default()).unwrap();
        zip.finish().unwrap();
        assert_eq!(inspect(&plain).unwrap_err().code(), "incompatible");
    }

    #[tokio::test]
    async fn install_applies_overrides_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("p.mrpack");
        // No downloadable files, so this runs offline.
        let files = serde_json::json!([file("mods/client.jar", Some("unsupported"))]);
        let index = index_json(files, serde_json::json!({ "minecraft": "1.21.4" }));
        write_pack(
            &pack,
            &index,
            &[
                ("overrides/config/shared.toml", b"from overrides"),
                ("overrides/config/only-overrides.toml", b"o"),
                ("server-overrides/config/shared.toml", b"from server-overrides"),
                ("server-overrides/world/datapacks/pack.zip", b"zip"),
                ("client-overrides/options.txt", b"client"),
                ("overrides/mods/keep.jar", b"keep"),
                ("overrides/mods/drop.jar", b"drop"),
            ],
        );
        let server = dir.path().join("server");
        std::fs::create_dir_all(&server).unwrap();
        let excluded = HashSet::from(["mods/drop.jar".to_string()]);
        install(&Http::new(), &pack, &server, &excluded, &TaskHandle::detached()).await.unwrap();
        assert!(server.join("mods/keep.jar").is_file());
        assert!(!server.join("mods/drop.jar").exists(), "excluded bundled jars are not extracted");
        assert_eq!(std::fs::read_to_string(server.join("config/shared.toml")).unwrap(), "from server-overrides");
        assert_eq!(std::fs::read_to_string(server.join("config/only-overrides.toml")).unwrap(), "o");
        assert!(server.join("world/datapacks/pack.zip").is_file());
        assert!(!server.join("options.txt").exists(), "client-overrides must not be applied");
        assert!(!server.join("mods/client.jar").exists(), "client-only files are not downloaded");
        assert!(!std::fs::read_dir(server.join("config")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".knife-part")));
    }

    #[tokio::test]
    async fn cancelled_install_stops() {
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("p.mrpack");
        let index = index_json(serde_json::json!([]), serde_json::json!({ "minecraft": "1.21.4" }));
        write_pack(&pack, &index, &[("overrides/a.txt", b"a")]);
        let task = TaskHandle::detached();
        task.token().cancel();
        let server = dir.path().join("server");
        std::fs::create_dir_all(&server).unwrap();
        assert_eq!(install(&Http::new(), &pack, &server, &HashSet::new(), &task).await.unwrap_err().code(), "cancelled");
    }
}
