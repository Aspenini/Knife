//! Proxy networks: Velocity (`velocity.toml`) and BungeeCord/Waterfall
//! (`config.yml`) configuration, plus configuring backend servers to accept
//! forwarded players.

use crate::config::{self, yaml_edit};
use crate::error::{Error, Result};
use crate::kind::ServerKind;
use crate::model::{ForwardingMode, ServerConfig};
use crate::store::write_atomic;
use crate::version;
use rand::Rng;
use serde::Serialize;
use std::path::Path;

pub const FORWARDING_SECRET_FILE: &str = "forwarding.secret";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendEntry {
    pub name: String,
    pub address: String,
}

/// Resolved backend for writing the proxy configuration.
pub struct ResolvedBackend<'a> {
    pub name: String,
    pub address: String,
    pub server: Option<&'a ServerConfig>,
}

pub fn generate_secret() -> String {
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    (0..24).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}

pub fn read_secret(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join(FORWARDING_SECRET_FILE)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn write_secret(dir: &Path, secret: &str) -> Result<()> {
    let path = dir.join(FORWARDING_SECRET_FILE);
    write_atomic(&path, secret.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn ensure_secret(dir: &Path) -> Result<String> {
    if let Some(s) = read_secret(dir) {
        return Ok(s);
    }
    let s = generate_secret();
    write_secret(dir, &s)?;
    Ok(s)
}

/// Prepare a freshly installed proxy so it can be configured before its first start.
pub fn initialize(kind: ServerKind, dir: &Path, port: u16) -> Result<()> {
    match kind {
        ServerKind::Velocity => {
            if !dir.join("velocity.toml").exists() {
                let jar = dir.join("server.jar");
                let default = read_jar_entry(&jar, "default-velocity.toml")
                    .ok_or_else(|| Error::Install("The Velocity jar does not contain a default configuration".into()))?;
                let mut doc: toml_edit::DocumentMut = default.parse().map_err(|e| Error::other(format!("Invalid default velocity.toml: {e}")))?;
                doc["bind"] = toml_edit::value(format!("0.0.0.0:{port}"));
                write_atomic(&dir.join("velocity.toml"), doc.to_string().as_bytes())?;
            }
            ensure_secret(dir)?;
        }
        ServerKind::Waterfall | ServerKind::BungeeCord => {
            if !dir.join("config.yml").exists() {
                let yaml = format!(
                    "listeners:\n- host: 0.0.0.0:{port}\n  query_port: {port}\n  motd: '&1Another Bungee server'\n  max_players: 100\n  priorities: []\n  force_default_server: false\n  forced_hosts: {{}}\n  tab_list: GLOBAL_PING\n  ping_passthrough: false\nservers: {{}}\nip_forward: true\nonline_mode: true\n"
                );
                write_atomic(&dir.join("config.yml"), yaml.as_bytes())?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn read_jar_entry(jar: &Path, name: &str) -> Option<String> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(jar).ok()?).ok()?;
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

/// Read the proxy's port.
pub fn proxy_port(kind: ServerKind, dir: &Path) -> Option<u16> {
    match kind {
        ServerKind::Velocity => {
            let text = std::fs::read_to_string(dir.join("velocity.toml")).ok()?;
            let doc: toml_edit::DocumentMut = text.parse().ok()?;
            doc.get("bind")?.as_str()?.rsplit(':').next()?.parse().ok()
        }
        ServerKind::Waterfall | ServerKind::BungeeCord => {
            let text = std::fs::read_to_string(dir.join("config.yml")).ok()?;
            let v: serde_yaml::Value = serde_yaml::from_str(&text).ok()?;
            v["listeners"][0]["host"].as_str()?.rsplit(':').next()?.parse().ok()
        }
        _ => None,
    }
}

pub fn set_proxy_port(kind: ServerKind, dir: &Path, port: u16) -> Result<()> {
    match kind {
        ServerKind::Velocity => {
            let path = dir.join("velocity.toml");
            let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(&path)?.parse().map_err(|e| Error::other(format!("velocity.toml: {e}")))?;
            doc["bind"] = toml_edit::value(format!("0.0.0.0:{port}"));
            write_atomic(&path, doc.to_string().as_bytes())
        }
        ServerKind::Waterfall | ServerKind::BungeeCord => {
            let path = dir.join("config.yml");
            let mut v: serde_yaml::Value = serde_yaml::from_str(&std::fs::read_to_string(&path)?).map_err(|e| Error::other(format!("config.yml: {e}")))?;
            v["listeners"][0]["host"] = serde_yaml::Value::String(format!("0.0.0.0:{port}"));
            write_atomic(&path, serde_yaml::to_string(&v).map_err(|e| Error::other(e.to_string()))?.as_bytes())
        }
        _ => Err(Error::Unsupported("Not a proxy".into())),
    }
}

/// Backends currently listed in the proxy configuration.
pub fn read_backends(kind: ServerKind, dir: &Path) -> Result<Vec<BackendEntry>> {
    match kind {
        ServerKind::Velocity => {
            let Ok(text) = std::fs::read_to_string(dir.join("velocity.toml")) else { return Ok(Vec::new()) };
            let doc: toml_edit::DocumentMut = text.parse().map_err(|e| Error::other(format!("velocity.toml: {e}")))?;
            let Some(servers) = doc.get("servers").and_then(|s| s.as_table()) else { return Ok(Vec::new()) };
            Ok(servers
                .iter()
                .filter(|(k, _)| *k != "try")
                .filter_map(|(k, v)| Some(BackendEntry { name: k.to_string(), address: v.as_str()?.to_string() }))
                .collect())
        }
        ServerKind::Waterfall | ServerKind::BungeeCord => {
            let Ok(text) = std::fs::read_to_string(dir.join("config.yml")) else { return Ok(Vec::new()) };
            let v: serde_yaml::Value = serde_yaml::from_str(&text).map_err(|e| Error::other(format!("config.yml: {e}")))?;
            Ok(v["servers"]
                .as_mapping()
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, s)| Some(BackendEntry { name: k.as_str()?.to_string(), address: s["address"].as_str()?.to_string() }))
                        .collect()
                })
                .unwrap_or_default())
        }
        _ => Ok(Vec::new()),
    }
}

/// Write the backend list and forwarding mode into the proxy configuration.
/// Entries not managed by Knife and every other setting are preserved.
pub fn write_proxy_config(kind: ServerKind, dir: &Path, backends: &[ResolvedBackend], forwarding: ForwardingMode) -> Result<()> {
    match kind {
        ServerKind::Velocity => {
            let path = dir.join("velocity.toml");
            let text = std::fs::read_to_string(&path).map_err(|_| Error::other("velocity.toml is missing. Reinstall the proxy software."))?;
            let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| Error::other(format!("velocity.toml: {e}")))?;
            let mode = match forwarding {
                ForwardingMode::None => "NONE",
                ForwardingMode::Legacy => "LEGACY",
                ForwardingMode::Modern => "MODERN",
            };
            doc["player-info-forwarding-mode"] = toml_edit::value(mode);
            if forwarding == ForwardingMode::Modern {
                ensure_secret(dir)?;
                if doc.get("forwarding-secret-file").is_none() {
                    doc["forwarding-secret-file"] = toml_edit::value(FORWARDING_SECRET_FILE);
                }
            }
            let mut servers = toml_edit::Table::new();
            let mut tries = toml_edit::Array::new();
            for b in backends {
                servers[&b.name] = toml_edit::value(b.address.clone());
                tries.push(b.name.clone());
            }
            servers["try"] = toml_edit::value(tries);
            // Keep the original table's position and comments where possible.
            if let Some(existing) = doc.get_mut("servers").and_then(|s| s.as_table_mut()) {
                let keys: Vec<String> = existing.iter().map(|(k, _)| k.to_string()).collect();
                for k in keys {
                    existing.remove(&k);
                }
                for (k, v) in servers.iter() {
                    existing.insert(k, v.clone());
                }
            } else {
                doc["servers"] = toml_edit::Item::Table(servers);
            }
            // Remove forced hosts that point at servers that no longer exist.
            if let Some(forced) = doc.get_mut("forced-hosts").and_then(|f| f.as_table_mut()) {
                let names: Vec<String> = backends.iter().map(|b| b.name.clone()).collect();
                let stale: Vec<String> = forced
                    .iter()
                    .filter(|(_, v)| v.as_array().map(|a| a.iter().any(|x| x.as_str().map(|s| !names.contains(&s.to_string())).unwrap_or(false))).unwrap_or(false))
                    .map(|(k, _)| k.to_string())
                    .collect();
                for k in stale {
                    forced.remove(&k);
                }
            }
            write_atomic(&path, doc.to_string().as_bytes())
        }
        ServerKind::Waterfall | ServerKind::BungeeCord => {
            let path = dir.join("config.yml");
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let mut v: serde_yaml::Value = if text.trim().is_empty() {
                serde_yaml::Value::Mapping(Default::default())
            } else {
                serde_yaml::from_str(&text).map_err(|e| Error::other(format!("config.yml: {e}")))?
            };
            let mut servers = serde_yaml::Mapping::new();
            for b in backends {
                let mut entry = serde_yaml::Mapping::new();
                let motd = b
                    .server
                    .filter(|s| s.kind.uses_properties())
                    .and_then(|s| config::read_properties(&s.path).ok())
                    .and_then(|p| p.get("motd").map(str::to_string))
                    .unwrap_or_else(|| b.name.clone());
                entry.insert("motd".into(), motd.into());
                entry.insert("address".into(), b.address.clone().into());
                entry.insert("restricted".into(), false.into());
                servers.insert(b.name.clone().into(), entry.into());
            }
            v["servers"] = servers.into();
            v["ip_forward"] = (forwarding != ForwardingMode::None).into();
            let priorities: Vec<serde_yaml::Value> = backends.iter().map(|b| b.name.clone().into()).collect();
            if let Some(listeners) = v["listeners"].as_sequence_mut() {
                for l in listeners {
                    l["priorities"] = serde_yaml::Value::Sequence(priorities.clone());
                }
            }
            let out = serde_yaml::to_string(&v).map_err(|e| Error::other(e.to_string()))?;
            write_atomic(&path, out.as_bytes())
        }
        _ => Err(Error::Unsupported("Not a proxy".into())),
    }
}

/// Configure a backend server to accept players forwarded by the proxy.
/// Returns warnings the user should see (e.g. mods that are required).
pub fn configure_backend(backend: &ServerConfig, proxy_dir: &Path, forwarding: ForwardingMode) -> Result<Vec<String>> {
    let dir = &backend.path;
    let mut warnings = Vec::new();
    if backend.kind == ServerKind::Pumpkin {
        use config::pumpkin::ProxyForwarding;
        let secret;
        let fwd = match forwarding {
            ForwardingMode::Modern => {
                secret = ensure_secret(proxy_dir)?;
                ProxyForwarding::Velocity(&secret)
            }
            ForwardingMode::Legacy => ProxyForwarding::BungeeCord,
            ForwardingMode::None => ProxyForwarding::None,
        };
        config::pumpkin::join_network(dir, fwd)?;
        return Ok(warnings);
    }
    let mut props = config::read_properties(dir)?;
    // Players are authenticated by the proxy; the backend must not do it again,
    // and it must only be reachable through the proxy.
    props.set("online-mode", "false");
    props.set("server-ip", "127.0.0.1");
    if version::at_least(&backend.version, "1.19") {
        props.set("enforce-secure-profile", "false");
    }
    config::write_properties(dir, &props)?;

    match (forwarding, backend.kind) {
        (ForwardingMode::Modern, k) if k.is_paper_family() => {
            let secret = ensure_secret(proxy_dir)?;
            if version::at_least(&backend.version, "1.19") {
                let path = dir.join("config").join("paper-global.yml");
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let text = yaml_edit::set(&text, &["proxies", "velocity", "enabled"], yaml_edit::Scalar::Bool(true));
                let text = yaml_edit::set(&text, &["proxies", "velocity", "online-mode"], yaml_edit::Scalar::Bool(true));
                let text = yaml_edit::set(&text, &["proxies", "velocity", "secret"], yaml_edit::Scalar::Str(secret));
                std::fs::create_dir_all(dir.join("config"))?;
                write_atomic(&path, text.as_bytes())?;
            } else {
                let path = dir.join("paper.yml");
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let text = yaml_edit::set(&text, &["settings", "velocity-support", "enabled"], yaml_edit::Scalar::Bool(true));
                let text = yaml_edit::set(&text, &["settings", "velocity-support", "online-mode"], yaml_edit::Scalar::Bool(true));
                let text = yaml_edit::set(&text, &["settings", "velocity-support", "secret"], yaml_edit::Scalar::Str(secret));
                write_atomic(&path, text.as_bytes())?;
            }
            set_bungeecord(backend, false)?;
        }
        (ForwardingMode::Modern, ServerKind::Fabric) => warnings.push(format!(
            "{} needs the FabricProxy-Lite mod to accept modern forwarding. Install it from Mods and set its secret to the one in the proxy's forwarding.secret file.",
            backend.name
        )),
        (ForwardingMode::Modern, ServerKind::Forge | ServerKind::NeoForge) => warnings.push(format!(
            "{} needs the Proxy Compatible Forge mod to accept modern forwarding.",
            backend.name
        )),
        (ForwardingMode::Modern, _) => warnings.push(format!(
            "{} ({}) cannot accept modern forwarding. Use a Paper or Purpur server, or switch the network to legacy forwarding.",
            backend.name,
            backend.kind.name()
        )),
        (ForwardingMode::Legacy, k) if k.is_bukkit() => {
            set_bungeecord(backend, true)?;
            if k.is_paper_family() && version::at_least(&backend.version, "1.19") {
                let path = dir.join("config").join("paper-global.yml");
                if path.exists() {
                    let text = std::fs::read_to_string(&path)?;
                    let text = yaml_edit::set(&text, &["proxies", "velocity", "enabled"], yaml_edit::Scalar::Bool(false));
                    write_atomic(&path, text.as_bytes())?;
                }
            }
        }
        (ForwardingMode::Legacy, _) => warnings.push(format!(
            "{} ({}) does not support BungeeCord forwarding without extra mods.",
            backend.name,
            backend.kind.name()
        )),
        (ForwardingMode::None, _) => {}
    }
    Ok(warnings)
}

/// Paper 26 and later read BungeeCord support from `config/paper-global.yml`
/// (`proxies.bungee-cord.enabled`) and move `spigot.yml` aside on first start.
fn paper_owns_bungeecord(backend: &ServerConfig) -> bool {
    if !backend.kind.is_paper_family() {
        return false;
    }
    let dir = &backend.path;
    if dir.join("spigot.yml-README.txt").exists() {
        return true;
    }
    if dir.join("spigot.yml").exists() {
        return false;
    }
    let global = std::fs::read_to_string(dir.join("config").join("paper-global.yml")).unwrap_or_default();
    if let Some(i) = global.find("bungee-cord:") {
        // The new layout has an `enabled` key in the bungee-cord section.
        let section: String = global[i..].lines().skip(1).take_while(|l| l.starts_with("    ") || l.trim().is_empty() || l.trim_start().starts_with('#')).collect();
        if section.contains("enabled:") {
            return true;
        }
    }
    version::at_least(&backend.version, "26")
}

fn set_bungeecord(backend: &ServerConfig, enabled: bool) -> Result<()> {
    let dir = &backend.path;
    if paper_owns_bungeecord(backend) {
        let path = dir.join("config").join("paper-global.yml");
        if !enabled && !path.exists() {
            return Ok(());
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let text = yaml_edit::set(&text, &["proxies", "bungee-cord", "enabled"], yaml_edit::Scalar::Bool(enabled));
        std::fs::create_dir_all(dir.join("config"))?;
        return write_atomic(&path, text.as_bytes());
    }
    let path = dir.join("spigot.yml");
    if !enabled && !path.exists() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let text = yaml_edit::set(&text, &["settings", "bungeecord"], yaml_edit::Scalar::Bool(enabled));
    write_atomic(&path, text.as_bytes())
}

/// Restore a server that leaves a network to standalone operation.
pub fn release_backend(backend: &ServerConfig) -> Result<()> {
    let dir = &backend.path;
    if backend.kind == ServerKind::Pumpkin {
        return config::pumpkin::leave_network(dir);
    }
    let mut props = config::read_properties(dir)?;
    props.set("online-mode", "true");
    if props.get("server-ip") == Some("127.0.0.1") {
        props.set("server-ip", "");
    }
    config::write_properties(dir, &props)?;
    let paper = dir.join("config").join("paper-global.yml");
    if paper.exists() {
        let text = std::fs::read_to_string(&paper)?;
        write_atomic(&paper, yaml_edit::set(&text, &["proxies", "velocity", "enabled"], yaml_edit::Scalar::Bool(false)).as_bytes())?;
    }
    set_bungeecord(backend, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VELOCITY: &str = "# Config version. Do not change this\nconfig-version = \"2.7\"\n\n# What port should the proxy be bound to?\nbind = \"0.0.0.0:25577\"\nplayer-info-forwarding-mode = \"NONE\"\nforwarding-secret-file = \"forwarding.secret\"\n\n[servers]\n# Configure your servers here.\nlobby = \"127.0.0.1:30066\"\nfactions = \"127.0.0.1:30067\"\ntry = [\n    \"lobby\"\n]\n\n[forced-hosts]\n\"lobby.example.com\" = [\n    \"lobby\"\n]\n\"factions.example.com\" = [\n    \"factions\"\n]\n\n[advanced]\ncompression-threshold = 256\n";

    #[test]
    fn velocity_config_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("velocity.toml"), VELOCITY).unwrap();
        let backends = vec![ResolvedBackend { name: "lobby".into(), address: "127.0.0.1:25566".into(), server: None }];
        write_proxy_config(ServerKind::Velocity, dir.path(), &backends, ForwardingMode::Modern).unwrap();
        let text = std::fs::read_to_string(dir.path().join("velocity.toml")).unwrap();
        assert!(text.contains("# Config version. Do not change this"));
        assert!(text.contains("compression-threshold = 256"));
        assert!(text.contains("player-info-forwarding-mode = \"MODERN\""));
        let list = read_backends(ServerKind::Velocity, dir.path()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].address, "127.0.0.1:25566");
        assert!(!text.contains("factions.example.com"));
        assert!(text.contains("lobby.example.com"));
        assert!(read_secret(dir.path()).is_some());
        assert_eq!(proxy_port(ServerKind::Velocity, dir.path()), Some(25577));
        set_proxy_port(ServerKind::Velocity, dir.path(), 25600).unwrap();
        assert_eq!(proxy_port(ServerKind::Velocity, dir.path()), Some(25600));
    }

    #[test]
    fn bungee_config() {
        let dir = tempfile::tempdir().unwrap();
        initialize(ServerKind::BungeeCord, dir.path(), 25577).unwrap();
        let backends = vec![
            ResolvedBackend { name: "hub".into(), address: "127.0.0.1:25566".into(), server: None },
            ResolvedBackend { name: "pvp".into(), address: "127.0.0.1:25567".into(), server: None },
        ];
        write_proxy_config(ServerKind::BungeeCord, dir.path(), &backends, ForwardingMode::Legacy).unwrap();
        let list = read_backends(ServerKind::BungeeCord, dir.path()).unwrap();
        assert_eq!(list.len(), 2);
        let v: serde_yaml::Value = serde_yaml::from_str(&std::fs::read_to_string(dir.path().join("config.yml")).unwrap()).unwrap();
        assert_eq!(v["listeners"][0]["priorities"][0].as_str(), Some("hub"));
        assert_eq!(v["ip_forward"].as_bool(), Some(true));
    }

    fn backend(dir: &Path, version: &str) -> ServerConfig {
        use crate::model::*;
        ServerConfig {
            id: uuid::Uuid::new_v4(),
            name: "lobby".into(),
            path: dir.to_path_buf(),
            kind: ServerKind::Paper,
            version: version.into(),
            build: None,
            launch: LaunchTarget::default(),
            jvm: JvmSettings::default(),
            server_args: vec![],
            auto_start: false,
            restart_on_crash: false,
            schedule: vec![],
            network: None,
            java_major: None,
            created_at: chrono::Utc::now(),
            imported: false,
            order: 0,
            pending_worlds: Vec::new(),
            backup: Default::default(),
        }
    }

    #[test]
    fn legacy_forwarding_follows_the_paper_config_layout() {
        let yaml = |p: std::path::PathBuf| serde_yaml::from_str::<serde_yaml::Value>(&std::fs::read_to_string(p).unwrap()).unwrap();
        let proxy = tempfile::tempdir().unwrap();

        // Paper 26 reads it from paper-global.yml and has no spigot.yml.
        let new = tempfile::tempdir().unwrap();
        let b = backend(new.path(), "26.4.1");
        configure_backend(&b, proxy.path(), ForwardingMode::Legacy).unwrap();
        assert_eq!(yaml(new.path().join("config/paper-global.yml"))["proxies"]["bungee-cord"]["enabled"].as_bool(), Some(true));
        assert!(!new.path().join("spigot.yml").exists());
        release_backend(&b).unwrap();
        assert_eq!(yaml(new.path().join("config/paper-global.yml"))["proxies"]["bungee-cord"]["enabled"].as_bool(), Some(false));

        // Older Paper keeps it in spigot.yml.
        let old = tempfile::tempdir().unwrap();
        let b = backend(old.path(), "1.21.1");
        configure_backend(&b, proxy.path(), ForwardingMode::Legacy).unwrap();
        assert_eq!(yaml(old.path().join("spigot.yml"))["settings"]["bungeecord"].as_bool(), Some(true));
    }
}
