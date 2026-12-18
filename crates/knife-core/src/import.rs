//! Detecting existing server folders and importing Fork installations.
//! Imports never modify the server folder itself.

use crate::config;
use crate::kind::ServerKind;
use crate::model::{LaunchTarget, ScheduleEntry, ScheduledAction};
use crate::providers;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Detected {
    pub path: PathBuf,
    pub name: String,
    pub kind: Option<ServerKind>,
    pub version: Option<String>,
    pub build: Option<String>,
    pub launch: Option<LaunchTarget>,
    /// Port from the server's configuration.
    pub port: Option<u16>,
    /// Folder looks like a Minecraft server at all.
    pub looks_like_server: bool,
}

fn zip_entry(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

fn zip_has_prefix(zip: &zip::ZipArchive<std::fs::File>, prefix: &str) -> bool {
    zip.file_names().any(|n| n.starts_with(prefix))
}

/// Inspect a server jar: (kind, version).
pub fn inspect_jar(path: &Path) -> (Option<ServerKind>, Option<String>) {
    let Ok(file) = std::fs::File::open(path) else { return (None, None) };
    let Ok(mut zip) = zip::ZipArchive::new(file) else { return (None, None) };
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();

    if zip_has_prefix(&zip, "com/velocitypowered/proxy") {
        let v = zip_entry(&mut zip, "META-INF/MANIFEST.MF")
            .and_then(|m| m.lines().find_map(|l| l.strip_prefix("Implementation-Version:").map(|v| v.trim().to_string())));
        return (Some(ServerKind::Velocity), v);
    }
    if zip_has_prefix(&zip, "net/md_5/bungee") {
        let waterfall = zip_has_prefix(&zip, "io/github/waterfallmc") || name.contains("waterfall");
        let kind = if waterfall { ServerKind::Waterfall } else { ServerKind::BungeeCord };
        return (Some(kind), None);
    }
    if zip_has_prefix(&zip, "net/fabricmc/") || zip.by_name("fabric-server-launch.properties").is_ok() || zip.by_name("install.properties").is_ok() {
        let game = zip_entry(&mut zip, "install.properties")
            .and_then(|p| p.lines().find_map(|l| l.strip_prefix("game-version=").map(str::to_string)));
        return (Some(ServerKind::Fabric), game);
    }
    // Paper and Purpur: paperclip jars list their contents in META-INF/versions.list.
    if let Some(list) = zip_entry(&mut zip, "META-INF/versions.list") {
        let lower = list.to_ascii_lowercase();
        let kind = if lower.contains("purpur") { ServerKind::Purpur } else { ServerKind::Paper };
        let version = zip_entry(&mut zip, "version.json")
            .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
            .and_then(|v| v["id"].as_str().or(v["name"].as_str()).map(str::to_string))
            .or_else(|| {
                // e.g. "<hash>\tpaper-1.21.4\tpaper-1.21.4.jar"
                list.split_whitespace().find_map(|t| t.strip_suffix(".jar")).and_then(|t| t.rsplit('-').next()).map(str::to_string)
            });
        return (Some(kind), version);
    }
    if zip_has_prefix(&zip, "io/papermc/paperclip") || zip_has_prefix(&zip, "com/destroystokyo/paper") {
        return (Some(ServerKind::Paper), None);
    }
    if zip_has_prefix(&zip, "org/spigotmc") || zip_has_prefix(&zip, "org/bukkit/craftbukkit") {
        let version = zip_entry(&mut zip, "version.json")
            .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
            .and_then(|v| v["id"].as_str().map(str::to_string));
        return (Some(ServerKind::Spigot), version);
    }
    if let Some(v) = zip_entry(&mut zip, "version.json") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&v) {
            return (Some(ServerKind::Vanilla), v["id"].as_str().map(str::to_string));
        }
    }
    if zip_has_prefix(&zip, "net/minecraft/server") {
        return (Some(ServerKind::Vanilla), None);
    }
    (None, None)
}

fn list_jars(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.to_ascii_lowercase().ends_with(".jar") && !n.to_ascii_lowercase().contains("installer"))
                .collect()
        })
        .unwrap_or_default()
}

fn single_subdir(dir: &Path) -> Option<String> {
    let subs: Vec<String> = std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    (subs.len() == 1).then(|| subs[0].clone())
}

