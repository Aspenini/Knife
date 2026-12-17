//! PaperMC projects (Paper, Velocity, Waterfall) via the Fill v3 API.

use super::{Catalog, GameVersion, InstallOutcome};
use crate::download::Checksum;
use crate::error::{Error, Result};
use crate::model::LaunchTarget;
use crate::tasks::TaskHandle;
use crate::version;
use std::path::Path;

const API: &str = "https://fill.papermc.io/v3/projects";

pub async fn versions(c: &Catalog, project: &str) -> Result<Vec<GameVersion>> {
    let v = c.json(&format!("{API}/{project}")).await?;
    let groups = v["versions"].as_object().ok_or_else(|| Error::other("Unexpected response from PaperMC"))?;
    let mut out: Vec<GameVersion> = groups
        .values()
        .filter_map(|g| g.as_array())
        .flatten()
        .filter_map(|v| v.as_str())
        .map(|id| GameVersion { id: id.to_string(), stable: !version::is_prerelease(id) })
        .collect();
    out.sort_by(|a, b| version::compare(&b.id, &a.id));
    out.dedup_by(|a, b| a.id == b.id);
    Ok(out)
}

pub async fn java_minimum(c: &Catalog, project: &str, version: &str) -> Option<u32> {
    let v = c.json(&format!("{API}/{project}/versions/{version}")).await.ok()?;
    v["version"]["java"]["version"]["minimum"].as_u64().map(|m| m as u32)
}

pub async fn install(c: &Catalog, project: &str, version: &str, dir: &Path, task: &TaskHandle) -> Result<InstallOutcome> {
    let name = match project {
        "paper" => "Paper",
        "velocity" => "Velocity",
        "waterfall" => "Waterfall",
        p => p,
    };
    task.stage(format!("Resolving {name} {version}"));
    let builds: serde_json::Value = c.http.get_json(&format!("{API}/{project}/versions/{version}/builds")).await?;
    let builds = builds.as_array().ok_or_else(|| Error::Install(format!("{name} {version} has no builds")))?;
    // Builds are newest first; prefer the newest stable build.
    let build = builds
        .iter()
        .find(|b| b["channel"].as_str() == Some("STABLE"))
        .or_else(|| builds.first())
        .ok_or_else(|| Error::Install(format!("{name} {version} has no builds")))?;
    let dl = &build["downloads"]["server:default"];
    let url = dl["url"].as_str().ok_or_else(|| Error::Install(format!("{name} {version} has no download")))?;
    let sha = dl["checksums"]["sha256"].as_str().map(|s| Checksum::Sha256(s.into()));
    let id = build["id"].as_u64().map(|i| i.to_string());
    task.stage(format!("Downloading {name} {version} build {}", id.as_deref().unwrap_or("?")));
    c.http.download(url, &dir.join("server.jar"), sha.as_ref(), task).await?;
    Ok(InstallOutcome { launch: LaunchTarget::default(), build: id })
}
