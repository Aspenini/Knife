//! Java runtime detection, selection and managed downloads (Eclipse Temurin).

use crate::download::{extract_archive, Checksum, Http};
use crate::error::{Error, Result};
use crate::kind::ServerKind;
use crate::store::Paths;
use crate::tasks::TaskHandle;
use crate::version;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaRuntime {
    /// Path to the `java` executable.
    pub path: PathBuf,
    pub major: u32,
    pub version: String,
    pub vendor: Option<String>,
    /// Downloaded and owned by Knife.
    pub managed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaRequirement {
    pub min: u32,
    pub max: Option<u32>,
}

impl JavaRequirement {
    pub fn accepts(&self, major: u32) -> bool {
        major >= self.min && self.max.map(|m| major <= m).unwrap_or(true)
    }
}

pub const fn java_exe() -> &'static str {
    if cfg!(windows) {
        "java.exe"
    } else {
        "java"
    }
}

/// Java needed by a given Minecraft version when the exact value is not known.
pub fn fallback_java_for_minecraft(mc: &str) -> u32 {
    if version::release_parts(mc).is_none() {
        return 25; // weekly snapshots are always current
    }
    if version::at_least(mc, "26.1") {
        25
    } else if version::at_least(mc, "1.20.5") {
        21
    } else if version::at_least(mc, "1.18") {
        17
    } else if version::at_least(mc, "1.17") {
        16
    } else {
        8
    }
}

/// Turn the minimum Java version a game version needs into an accepted range.
pub fn requirement_for(kind: ServerKind, min: u32) -> JavaRequirement {
    if kind.is_proxy() {
        return JavaRequirement { min, max: None };
    }
    let max = match min {
        0..=8 => Some(8),
        9..=16 => Some(17),
        // Mods often cap the Java version they run on (NeoForge enforces it), so
        // modded servers get exactly the Java Mojang ships for that release, like
        // the official launcher does.
        _ if kind.is_modded() => Some(min),
        _ => None,
    };
    JavaRequirement { min, max }
}

