use super::{Catalog, GameVersion, InstallOutcome};
use crate::download::Checksum;
use crate::error::{Error, Result};
use crate::model::LaunchTarget;
use crate::tasks::TaskHandle;
use crate::version;
use std::path::Path;

const API: &str = "https://api.purpurmc.org/v2/purpur";

pub async fn versions(c: &Catalog) -> Result<Vec<GameVersion>> {
    let v = c.json(API).await?;
    let mut out: Vec<GameVersion> = v["versions"]
        .as_array()
        .ok_or_else(|| Error::other("Unexpected response from Purpur"))?
        .iter()
        .filter_map(|v| v.as_str())
        .map(|id| GameVersion { id: id.into(), stable: !version::is_prerelease(id) })
        .collect();
    out.sort_by(|a, b| version::compare(&b.id, &a.id));
    Ok(out)
}

pub async fn install(c: &Catalog, version: &str, dir: &Path, task: &TaskHandle) -> Result<InstallOutcome> {
    task.stage(format!("Resolving Purpur {version}"));
    let latest: serde_json::Value = c.http.get_json(&format!("{API}/{version}/latest")).await?;
    let build = latest["build"]
        .as_str()
        .map(str::to_string)
        .or_else(|| latest["build"].as_u64().map(|b| b.to_string()))
        .ok_or_else(|| Error::Install(format!("Purpur {version} has no builds")))?;
    let md5 = latest["md5"].as_str().map(|s| Checksum::Md5(s.into()));
    task.stage(format!("Downloading Purpur {version} build {build}"));
    let url = format!("{API}/{version}/{build}/download");
    c.http.download(&url, &dir.join("server.jar"), md5.as_ref(), task).await?;
    Ok(InstallOutcome { launch: LaunchTarget::default(), build: Some(build) })
}