/// The Pumpkin executable in a server folder: `pumpkin(.exe)` or a release
/// asset name such as `pumpkin-X64-Linux`.
fn pumpkin_binary(dir: &Path) -> Option<String> {
    let preferred = providers::pumpkin::binary_name();
    if dir.join(preferred).is_file() {
        return Some(preferred.into());
    }
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            l.starts_with("pumpkin") && !l.ends_with(".toml") && (if cfg!(windows) { l.ends_with(".exe") } else { !l.contains('.') })
        })
        .collect();
    names.sort();
    names.into_iter().next()
}

/// Pumpkin logs `Starting Pumpkin 0.3.0+26.4-26.70 Java Minecraft ...` on start.
fn pumpkin_version_from_log(dir: &Path) -> Option<String> {
    let log = std::fs::read_to_string(dir.join("logs").join("latest.log")).ok()?;
    log.lines().find_map(|l| l.split("Starting Pumpkin ").nth(1)?.split_whitespace().next().map(str::to_string))
}

/// Figure out what kind of server lives in `dir`.
pub fn detect(dir: &Path) -> Detected {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Server".into());
    let mut d = Detected { path: dir.to_path_buf(), name, kind: None, version: None, build: None, launch: None, port: None, looks_like_server: false };
    if dir.join(config::pumpkin::FILE).is_file() && !dir.join(config::SERVER_PROPERTIES).is_file() {
        d.kind = Some(ServerKind::Pumpkin);
        d.port = Some(config::pumpkin::port(dir));
        d.looks_like_server = true;
        d.launch = pumpkin_binary(dir).map(|file| LaunchTarget::Native { file });
        d.version = pumpkin_version_from_log(dir);
        return d;
    }
    let props = config::read_properties(dir).ok();
    d.port = props.as_ref().and_then(|p| p.get("server-port")).and_then(|p| p.parse().ok());
    d.looks_like_server = dir.join("server.properties").exists()
        || dir.join("eula.txt").exists()
        || dir.join("velocity.toml").exists()
        || dir.join("config.yml").exists() && dir.join("modules").exists();

    // Forge / NeoForge leave their version in the libraries folder.
    for (lib, kind) in [("libraries/net/neoforged/neoforge", ServerKind::NeoForge), ("libraries/net/minecraftforge/forge", ServerKind::Forge)] {
        let p = dir.join(lib);
        if let Some(full) = single_subdir(&p) {
            d.kind = Some(kind);
            d.launch = providers::detect_forge_launch(dir, lib, &full);
            d.version = Some(match kind {
                ServerKind::NeoForge => providers::neoforge_game(&full).unwrap_or_else(|| full.clone()),
                _ => full.split('-').next().unwrap_or(&full).to_string(),
            });
            d.build = Some(full);
            d.looks_like_server = true;
            return d;
        }
    }

    let jars = list_jars(dir);
    let mut ordered = jars.clone();
    // Prefer conventional names first.
    ordered.sort_by_key(|n| {
        let l = n.to_ascii_lowercase();
        if l == "server.jar" {
            0
        } else if l.contains("paper") || l.contains("purpur") || l.contains("spigot") || l.contains("velocity") || l.contains("waterfall") || l.contains("bungee") || l.contains("fabric") {
            1
        } else {
            2
        }
    });
    for jar in ordered {
        let (kind, version) = inspect_jar(&dir.join(&jar));
        if let Some(kind) = kind {
            d.kind = Some(kind);
            d.version = version;
            d.launch = Some(LaunchTarget::Jar { file: jar });
            d.looks_like_server = true;
            break;
        }
    }
    if matches!(d.kind, Some(k) if k.is_proxy()) {
        d.port = crate::proxy::proxy_port(d.kind.unwrap(), dir);
    }
    if d.kind == Some(ServerKind::BungeeCord) || d.kind == Some(ServerKind::Waterfall) {
        d.version = d.version.or(Some("latest".into()));
    }
    d
}

// ---------------------------------------------------------------------------
// Fork (legacy, https://github.com/ForkGG/Fork-legacy)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkEntry {
    pub name: String,
    pub path: PathBuf,
    pub exists: bool,
    pub kind: Option<ServerKind>,
    pub version: Option<String>,
    pub max_ram_mb: Option<u32>,
    pub java_path: Option<String>,
    pub startup_parameters: Option<String>,
    pub start_with_fork: bool,
    pub schedule: Vec<ScheduleEntry>,
    pub is_network: bool,
}

