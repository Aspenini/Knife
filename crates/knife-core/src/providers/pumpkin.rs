//! Pumpkin (https://github.com/Pumpkin-MC/Pumpkin): a native Minecraft server
//! written in Rust. Releases are published on GitHub with one executable per
//! platform and a `checksums.sha256` file; GitHub also reports a SHA-256 digest
//! for every asset. Only versioned releases are offered: the rolling `nightly`
//! and `canary` tags are marked as pre-releases and their contents change
//! without notice.

use super::{Catalog, GameVersion, InstallOutcome};
use crate::download::Checksum;
use crate::error::{Error, Result};
use crate::model::LaunchTarget;
use crate::tasks::TaskHandle;
use serde::Deserialize;
use std::path::Path;

pub const RELEASES_API: &str = "https://api.github.com/repos/Pumpkin-MC/Pumpkin/releases?per_page=30";
const CHECKSUMS_ASSET: &str = "checksums.sha256";

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Asset {
    pub name: String,
    pub browser_download_url: String,
    /// `sha256:<hex>`, computed by GitHub.
    #[serde(default)]
    pub digest: Option<String>,
}

/// Name of the release asset for an operating system and CPU architecture
/// (`std::env::consts::OS` / `ARCH`). The baseline x86-64 build is used rather
/// than the `X64-v3` one, which needs AVX2.
pub fn asset_name(os: &str, arch: &str) -> Option<&'static str> {
    Some(match (os, arch) {
        ("windows", "x86_64") => "pumpkin-X64-Windows.exe",
        ("windows", "aarch64") => "pumpkin-ARM64-Windows.exe",
        ("linux", "x86_64") => "pumpkin-X64-Linux",
        ("linux", "aarch64") => "pumpkin-ARM64-Linux",
        ("macos", "aarch64") => "pumpkin-ARM64-macOS",
        ("macos", "x86_64") => "pumpkin-X64-macOS",
        _ => return None,
    })
}

fn host_asset() -> Result<&'static str> {
    asset_name(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| Error::Unsupported(format!("Pumpkin does not publish a build for {} on {}", std::env::consts::OS, std::env::consts::ARCH)))
}

/// File the executable is installed as in the server folder.
pub fn binary_name() -> &'static str {
    if cfg!(windows) {
        "pumpkin.exe"
    } else {
        "pumpkin"
    }
}

/// The Java Edition version a release tag targets: `0.3.0+26.4-26.70` is
/// Pumpkin 0.3.0 for Java 26.4 (and Bedrock 26.70).
pub fn minecraft_version(tag: &str) -> Option<&str> {
    let (_, build) = tag.split_once('+')?;
    let java = build.split('-').next()?;
    (!java.is_empty()).then_some(java)
}

async fn releases(catalog: &Catalog) -> Result<Vec<Release>> {
    let v = catalog.json(RELEASES_API).await?;
    serde_json::from_value((*v).clone()).map_err(|e| Error::other(format!("Unexpected answer from GitHub: {e}")))
}

/// Published releases that have a build for `asset`, newest first.
pub(crate) fn usable<'a>(list: &'a [Release], asset: &str) -> Vec<&'a Release> {
    list.iter().filter(|r| !r.draft && !r.prerelease && r.assets.iter().any(|a| a.name == asset)).collect()
}

pub async fn versions(catalog: &Catalog) -> Result<Vec<GameVersion>> {
    let asset = host_asset()?;
    let list = releases(catalog).await?;
    let out: Vec<GameVersion> = usable(&list, asset).into_iter().map(|r| GameVersion { id: r.tag_name.clone(), stable: true }).collect();
    if out.is_empty() {
        return Err(Error::Unsupported(format!("No Pumpkin release has a build for this computer ({asset})")));
    }
    Ok(out)
}

/// The expected SHA-256 of `asset` according to a `checksums.sha256` file.
pub(crate) fn checksum_from_list(text: &str, asset: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == asset && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
    })
}

/// Work out the SHA-256 to verify against. When the release publishes both a
/// checksum file and GitHub digests, they must agree.
pub(crate) fn expected_sha256(listed: Option<String>, digest: Option<&str>) -> Result<Option<String>> {
    let digest = digest.and_then(|d| d.strip_prefix("sha256:")).map(str::to_ascii_lowercase);
    match (listed, digest) {
        (Some(a), Some(b)) if a != b => Err(Error::Install("The Pumpkin release's checksums do not match each other. Try again later or choose another version.".into())),
        (a, b) => Ok(a.or(b)),
    }
}