fn major_from_version(v: &str) -> Option<u32> {
    let v = v.trim().trim_matches('"');
    let mut parts = v.split(|c: char| c == '.' || c == '_' || c == '+' || c == '-');
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

/// Inspect a Java home or executable.
pub fn probe(path: &Path) -> Option<JavaRuntime> {
    let exe = if path.is_dir() { path.join("bin").join(java_exe()) } else { path.to_path_buf() };
    if !exe.is_file() {
        return None;
    }
    let home = exe.parent()?.parent()?;
    let mut version = None;
    let mut vendor = None;
    if let Ok(release) = std::fs::read_to_string(home.join("release")) {
        for line in release.lines() {
            if let Some(v) = line.strip_prefix("JAVA_VERSION=") {
                version = Some(v.trim_matches('"').to_string());
            } else if let Some(v) = line.strip_prefix("IMPLEMENTOR=") {
                vendor = Some(v.trim_matches('"').to_string());
            }
        }
    }
    if version.is_none() {
        version = run_version(&exe);
    }
    let version = version?;
    let major = major_from_version(&version)?;
    Some(JavaRuntime { path: exe, major, version, vendor, managed: false })
}

fn run_version(exe: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("-version");
    crate::process::hide_window_std(&mut cmd);
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    let start = text.find("version \"")? + 9;
    let end = text[start..].find('"')? + start;
    Some(text[start..end].to_string())
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default()
}

/// Find a Java home inside an extracted archive root (handles macOS bundles).
fn find_home(root: &Path) -> Option<PathBuf> {
    let candidates = [root.to_path_buf(), root.join("Contents").join("Home")];
    for c in candidates {
        if c.join("bin").join(java_exe()).is_file() {
            return Some(c);
        }
    }
    None
}

fn candidate_homes(paths: &Paths) -> Vec<(PathBuf, bool)> {
    let mut homes: Vec<(PathBuf, bool)> = Vec::new();
    for dir in subdirs(&paths.java_dir()) {
        if let Some(h) = find_home(&dir) {
            homes.push((h, true));
        }
    }
    if let Ok(jh) = std::env::var("JAVA_HOME") {
        homes.push((PathBuf::from(jh), false));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let exe = dir.join(java_exe());
            if exe.is_file() {
                let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
                if let Some(home) = exe.parent().and_then(|b| b.parent()) {
                    homes.push((home.to_path_buf(), false));
                }
            }
        }
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    let home = dirs::home_dir().unwrap_or_default();
    roots.push(home.join(".jdks"));
    roots.push(home.join(".sdkman/candidates/java"));
    #[cfg(windows)]
    {
        for pf in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Ok(base) = std::env::var(pf) {
                for vendor in [
                    "Java", "Eclipse Adoptium", "Eclipse Foundation", "AdoptOpenJDK", "Microsoft", "Zulu",
                    "BellSoft", "Amazon Corretto", "Semeru", "OpenJDK", "Liberica", "GraalVM",
                ] {
                    roots.push(PathBuf::from(&base).join(vendor));
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        for r in ["/usr/lib/jvm", "/usr/java", "/opt/java", "/opt/jdk", "/usr/local/java"] {
            roots.push(PathBuf::from(r));
        }
    }
    #[cfg(target_os = "macos")]
    {
        roots.push(PathBuf::from("/Library/Java/JavaVirtualMachines"));
        roots.push(home.join("Library/Java/JavaVirtualMachines"));
        for d in subdirs(Path::new("/opt/homebrew/opt")).into_iter().chain(subdirs(Path::new("/usr/local/opt"))) {
            if d.file_name().map(|n| n.to_string_lossy().starts_with("openjdk")).unwrap_or(false) {
                for jdk in subdirs(&d.join("libexec")) {
                    homes.push((jdk.join("Contents/Home"), false));
                }
            }
        }
    }
    for root in roots {
        for dir in subdirs(&root) {
            if let Some(h) = find_home(&dir) {
                homes.push((h, false));
            }
        }
    }
    homes
}

/// Detect Java runtimes installed on this machine plus those managed by Knife.
/// Performs blocking file system access; call from a blocking context.
pub fn detect(paths: &Paths) -> Vec<JavaRuntime> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (home, managed) in candidate_homes(paths) {
        let key = std::fs::canonicalize(&home).unwrap_or(home.clone());
        if !seen.insert(key) {
            continue;
        }
        if let Some(mut rt) = probe(&home) {
            rt.managed = managed;
            out.push(rt);
        }
    }
    out.sort_by(|a, b| b.major.cmp(&a.major).then(a.managed.cmp(&b.managed).reverse()));
    out
}

/// Choose the best runtime for a requirement: the exact minimum version when
/// available (most compatible), otherwise the lowest accepted newer version.
pub fn select(runtimes: &[JavaRuntime], req: JavaRequirement) -> Option<JavaRuntime> {
    let mut ok: Vec<&JavaRuntime> = runtimes.iter().filter(|r| req.accepts(r.major)).collect();
    ok.sort_by_key(|r| (r.major, !r.managed));
    ok.first().map(|r| (*r).clone())
}

#[derive(Deserialize)]
struct AdoptiumAsset {
    binary: AdoptiumBinary,
    release_name: String,
}
#[derive(Deserialize)]
struct AdoptiumBinary {
    package: AdoptiumPackage,
}
#[derive(Deserialize)]
struct AdoptiumPackage {
    checksum: Option<String>,
    link: String,
    name: String,
}

fn adoptium_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

fn adoptium_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        "arm" => "arm",
        "x86" => "x32",
        _ => "x64",
    }
}

async fn find_asset(http: &Http, major: u32) -> Result<Option<AdoptiumAsset>> {
    let arches: Vec<&str> = if adoptium_arch() == "aarch64" && cfg!(target_os = "macos") {
        vec!["aarch64", "x64"] // Rosetta fallback for old Java versions
    } else {
        vec![adoptium_arch()]
    };
    for arch in arches {
        for image in ["jre", "jdk"] {
            let url = format!(
                "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture={arch}&image_type={image}&os={}&vendor=eclipse",
                adoptium_os()
            );
            let resp = http.client().get(&url).send().await?;
            if resp.status().as_u16() == 404 {
                continue;
            }
            let assets: Vec<AdoptiumAsset> = resp.error_for_status()?.json().await?;
            if let Some(a) = assets.into_iter().next() {
                return Ok(Some(a));
            }
        }
    }
    Ok(None)
}