/// Location of a Fork installation's data folder, if one exists.
pub fn fork_data_dir() -> Option<PathBuf> {
    let base = dirs::config_dir()?; // %APPDATA% on Windows
    let legacy = base.join("Fork");
    legacy.join("persistence").join("entities.json").is_file().then_some(legacy)
}

/// Fork 2 (in development) keeps an SQLite database here.
pub fn fork2_database() -> Option<PathBuf> {
    let p = dirs::config_dir()?.join("ForkApp").join("persistence").join("app.db");
    p.is_file().then_some(p)
}

fn fork_kind(v: &serde_json::Value) -> Option<ServerKind> {
    // Fork serialises the VersionType enum as an integer by default:
    // Vanilla, Paper, Spigot, Waterfall, BungeeCord, Snapshot, Purpur, Fabric
    let by_index = |i: u64| match i {
        0 | 5 => Some(ServerKind::Vanilla),
        1 => Some(ServerKind::Paper),
        2 => Some(ServerKind::Spigot),
        3 => Some(ServerKind::Waterfall),
        4 => Some(ServerKind::BungeeCord),
        6 => Some(ServerKind::Purpur),
        7 => Some(ServerKind::Fabric),
        _ => None,
    };
    match v {
        serde_json::Value::Number(n) => n.as_u64().and_then(by_index),
        serde_json::Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "vanilla" | "snapshot" => Some(ServerKind::Vanilla),
            "paper" => Some(ServerKind::Paper),
            "spigot" => Some(ServerKind::Spigot),
            "waterfall" => Some(ServerKind::Waterfall),
            "bungeecord" => Some(ServerKind::BungeeCord),
            "purpur" => Some(ServerKind::Purpur),
            "fabric" => Some(ServerKind::Fabric),
            _ => None,
        },
        _ => None,
    }
}

fn fork_time(v: &serde_json::Value) -> Option<(u8, u8)> {
    let t = &v["Time"];
    let h = t["Hours"].as_u64().or_else(|| t["Hour"].as_u64())?;
    let m = t["Minutes"].as_u64().or_else(|| t["Minute"].as_u64()).unwrap_or(0);
    Some((h.min(23) as u8, m.min(59) as u8))
}

fn fork_schedule(v: &serde_json::Value) -> Vec<ScheduleEntry> {
    let mut out = Vec::new();
    let fields = [
        ("Restart1", ScheduledAction::Restart),
        ("Restart2", ScheduledAction::Restart),
        ("Restart3", ScheduledAction::Restart),
        ("Restart4", ScheduledAction::Restart),
        ("AutoStop1", ScheduledAction::Stop),
        ("AutoStop2", ScheduledAction::Stop),
        ("AutoStart1", ScheduledAction::Start),
        ("AutoStart2", ScheduledAction::Start),
    ];
    for (field, action) in fields {
        let e = &v[field];
        if e.is_null() {
            continue;
        }
        let enabled = e["Enabled"].as_bool().unwrap_or(false);
        if let Some((hour, minute)) = fork_time(e) {
            if enabled {
                out.push(ScheduleEntry { id: uuid::Uuid::new_v4(), enabled, action, hour, minute });
            }
        }
    }
    out
}

