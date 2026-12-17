use super::{Catalog, GameVersion, InstallOutcome};
use crate::download::Checksum;
use crate::error::{Error, Result};
use crate::model::LaunchTarget;
use crate::tasks::TaskHandle;
use serde::Deserialize;
use std::path::Path;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Debug, Deserialize)]
pub struct VersionManifest {
    pub versions: Vec<ManifestEntry>,
}

#[derive(Debug, Deserialize)]
pub struct ManifestEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub sha1: Option<String>,
}

async fn manifest(c: &Catalog) -> Result<VersionManifest> {
    let v = c.json(MANIFEST).await?;
    Ok(serde_json::from_value((*v).clone())?)
}

pub async fn versions(c: &Catalog) -> Result<Vec<GameVersion>> {
    Ok(manifest(c)
        .await?
        .versions
        .into_iter()
        .filter(|v| v.kind == "release" || v.kind == "snapshot")
        .map(|v| GameVersion { stable: v.kind == "release", id: v.id })
        .collect())
}

async fn version_json(c: &Catalog, id: &str) -> Result<Option<serde_json::Value>> {
    let m = manifest(c).await?;
    let Some(entry) = m.versions.into_iter().find(|v| v.id == id) else { return Ok(None) };
    Ok(Some((*c.json(&entry.url).await?).clone()))
}

/// The Java major version Mojang declares for a game version.
pub async fn java_major(c: &Catalog, id: &str) -> Result<Option<u32>> {
    let Some(v) = version_json(c, id).await? else { return Ok(None) };
    Ok(Some(v["javaVersion"]["majorVersion"].as_u64().map(|m| m as u32).unwrap_or(8)))
}

pub async fn install(c: &Catalog, id: &str, dir: &Path, task: &TaskHandle) -> Result<InstallOutcome> {
    task.stage(format!("Resolving Minecraft {id}"));
    let v = version_json(c, id)
        .await?
        .ok_or_else(|| Error::Install(format!("Minecraft {id} was not found in Mojang's version list")))?;
    let server = &v["downloads"]["server"];
    let url = server["url"]
        .as_str()
        .ok_or_else(|| Error::Unsupported(format!("Mojang does not provide a server for Minecraft {id}")))?;
    let sha1 = server["sha1"].as_str().map(|s| Checksum::Sha1(s.to_string()));
    task.stage(format!("Downloading Minecraft {id}"));
    c.http.download(url, &dir.join("server.jar"), sha1.as_ref(), task).await?;
    Ok(InstallOutcome { launch: LaunchTarget::default(), build: None })
}
