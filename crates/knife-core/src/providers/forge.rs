//! Forge and NeoForge, installed with their official installers.

use super::{install_error, java_cmd, pick_loader, rel, Catalog, GameVersion, InstallOutcome, InstallRequest, LoaderVersion};
use crate::download::Checksum;
use crate::error::{Error, Result};
use crate::model::LaunchTarget;
use crate::process::run_streaming;
use crate::tasks::TaskHandle;
use crate::version;
use std::collections::BTreeMap;
use std::path::Path;

const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
const FORGE_PROMOS: &str = "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
const NEO_MAVEN: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge";
const NEO_VERSIONS: &str = "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge";

fn parse_maven_versions(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<version>") {
        let after = &rest[start + 9..];
        let Some(end) = after.find("</version>") else { break };
        out.push(after[..end].trim().to_string());
        rest = &after[end..];
    }
    out
}

async fn forge_all(c: &Catalog) -> Result<Vec<String>> {
    let v = c.text(&format!("{FORGE_MAVEN}/maven-metadata.xml")).await?;
    Ok(parse_maven_versions(v.as_str().unwrap_or_default()))
}

fn forge_game(full: &str) -> &str {
    full.split('-').next().unwrap_or(full)
}

pub async fn forge_game_versions(c: &Catalog) -> Result<Vec<GameVersion>> {
    let mut games: Vec<String> = forge_all(c).await?.iter().map(|f| forge_game(f).to_string()).collect();
    games.retain(|g| version::at_least(g, "1.7.10"));
    games.sort_by(|a, b| version::compare(b, a));
    games.dedup();
    Ok(games.into_iter().map(|id| GameVersion { stable: !version::is_prerelease(&id), id }).collect())
}

pub async fn forge_versions(c: &Catalog, game: &str) -> Result<Vec<LoaderVersion>> {
    let promos = c.json(FORGE_PROMOS).await.ok();
    let promo = |suffix: &str| {
        promos.as_ref().and_then(|p| p["promos"][format!("{game}-{suffix}")].as_str().map(str::to_string))
    };
    let recommended = promo("recommended").or_else(|| promo("latest"));
    let mut list: Vec<LoaderVersion> = forge_all(c)
        .await?
        .into_iter()
        .filter(|f| forge_game(f) == game)
        .map(|full| {
            let forge_part = full.split_once('-').map(|x| x.1).unwrap_or(&full).to_string();
            let rec = recommended.as_deref().map(|r| forge_part == r || forge_part.starts_with(&format!("{r}-"))).unwrap_or(false);
            LoaderVersion { id: full, stable: true, recommended: rec }
        })
        .collect();
    list.sort_by(|a, b| version::compare(forge_tail(&b.id), forge_tail(&a.id)));
    Ok(list)
}

fn forge_tail(full: &str) -> &str {
    full.split_once('-').map(|x| x.1).unwrap_or(full)
}

/// Minecraft version a NeoForge version targets.
pub fn neoforge_game(v: &str) -> Option<String> {
    let base = v.split('-').next()?;
    let parts: Vec<u32> = base.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        // New calendar scheme: 26.1.2.5 -> 26.1.2, 26.4.0.34 -> 26.4
        [a, b, c, _] if *a >= 25 => Some(if *c == 0 { format!("{a}.{b}") } else { format!("{a}.{b}.{c}") }),
        // Legacy scheme: 21.1.77 -> 1.21.1, 21.0.10 -> 1.21
        [a, b, _] if *a >= 20 => Some(if *b == 0 { format!("1.{a}") } else { format!("1.{a}.{b}") }),
        _ => None,
    }
}

async fn neo_all(c: &Catalog) -> Result<Vec<String>> {
    let v = c.json(NEO_VERSIONS).await?;
    Ok(v["versions"]
        .as_array()
        .ok_or_else(|| Error::other("Unexpected response from NeoForge"))?
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect())
}

pub async fn neoforge_game_versions(c: &Catalog) -> Result<Vec<GameVersion>> {
    let mut by_game: BTreeMap<String, bool> = BTreeMap::new();
    for v in neo_all(c).await? {
        if let Some(g) = neoforge_game(&v) {
            let stable = !v.contains("beta") && !v.contains("alpha");
            let e = by_game.entry(g).or_insert(false);
            *e |= stable;
        }
    }
    let mut out: Vec<GameVersion> = by_game
        .into_iter()
        .map(|(id, any_stable)| GameVersion { stable: any_stable && !version::is_prerelease(&id), id })
        .collect();
    out.sort_by(|a, b| version::compare(&b.id, &a.id));
    Ok(out)
}

pub async fn neoforge_versions(c: &Catalog, game: &str) -> Result<Vec<LoaderVersion>> {
    let mut list: Vec<LoaderVersion> = neo_all(c)
        .await?
        .into_iter()
        .filter(|v| neoforge_game(v).as_deref() == Some(game))
        .map(|id| LoaderVersion { stable: !id.contains("beta") && !id.contains("alpha"), recommended: false, id })
        .collect();
    list.sort_by(|a, b| version::compare(&b.id, &a.id));
    if let Some(first) = list.iter_mut().find(|l| l.stable) {
        first.recommended = true;
    }
    Ok(list)
}