/// Download a Temurin runtime satisfying `req` into Knife's Java directory.
pub async fn download(http: &Http, paths: &Paths, req: JavaRequirement, task: &TaskHandle) -> Result<JavaRuntime> {
    let mut majors = vec![req.min];
    for lts in [17, 21, 25] {
        if lts > req.min && req.accepts(lts) {
            majors.push(lts);
        }
    }
    let mut asset = None;
    let mut chosen = req.min;
    for m in majors {
        task.stage(format!("Looking up Java {m}"));
        if let Some(a) = find_asset(http, m).await? {
            asset = Some(a);
            chosen = m;
            break;
        }
    }
    let asset = asset.ok_or(Error::JavaNotFound { required: req.min })?;
    let java_dir = paths.java_dir();
    tokio::fs::create_dir_all(&java_dir).await?;
    let archive = paths.temp_dir().join(&asset.binary.package.name);
    task.stage(format!("Downloading Java {chosen}"));
    let checksum = asset.binary.package.checksum.clone().map(Checksum::Sha256);
    http.download(&asset.binary.package.link, &archive, checksum.as_ref(), task).await?;
    task.stage(format!("Installing Java {chosen}"));
    task.set_cancellable(false);
    let staging = java_dir.join(format!(".staging-{}", uuid::Uuid::new_v4()));
    let final_dir = java_dir.join(format!("temurin-{}", asset.release_name.replace('+', "_")));
    let (staging2, archive2, final2) = (staging.clone(), archive.clone(), final_dir.clone());
    let result = tokio::task::spawn_blocking(move || -> Result<PathBuf> {
        extract_archive(&archive2, &staging2)?;
        let _ = std::fs::remove_file(&archive2);
        // Archives contain a single top-level folder.
        let top = subdirs(&staging2).into_iter().next().ok_or_else(|| Error::Install("The Java archive was empty".into()))?;
        if final2.exists() {
            std::fs::remove_dir_all(&final2)?;
        }
        std::fs::rename(&top, &final2)?;
        let _ = std::fs::remove_dir_all(&staging2);
        find_home(&final2).ok_or_else(|| Error::Install("The Java archive did not contain a runtime".into()))
    })
    .await
    .map_err(|e| Error::other(e.to_string()))?;
    let home = match result {
        Ok(h) => h,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    let mut rt = probe(&home).ok_or_else(|| Error::Install("The downloaded Java runtime could not be started".into()))?;
    rt.managed = true;
    Ok(rt)
}

/// Remove a Knife-managed runtime.
pub fn remove_managed(paths: &Paths, rt: &JavaRuntime) -> Result<()> {
    let root = paths.java_dir();
    let mut dir = rt.path.parent().and_then(|b| b.parent()).map(Path::to_path_buf).ok_or(Error::PathOutsideRoot)?;
    // Walk up to the direct child of the java dir (macOS bundles are nested).
    while dir.parent().map(|p| p != root).unwrap_or(false) {
        dir = dir.parent().unwrap().to_path_buf();
    }
    if dir.parent() != Some(root.as_path()) {
        return Err(Error::PathOutsideRoot);
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(major_from_version("1.8.0_392"), Some(8));
        assert_eq!(major_from_version("\"21.0.2\""), Some(21));
        assert_eq!(major_from_version("25"), Some(25));
        assert_eq!(major_from_version("17.0.9+9"), Some(17));
    }

    #[test]
    fn selection_prefers_exact() {
        let rt = |m| JavaRuntime { path: PathBuf::from(format!("/j{m}")), major: m, version: m.to_string(), vendor: None, managed: false };
        let all = vec![rt(25), rt(21), rt(17), rt(8)];
        assert_eq!(select(&all, requirement_for(ServerKind::Paper, 21)).unwrap().major, 21);
        assert_eq!(select(&all, requirement_for(ServerKind::Paper, 8)).unwrap().major, 8);
        assert_eq!(select(&[rt(25)], requirement_for(ServerKind::Paper, 21)).unwrap().major, 25);
        assert!(select(&[rt(25)], requirement_for(ServerKind::Forge, 8)).is_none());
        // Modded servers get exactly the Java Mojang ships, since mods cap it.
        assert!(select(&[rt(25)], requirement_for(ServerKind::NeoForge, 21)).is_none());
        assert_eq!(select(&[rt(21), rt(25)], requirement_for(ServerKind::Fabric, 21)).unwrap().major, 21);
        assert_eq!(fallback_java_for_minecraft("1.12.2"), 8);
        assert_eq!(fallback_java_for_minecraft("26.4"), 25);
    }
}
