//! Official server software sources: version catalogs and installation.

mod fabric;
mod forge;
mod mojang;
mod papermc;
pub mod pumpkin;
mod purpur;
mod spigot;

use crate::download::Http;
use crate::error::{Error, Result};
use crate::java::{self, JavaRequirement};
use crate::kind::ServerKind;
use crate::model::LaunchTarget;
use crate::tasks::TaskHandle;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub use forge::{detect_launch as detect_forge_launch, neoforge_game};
pub use mojang::VersionManifest;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameVersion {
    pub id: String,
    pub stable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderVersion {
    pub id: String,
    pub stable: bool,
    /// Marked "recommended" by the loader's maintainers.
    pub recommended: bool,
}

pub struct InstallRequest<'a> {
    pub kind: ServerKind,
    pub version: &'a str,
    /// Loader version (Fabric/Forge/NeoForge); `None` selects the recommended one.
    pub loader: Option<&'a str>,
    pub dir: &'a Path,
    /// Java used to run installers (Forge, NeoForge, Spigot BuildTools).
    pub java: &'a Path,
    pub work_dir: &'a Path,
}

#[derive(Debug, Clone)]
pub struct InstallOutcome {
    pub launch: LaunchTarget,
    pub build: Option<String>,
}

/// A cached response and when it was fetched.
type CacheEntry = (Instant, Arc<serde_json::Value>);

/// Version catalog with a short-lived in-memory cache.
#[derive(Clone)]
pub struct Catalog {
    pub(crate) http: Http,
    cache: Arc<Mutex<HashMap<String, CacheEntry>>>,
}

const CACHE_TTL: Duration = Duration::from_secs(10 * 60);

impl Catalog {
    pub fn new(http: Http) -> Self {
        Catalog { http, cache: Default::default() }
    }

    pub(crate) async fn json(&self, url: &str) -> Result<Arc<serde_json::Value>> {
        {
            let cache = self.cache.lock().await;
            if let Some((at, v)) = cache.get(url) {
                if at.elapsed() < CACHE_TTL {
                    return Ok(v.clone());
                }
            }
        }
        let v: serde_json::Value = self.http.get_json(url).await?;
        let v = Arc::new(v);
        self.cache.lock().await.insert(url.to_string(), (Instant::now(), v.clone()));
        Ok(v)
    }

    pub(crate) async fn text(&self, url: &str) -> Result<Arc<serde_json::Value>> {
        {
            let cache = self.cache.lock().await;
            if let Some((at, v)) = cache.get(url) {
                if at.elapsed() < CACHE_TTL {
                    return Ok(v.clone());
                }
            }
        }
        let t = self.http.get_text(url).await?;
        let v = Arc::new(serde_json::Value::String(t));
        self.cache.lock().await.insert(url.to_string(), (Instant::now(), v.clone()));
        Ok(v)
    }

    /// Versions available for a server type, newest first.
    pub async fn game_versions(&self, kind: ServerKind) -> Result<Vec<GameVersion>> {
        match kind {
            ServerKind::Vanilla => mojang::versions(self).await,
            ServerKind::Paper => papermc::versions(self, "paper").await,
            ServerKind::Velocity => papermc::versions(self, "velocity").await,
            ServerKind::Waterfall => papermc::versions(self, "waterfall").await,
            ServerKind::Purpur => purpur::versions(self).await,
            ServerKind::Spigot => spigot::versions(self).await,
            ServerKind::Fabric => fabric::game_versions(self).await,
            ServerKind::Forge => forge::forge_game_versions(self).await,
            ServerKind::NeoForge => forge::neoforge_game_versions(self).await,
            ServerKind::BungeeCord => Ok(vec![GameVersion { id: "latest".into(), stable: true }]),
            ServerKind::Pumpkin => pumpkin::versions(self).await,
        }
    }

    pub async fn loader_versions(&self, kind: ServerKind, game: &str) -> Result<Vec<LoaderVersion>> {
        match kind {
            ServerKind::Fabric => fabric::loader_versions(self).await,
            ServerKind::Forge => forge::forge_versions(self, game).await,
            ServerKind::NeoForge => forge::neoforge_versions(self, game).await,
            _ => Ok(Vec::new()),
        }
    }

    /// The Java version range a server needs. Not meaningful for native servers
    /// (see [`ServerKind::uses_java`]); callers skip Java for those.
    pub async fn java_requirement(&self, kind: ServerKind, version: &str) -> JavaRequirement {
        let min = match kind {
            ServerKind::Velocity => papermc::java_minimum(self, "velocity", version).await.unwrap_or(21),
            ServerKind::Waterfall => papermc::java_minimum(self, "waterfall", version).await.unwrap_or(17),
            ServerKind::BungeeCord => 17,
            _ => match mojang::java_major(self, version).await {
                Ok(Some(m)) => m,
                _ => java::fallback_java_for_minecraft(version),
            },
        };
        java::requirement_for(kind, min)
    }

    /// Download and install server software into `req.dir`.
    pub async fn install(&self, req: InstallRequest<'_>, task: &TaskHandle) -> Result<InstallOutcome> {
        tokio::fs::create_dir_all(req.dir).await?;
        match req.kind {
            ServerKind::Vanilla => mojang::install(self, req.version, req.dir, task).await,
            ServerKind::Paper => papermc::install(self, "paper", req.version, req.dir, task).await,
            ServerKind::Velocity => papermc::install(self, "velocity", req.version, req.dir, task).await,
            ServerKind::Waterfall => papermc::install(self, "waterfall", req.version, req.dir, task).await,
            ServerKind::Purpur => purpur::install(self, req.version, req.dir, task).await,
            ServerKind::Fabric => fabric::install(self, req.version, req.loader, req.dir, task).await,
            ServerKind::Forge => forge::install_forge(self, &req, task).await,
            ServerKind::NeoForge => forge::install_neoforge(self, &req, task).await,
            ServerKind::Spigot => spigot::install(self, &req, task).await,
            ServerKind::Pumpkin => pumpkin::install(self, req.version, req.dir, task).await,
            ServerKind::BungeeCord => {
                task.stage("Downloading BungeeCord");
                let url = "https://ci.md-5.net/job/BungeeCord/lastSuccessfulBuild/artifact/bootstrap/target/BungeeCord.jar";
                self.http.download(url, &req.dir.join("server.jar"), None, task).await?;
                Ok(InstallOutcome { launch: LaunchTarget::default(), build: None })
            }
        }
    }
}

/// Pick the loader version to install when none was specified.
pub(crate) fn pick_loader(list: &[LoaderVersion]) -> Option<&LoaderVersion> {
    list.iter().find(|l| l.recommended).or_else(|| list.iter().find(|l| l.stable)).or_else(|| list.first())
}

pub(crate) fn install_error(what: &str, log: &[String]) -> Error {
    let tail: Vec<&String> = log.iter().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
    let detail = tail.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n");
    Error::Install(format!("{what} failed.\n{detail}"))
}

pub(crate) fn java_cmd(java: &Path, dir: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(java);
    cmd.current_dir(dir);
    cmd
}

pub(crate) fn rel(dir: &Path, p: &Path) -> String {
    p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

#[allow(dead_code)]
pub(crate) fn tmp_file(work: &Path, name: &str) -> PathBuf {
    work.join(format!("{}-{name}", uuid::Uuid::new_v4()))
}