pub async fn install(catalog: &Catalog, version: &str, dir: &Path, task: &TaskHandle) -> Result<InstallOutcome> {
    task.stage("Finding Pumpkin release");
    let asset_name = host_asset()?;
    let list = releases(catalog).await?;
    let release = list
        .iter()
        .find(|r| r.tag_name == version && !r.draft)
        .ok_or_else(|| Error::other(format!("Pumpkin {version} was not found on GitHub")))?;
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == asset_name)
        .ok_or_else(|| Error::Unsupported(format!("Pumpkin {version} has no build for this computer ({asset_name})")))?;
    let listed = match release.assets.iter().find(|a| a.name == CHECKSUMS_ASSET) {
        Some(sums) => {
            let text = catalog.http.get_text(&sums.browser_download_url).await?;
            Some(checksum_from_list(&text, asset_name).ok_or_else(|| Error::Install(format!("{CHECKSUMS_ASSET} has no entry for {asset_name}")))?)
        }
        None => None,
    };
    let sha = expected_sha256(listed, asset.digest.as_deref())?;
    task.check()?;
    task.stage(format!("Downloading Pumpkin {version}"));
    let dest = dir.join(binary_name());
    catalog.http.download(&asset.browser_download_url, &dest, sha.map(Checksum::Sha256).as_ref(), task).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755)).await?;
    }
    Ok(InstallOutcome { launch: LaunchTarget::Native { file: binary_name().into() }, build: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assets_and_versions() {
        assert_eq!(asset_name("windows", "x86_64"), Some("pumpkin-X64-Windows.exe"));
        assert_eq!(asset_name("linux", "aarch64"), Some("pumpkin-ARM64-Linux"));
        assert_eq!(asset_name("macos", "aarch64"), Some("pumpkin-ARM64-macOS"));
        assert_eq!(asset_name("freebsd", "x86_64"), None);
        assert_eq!(minecraft_version("0.3.0+26.4-26.70"), Some("26.4"));
        assert_eq!(minecraft_version("nightly"), None);
    }

    #[test]
    fn release_filtering() {
        let json = r#"[
            {"tag_name":"canary","prerelease":true,"assets":[{"name":"pumpkin-X64-Linux","browser_download_url":"u"}]},
            {"tag_name":"0.3.0+26.4-26.70","assets":[{"name":"pumpkin-ARM64-macOS","browser_download_url":"u"}]},
            {"tag_name":"0.2.2+26.3-26.60","assets":[{"name":"pumpkin-X64-Linux","browser_download_url":"u","digest":"sha256:AB"}]}
        ]"#;
        let list: Vec<Release> = serde_json::from_str(json).unwrap();
        let tags: Vec<_> = usable(&list, "pumpkin-X64-Linux").iter().map(|r| r.tag_name.as_str()).collect();
        assert_eq!(tags, ["0.2.2+26.3-26.60"]);
        assert_eq!(usable(&list, "pumpkin-ARM64-macOS").len(), 1);
    }

    #[test]
    fn checksums() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let text = format!("{a}  pumpkin-X64-Linux\n{b} *pumpkin-X64-Windows.exe\nzz  pumpkin-ARM64-Linux\n");
        assert_eq!(checksum_from_list(&text, "pumpkin-X64-Linux"), Some(a.clone()));
        assert_eq!(checksum_from_list(&text, "pumpkin-X64-Windows.exe"), Some("b".repeat(64)));
        assert_eq!(checksum_from_list(&text, "pumpkin-ARM64-Linux"), None);
        assert_eq!(checksum_from_list(&text, "pumpkin-X64-Linux-musl"), None);

        let digest = format!("sha256:{a}");
        assert_eq!(expected_sha256(Some(a.clone()), Some(&digest)).unwrap(), Some(a.clone()));
        assert_eq!(expected_sha256(None, Some(&digest)).unwrap(), Some(a.clone()));
        assert_eq!(expected_sha256(Some(a.clone()), None).unwrap(), Some(a.clone()));
        assert_eq!(expected_sha256(None, None).unwrap(), None);
        assert!(expected_sha256(Some("c".repeat(64)), Some(&digest)).is_err());
    }
}
