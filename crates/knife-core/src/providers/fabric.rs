use super::{pick_loader, Catalog, GameVersion, InstallOutcome, LoaderVersion};
use crate::error::{Error, Result};
use crate::model::LaunchTarget;
use crate::tasks::TaskHandle;
use std::path::Path;

const META: &str = "https://meta.fabricmc.net/v2/versions";

pub async fn game_versions(c: &Catalog) -> Result<Vec<GameVersion>> {
    let v = c.json(&format!("{META}/game")).await?;
    Ok(v.as_array()
        .ok_or_else(|| Error::other("Unexpected response from Fabric"))?
        .iter()
        .filter_map(|g| {
            Some(GameVersion { id: g["version"].as_str()?.to_string(), stable: g["stable"].as_bool().unwrap_or(false) })
        })
        .collect())
}

pub async fn loader_versions(c: &Catalog) -> Result<Vec<LoaderVersion>> {
    let v = c.json(&format!("{META}/loader")).await?;
    let list: Vec<LoaderVersion> = v
        .as_array()
        .ok_or_else(|| Error::other("Unexpected response from Fabric"))?
        .iter()
        .filter_map(|l| {
            Some(LoaderVersion {
                id: l["version"].as_str()?.to_string(),
                stable: l["stable"].as_bool().unwrap_or(false),
                recommended: false,
            })
        })
        .collect();
    // Mark the newest stable loader as recommended.
    let mut list = list;
    if let Some(first) = list.iter_mut().find(|l| l.stable) {
        first.recommended = true;
    }
    Ok(list)
}

pub async fn install(c: &Catalog, game: &str, loader: Option<&str>, dir: &Path, task: &TaskHandle) -> Result<InstallOutcome> {
    task.stage("Resolving Fabric loader");
    let loaders = loader_versions(c).await?;
    let loader = match loader {
        Some(l) => l.to_string(),
        None => pick_loader(&loaders).ok_or_else(|| Error::Install("No Fabric loader available".into()))?.id.clone(),
    };
    let installers = c.json(&format!("{META}/installer")).await?;
    let installer = installers
        .as_array()
        .and_then(|a| a.iter().find(|i| i["stable"].as_bool() == Some(true)).or_else(|| a.first()))
        .and_then(|i| i["version"].as_str())
        .ok_or_else(|| Error::Install("No Fabric installer available".into()))?
        .to_string();
    let url = format!("{META}/loader/{game}/{loader}/{installer}/server/jar");
    task.stage(format!("Downloading Fabric {loader} for Minecraft {game}"));
    // Fabric's meta server does not publish checksums for the generated launcher jar.
    c.http.download(&url, &dir.join("server.jar"), None, task).await?;
    Ok(InstallOutcome { launch: LaunchTarget::default(), build: Some(loader) })
}