async fn sha1_sidecar(c: &Catalog, url: &str) -> Option<Checksum> {
    let text = c.http.get_text(&format!("{url}.sha1")).await.ok()?;
    let hash = text.split_whitespace().next()?.to_string();
    (hash.len() == 40).then_some(Checksum::Sha1(hash))
}

async fn run_installer(
    c: &Catalog,
    name: &str,
    url: &str,
    req: &InstallRequest<'_>,
    task: &TaskHandle,
) -> Result<()> {
    let installer = req.dir.join(format!("{}-installer.jar", name.to_ascii_lowercase()));
    task.stage(format!("Downloading {name} installer"));
    let checksum = sha1_sidecar(c, url).await;
    c.http.download(url, &installer, checksum.as_ref(), task).await?;
    task.stage(format!("Running {name} installer (this can take a few minutes)"));
    let mut cmd = java_cmd(req.java, req.dir);
    cmd.arg("-jar").arg(&installer).arg("--installServer");
    let mut log: Vec<String> = Vec::new();
    let status = run_streaming(cmd, task, |line| {
        if log.len() > 200 {
            log.remove(0);
        }
        log.push(line.to_string());
    })
    .await;
    let _ = tokio::fs::remove_file(&installer).await;
    let status = status?;
    if !status.success() {
        return Err(install_error(&format!("The {name} installer"), &log));
    }
    Ok(())
}

/// Locate how to launch an installed Forge/NeoForge server.
pub fn detect_launch(dir: &Path, lib_dir: &str, full: &str) -> Option<LaunchTarget> {
    let args_name = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };
    let args = dir.join(lib_dir).join(full).join(args_name);
    if args.is_file() {
        return Some(LaunchTarget::ArgsFile { file: rel(dir, &args) });
    }
    let mut jars: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            (l.starts_with("forge-") || l.starts_with("neoforge-")) && l.ends_with(".jar") && !l.contains("installer")
        })
        .collect();
    jars.sort_by_key(|n| {
        if n.contains("-shim") {
            0
        } else if n.contains("-universal") {
            1
        } else {
            2
        }
    });
    jars.into_iter().next().map(|file| LaunchTarget::Jar { file })
}

pub async fn install_forge(c: &Catalog, req: &InstallRequest<'_>, task: &TaskHandle) -> Result<InstallOutcome> {
    task.stage("Resolving Forge version");
    let full = match req.loader {
        Some(l) => l.to_string(),
        None => pick_loader(&forge_versions(c, req.version).await?)
            .ok_or_else(|| Error::Install(format!("Forge is not available for Minecraft {}", req.version)))?
            .id
            .clone(),
    };
    let url = format!("{FORGE_MAVEN}/{full}/forge-{full}-installer.jar");
    run_installer(c, "Forge", &url, req, task).await?;
    let launch = detect_launch(req.dir, "libraries/net/minecraftforge/forge", &full)
        .ok_or_else(|| Error::Install("The Forge installer finished but no server launcher was produced".into()))?;
    Ok(InstallOutcome { launch, build: Some(full) })
}

pub async fn install_neoforge(c: &Catalog, req: &InstallRequest<'_>, task: &TaskHandle) -> Result<InstallOutcome> {
    task.stage("Resolving NeoForge version");
    let v = match req.loader {
        Some(l) => l.to_string(),
        None => pick_loader(&neoforge_versions(c, req.version).await?)
            .ok_or_else(|| Error::Install(format!("NeoForge is not available for Minecraft {}", req.version)))?
            .id
            .clone(),
    };
    let url = format!("{NEO_MAVEN}/{v}/neoforge-{v}-installer.jar");
    run_installer(c, "NeoForge", &url, req, task).await?;
    let launch = detect_launch(req.dir, "libraries/net/neoforged/neoforge", &v)
        .ok_or_else(|| Error::Install("The NeoForge installer finished but no server launcher was produced".into()))?;
    Ok(InstallOutcome { launch, build: Some(v) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neoforge_mapping() {
        assert_eq!(neoforge_game("21.1.77").as_deref(), Some("1.21.1"));
        assert_eq!(neoforge_game("21.0.10-beta").as_deref(), Some("1.21"));
        assert_eq!(neoforge_game("20.4.237").as_deref(), Some("1.20.4"));
        assert_eq!(neoforge_game("26.1.2.5").as_deref(), Some("26.1.2"));
        assert_eq!(neoforge_game("26.4.0.34-beta").as_deref(), Some("26.4"));
        assert_eq!(neoforge_game("0.25w14craftmine.3-beta"), None);
    }

    #[test]
    fn maven_parse() {
        let xml = "<versions><version>1.20.1-47.2.0</version>\n<version>26.4-67.0.6</version></versions>";
        assert_eq!(parse_maven_versions(xml), vec!["1.20.1-47.2.0", "26.4-67.0.6"]);
        assert_eq!(forge_game("1.7.10-10.13.4.1614-1.7.10"), "1.7.10");
    }
}