/// Read Fork's server and network list. `data_dir` is Fork's data folder.
pub fn read_fork(data_dir: &Path) -> crate::error::Result<Vec<ForkEntry>> {
    let entities: serde_json::Value = serde_json::from_slice(&std::fs::read(data_dir.join("persistence").join("entities.json"))?)?;
    let settings: serde_json::Value = std::fs::read(data_dir.join("persistence").join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(serde_json::Value::Null);
    let server_root = settings["ServerPath"].as_str().map(PathBuf::from).unwrap_or_else(|| data_dir.join("servers"));
    let mut out = Vec::new();
    for (list, is_network) in [("ServerList", false), ("NetworkList", true)] {
        let Some(items) = entities[list].as_array() else { continue };
        for item in items {
            let Some(name) = item["Name"].as_str() else { continue };
            let path = server_root.join(name);
            let version = &item["Version"];
            let kind = fork_kind(if is_network { &item["ProxyType"] } else { &version["Type"] }).or_else(|| fork_kind(&version["Type"]));
            let java = &item["JavaSettings"];
            let java_path = java["JavaPath"].as_str().map(str::to_string).filter(|p| !p.is_empty() && p != "java.exe" && p != "java");
            out.push(ForkEntry {
                name: name.to_string(),
                exists: path.is_dir(),
                path,
                kind,
                version: version["Version"].as_str().map(str::to_string),
                max_ram_mb: java["MaxRam"].as_u64().map(|r| r as u32),
                java_path,
                startup_parameters: java["StartupParameters"].as_str().map(str::to_string).filter(|s| !s.trim().is_empty()),
                start_with_fork: item["StartWithFork"].as_bool().unwrap_or(false),
                schedule: fork_schedule(item),
                is_network,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_fork_legacy_entities() {
        let dir = tempfile::tempdir().unwrap();
        let servers = dir.path().join("servers");
        std::fs::create_dir_all(servers.join("Survival")).unwrap();
        std::fs::create_dir_all(dir.path().join("persistence")).unwrap();
        std::fs::write(
            dir.path().join("persistence/settings.json"),
            serde_json::json!({ "ServerPath": servers }).to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("persistence/entities.json"),
            r#"{"ServerList":[{"UID":"a","Name":"Survival","StartWithFork":true,
                "Version":{"Type":1,"Version":"1.20.4","Build":400},
                "JavaSettings":{"MaxRam":6144,"JavaPath":"java.exe","StartupParameters":"-XX:+UseG1GC"},
                "Restart1":{"Enabled":true,"Time":{"Hours":4,"Minutes":30}},
                "Restart2":{"Enabled":false,"Time":{"Hours":6,"Minutes":0}}}],
              "NetworkList":[{"UID":"b","Name":"Hub","ProxyType":3,"Version":{"Type":3,"Version":"1.20"},"JavaSettings":{"MaxRam":512}}]}"#,
        )
        .unwrap();
        let list = read_fork(dir.path()).unwrap();
        assert_eq!(list.len(), 2);
        let s = &list[0];
        assert_eq!(s.kind, Some(ServerKind::Paper));
        assert!(s.exists && s.start_with_fork);
        assert_eq!(s.max_ram_mb, Some(6144));
        assert!(s.java_path.is_none());
        assert_eq!(s.schedule.len(), 1);
        assert_eq!((s.schedule[0].hour, s.schedule[0].minute), (4, 30));
        assert_eq!(list[1].kind, Some(ServerKind::Waterfall));
        assert!(list[1].is_network && !list[1].exists);
    }

    #[test]
    fn detects_vanilla_jar() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(dir.path().join("minecraft_server.jar")).unwrap());
            w.start_file::<_, ()>("version.json", Default::default()).unwrap();
            w.write_all(br#"{"id":"1.21.4","name":"1.21.4"}"#).unwrap();
            w.finish().unwrap();
        }
        std::fs::write(dir.path().join("server.properties"), "server-port=25570\n").unwrap();
        let d = detect(dir.path());
        assert_eq!(d.kind, Some(ServerKind::Vanilla));
        assert_eq!(d.version.as_deref(), Some("1.21.4"));
        assert_eq!(d.port, Some(25570));
        assert_eq!(d.launch, Some(LaunchTarget::Jar { file: "minecraft_server.jar".into() }));
    }

    #[test]
    fn detects_pumpkin() {
        let dir = tempfile::tempdir().unwrap();
        let bin = providers::pumpkin::binary_name();
        std::fs::write(dir.path().join(bin), b"binary").unwrap();
        std::fs::write(dir.path().join("pumpkin.toml"), "[networking.java]\naddress = \"0.0.0.0:25580\"\n").unwrap();
        std::fs::create_dir(dir.path().join("logs")).unwrap();
        std::fs::write(dir.path().join("logs").join("latest.log"), "22:13:25  INFO Starting Pumpkin 0.3.0+26.4-26.70 Java Minecraft (Protocol 778)\n").unwrap();
        let d = detect(dir.path());
        assert_eq!(d.kind, Some(ServerKind::Pumpkin));
        assert!(d.looks_like_server);
        assert_eq!(d.port, Some(25580));
        assert_eq!(d.version.as_deref(), Some("0.3.0+26.4-26.70"));
        assert_eq!(d.launch, Some(LaunchTarget::Native { file: bin.into() }));
    }
}
