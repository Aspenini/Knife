//! Pumpkin's configuration: a single `pumpkin.toml` in the server folder. Most
//! basic settings sit at the top level and the rest in tables such as
//! `[networking.java]`. Pumpkin fills in missing keys with defaults on start,
//! so Knife only writes the keys it changes and keeps everything else
//! (including comments and formatting) as it is.
//!
//! Settings are exposed under their dotted TOML path, except the Java listen
//! address, which is split into the `server-port` and `server-ip` fields the
//! rest of Knife uses for `server.properties`.

use super::schema::{self, f, help, int, opts, text, Field, FieldType};
use crate::error::{Error, Result};
use crate::store::write_atomic;
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::path::Path;
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

pub const FILE: &str = "pumpkin.toml";
/// Pumpkin keeps player lists (`ops.json`, `whitelist.json`, bans) here.
pub const DATA_DIR: &str = "data";

const ADDRESS: &str = "networking.java.address";
const PORT_KEY: &str = "server-port";
const IP_KEY: &str = "server-ip";
const DEFAULT_PORT: u16 = 25565;

fn choice(pairs: &[(&str, &str)]) -> FieldType {
    FieldType::Choice { options: opts(pairs), allow_custom: false }
}

/// Settings Knife edits graphically, with Pumpkin's defaults.
pub fn fields() -> Vec<Field> {
    vec![
        // General
        f("networking.java.motd", "Message of the day", "general", FieldType::Text { max_len: Some(256) }, "A blazingly fast Pumpkin server!"),
        f("networking.java.max_players", "Max players", "general", int(0, 100_000), "1000"),
        f("default_difficulty", "Difficulty", "general", choice(&[("Peaceful", "Peaceful"), ("Easy", "Easy"), ("Normal", "Normal"), ("Hard", "Hard")]), "Normal"),
        f(
            "default_gamemode",
            "Game mode",
            "general",
            choice(&[("Survival", "Survival"), ("Creative", "Creative"), ("Adventure", "Adventure"), ("Spectator", "Spectator")]),
            "Survival",
        ),
        help(f("force_gamemode", "Force game mode", "general", FieldType::Bool, "false"), "Players always join in the default game mode."),
        f("pvp.enabled", "PvP", "general", FieldType::Bool, "true"),
        f("allow_flight", "Allow flight", "general", FieldType::Bool, "false"),
        help(f("spawn_protection", "Spawn protection radius", "general", int(0, 1000), "16"), "Blocks around spawn only operators can modify. 0 disables it."),
        // World
        help(f("default_level_name", "World folder", "world", text(), "world"), "The world the server loads. A missing folder is generated on start."),
        help(f("seed", "Seed", "world", text(), ""), "Used when a new world is generated. Pumpkin writes a random one on first start."),
        f("hardcore", "Hardcore", "world", FieldType::Bool, "false"),
        f("allow_nether", "Nether", "world", FieldType::Bool, "true"),
        f("allow_end", "The End", "world", FieldType::Bool, "true"),
        f("networking.java.view_distance", "View distance", "world", int(2, 64), "16"),
        f("networking.java.simulation_distance", "Simulation distance", "world", int(2, 64), "16"),
        // Players
        help(f("networking.java.online_mode", "Online mode", "players", FieldType::Bool, "true"), "Verify players with Mojang. Disable only behind a proxy."),
        f("white_list", "Whitelist", "players", FieldType::Bool, "false"),
        help(f("enforce_whitelist", "Enforce whitelist", "players", FieldType::Bool, "false"), "Kick players who are not whitelisted when the list changes."),
        help(f("op_permission_level", "Operator level", "players", int(0, 4), "4"), "Permission level the op command grants."),
        // Network
        f(PORT_KEY, "Port", "network", int(1, 65535), "25565"),
        help(f(IP_KEY, "Bind address", "network", text(), ""), "An IP address of this computer. Leave empty to listen on all network interfaces."),
        help(f("networking.bedrock.enabled", "Bedrock Edition", "network", FieldType::Bool, "true"), "Also let Bedrock Edition players join (UDP port 19132). Knife turns this off for new servers."),
        f("networking.java.encryption", "Encryption", "network", FieldType::Bool, "true"),
        help(f("telemetry.enabled", "Anonymous telemetry", "network", FieldType::Bool, "true"), "Send anonymous usage statistics to the Pumpkin developers. Knife turns this off for new servers."),
        help(f("update_checker.enabled", "Check for Pumpkin updates", "network", FieldType::Bool, "true"), "Ask GitHub for new Pumpkin releases and tell operators when one is out."),
        // Resource pack
        f("resource_pack.java.enabled", "Send resource pack", "resourcePack", FieldType::Bool, "false"),
        f("resource_pack.java.url", "Resource pack URL", "resourcePack", text(), ""),
        help(f("resource_pack.java.sha1", "Resource pack SHA-1", "resourcePack", text(), ""), "Lets clients verify and cache the pack. Knife can compute it for you."),
        f("resource_pack.java.force", "Require resource pack", "resourcePack", FieldType::Bool, "false"),
        f("resource_pack.java.prompt_message", "Prompt message", "resourcePack", text(), ""),
    ]
}

pub fn read(dir: &Path) -> Result<Option<DocumentMut>> {
    match std::fs::read(dir.join(FILE)) {
        Ok(bytes) => String::from_utf8_lossy(&bytes)
            .parse::<DocumentMut>()
            .map(Some)
            .map_err(|e| Error::other(format!("{FILE} is not valid TOML: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn write(dir: &Path, doc: &DocumentMut) -> Result<()> {
    write_atomic(&dir.join(FILE), doc.to_string().as_bytes())
}

fn lookup<'a>(doc: &'a DocumentMut, path: &str) -> Option<&'a Item> {
    let mut item = doc.as_item();
    for seg in path.split('.') {
        item = item.get(seg)?;
    }
    Some(item)
}

fn get(doc: &DocumentMut, path: &str) -> Option<String> {
    Some(match lookup(doc, path)?.as_value()? {
        Value::String(s) => s.value().clone(),
        Value::Integer(i) => i.value().to_string(),
        Value::Float(x) => x.value().to_string(),
        Value::Boolean(b) => b.value().to_string(),
        _ => return None,
    })
}

fn set(doc: &mut DocumentMut, path: &str, value: Value) {
    let (parents, last) = path.rsplit_once('.').map(|(p, l)| (Some(p), l)).unwrap_or((None, path));
    let mut table: &mut dyn TableLike = doc.as_table_mut();
    for seg in parents.into_iter().flat_map(|p| p.split('.')) {
        if !table.get(seg).is_some_and(Item::is_table_like) {
            let mut t = Table::new();
            t.set_implicit(true);
            table.insert(seg, Item::Table(t));
        }
        table = table.get_mut(seg).and_then(Item::as_table_like_mut).expect("just inserted a table");
    }
    match table.get_mut(last).and_then(Item::as_value_mut) {
        // Keep the existing key's comments and spacing.
        Some(old) => {
            let decor = old.decor().clone();
            *old = value;
            *old.decor_mut() = decor;
        }
        None => {
            table.insert(last, Item::Value(value));
        }
    }
}

/// `host:port` or `[v6]:port`.
fn split_address(addr: &str) -> Option<(String, u16)> {
    let (host, port) = addr.trim().rsplit_once(':')?;
    Some((host.trim_start_matches('[').trim_end_matches(']').to_string(), port.parse().ok()?))
}

fn join_address(host: &str, port: u16) -> String {
    let host = if host.trim().is_empty() { "0.0.0.0" } else { host.trim() };
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn address(doc: &DocumentMut) -> (String, u16) {
    get(doc, ADDRESS).and_then(|a| split_address(&a)).unwrap_or_else(|| ("0.0.0.0".into(), DEFAULT_PORT))
}

/// Current values of every field Knife shows. The bool says whether the file exists.
pub fn values(dir: &Path) -> Result<(bool, BTreeMap<String, String>)> {
    let Some(doc) = read(dir)? else { return Ok((false, BTreeMap::new())) };
    let mut out = BTreeMap::new();
    for field in fields() {
        if let Some(v) = get(&doc, field.key) {
            out.insert(field.key.to_string(), v);
        }
    }
    if lookup(&doc, ADDRESS).is_some() {
        let (host, port) = address(&doc);
        out.insert(PORT_KEY.into(), port.to_string());
        out.insert(IP_KEY.into(), if host == "0.0.0.0" || host == "::" { String::new() } else { host });
    }
    Ok((true, out))
}

fn validate(fields: &[Field], key: &str, value: &str) -> Result<()> {
    let field = fields.iter().find(|f| f.key == key).ok_or_else(|| Error::validation(key, "is not a setting Knife can change; edit pumpkin.toml in Files instead"))?;
    schema::validate(fields, key, value)?;
    match &field.ty {
        // schema::validate also accepts numeric choices for old server.properties files.
        FieldType::Choice { options, .. } if !options.iter().any(|o| o.value == value) => Err(Error::validation(field.label, "is not a valid option")),
        _ if key == "default_level_name" && (value.trim().is_empty() || value.contains("..") || value.contains(['/', '\\', ':'])) => {
            Err(Error::validation(field.label, "must be a plain folder name"))
        }
        _ if key == IP_KEY && !value.trim().is_empty() && value.trim().parse::<IpAddr>().is_err() => Err(Error::validation(field.label, "must be an IP address such as 192.168.1.20")),
        _ => Ok(()),
    }
}

/// Validate and apply changes, then return the new values. Nothing is written
/// if any value is invalid.
pub fn update(dir: &Path, changes: &HashMap<String, String>) -> Result<BTreeMap<String, String>> {
    let fields = fields();
    for (k, v) in changes {
        validate(&fields, k, v)?;
    }
    let mut doc = read(dir)?.unwrap_or_default();
    let (mut host, mut port) = address(&doc);
    let mut address_changed = false;
    for (k, v) in changes {
        match k.as_str() {
            PORT_KEY => {
                port = v.trim().parse().expect("validated");
                address_changed = true;
            }
            IP_KEY => {
                host = v.trim().to_string();
                address_changed = true;
            }
            _ => {
                let ty = &fields.iter().find(|f| f.key == k).expect("validated").ty;
                let value = match ty {
                    FieldType::Bool => Value::from(v == "true"),
                    FieldType::Int { .. } => Value::from(v.trim().parse::<i64>().expect("validated")),
                    _ => Value::from(v.as_str()),
                };
                set(&mut doc, k, value);
            }
        }
    }
    if address_changed {
        set(&mut doc, ADDRESS, Value::from(join_address(&host, port)));
    }
    write(dir, &doc)?;
    Ok(values(dir)?.1)
}

/// Settings for a new server: its port and name, and no Bedrock listener or
/// telemetry unless the user turns them on. Pumpkin adds the remaining keys
/// with their defaults when it first starts.
pub fn initialize(dir: &Path, port: u16, motd: &str) -> Result<()> {
    let mut doc = read(dir)?.unwrap_or_default();
    let host = lookup(&doc, ADDRESS).map(|_| address(&doc).0).unwrap_or_default();
    set(&mut doc, ADDRESS, Value::from(join_address(&host, port)));
    if lookup(&doc, "networking.java.motd").is_none() {
        set(&mut doc, "networking.java.motd", Value::from(motd));
    }
    if lookup(&doc, "networking.java.max_players").is_none() {
        set(&mut doc, "networking.java.max_players", Value::from(20));
    }
    if lookup(&doc, "networking.bedrock.enabled").is_none() {
        set(&mut doc, "networking.bedrock.enabled", Value::from(false));
    }
    if lookup(&doc, "telemetry.enabled").is_none() {
        set(&mut doc, "telemetry.enabled", Value::from(false));
    }
    write(dir, &doc)
}

pub fn set_port(dir: &Path, port: u16) -> Result<()> {
    update(dir, &HashMap::from([(PORT_KEY.to_string(), port.to_string())])).map(|_| ())
}

/// Point Pumpkin at a server icon in the server folder, or back to its own.
pub fn set_favicon(dir: &Path, file: Option<&str>) -> Result<()> {
    let mut doc = read(dir)?.unwrap_or_default();
    match file {
        Some(f) => {
            set(&mut doc, "favicon_path", Value::from(f));
            set(&mut doc, "use_favicon", Value::from(true));
        }
        None => {
            doc.as_table_mut().remove("favicon_path");
        }
    }
    write(dir, &doc)
}

/// How a Pumpkin backend accepts players from a proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyForwarding<'a> {
    /// Velocity modern forwarding with the proxy's secret.
    Velocity(&'a str),
    /// BungeeCord (legacy) IP forwarding.
    BungeeCord,
    /// Behind a proxy without forwarding.
    None,
}

/// Put a backend behind a proxy on this computer: bind to 127.0.0.1, leave
/// authentication to the proxy and accept its forwarding.
pub fn join_network(dir: &Path, forwarding: ProxyForwarding) -> Result<()> {
    let mut doc = read(dir)?.unwrap_or_default();
    let port = address(&doc).1;
    set(&mut doc, ADDRESS, Value::from(join_address("127.0.0.1", port)));
    set(&mut doc, "networking.java.online_mode", Value::from(false));
    set(&mut doc, "networking.proxy.enabled", Value::from(forwarding != ProxyForwarding::None));
    set(&mut doc, "networking.proxy.velocity.enabled", Value::from(matches!(forwarding, ProxyForwarding::Velocity(_))));
    if let ProxyForwarding::Velocity(secret) = forwarding {
        set(&mut doc, "networking.proxy.velocity.secret", Value::from(secret));
    }
    set(&mut doc, "networking.proxy.bungeecord.enabled", Value::from(forwarding == ProxyForwarding::BungeeCord));
    write(dir, &doc)
}

/// Undo [`join_network`] for a server that runs on its own again.
pub fn leave_network(dir: &Path) -> Result<()> {
    let Some(mut doc) = read(dir)? else { return Ok(()) };
    let (host, port) = address(&doc);
    if host == "127.0.0.1" {
        set(&mut doc, ADDRESS, Value::from(join_address("", port)));
    }
    set(&mut doc, "networking.java.online_mode", Value::from(true));
    for key in ["networking.proxy.enabled", "networking.proxy.velocity.enabled", "networking.proxy.bungeecord.enabled"] {
        if lookup(&doc, key).is_some() {
            set(&mut doc, key, Value::from(false));
        }
    }
    write(dir, &doc)
}

fn read_or_empty(dir: &Path) -> DocumentMut {
    read(dir).ok().flatten().unwrap_or_default()
}

pub fn port(dir: &Path) -> u16 {
    address(&read_or_empty(dir)).1
}

/// The address the server binds to, if it is a specific one.
pub fn bind_ip(dir: &Path) -> Option<String> {
    Some(address(&read_or_empty(dir)).0).filter(|h| h != "0.0.0.0" && h != "::" && !h.is_empty())
}

pub fn max_players(dir: &Path) -> Option<u32> {
    get(&read_or_empty(dir), "networking.java.max_players")?.parse().ok()
}

pub fn online_mode(dir: &Path) -> bool {
    get(&read_or_empty(dir), "networking.java.online_mode").map(|v| v != "false").unwrap_or(true)
}

pub fn whitelist_enabled(dir: &Path) -> bool {
    get(&read_or_empty(dir), "white_list").is_some_and(|v| v == "true")
}

pub fn level_name(dir: &Path) -> String {
    get(&read_or_empty(dir), "default_level_name").filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "world".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Pumpkin settings\nseed = \"42\"\ndefault_gamemode = \"Survival\"\nwhite_list = false\n\n[networking.java]\naddress = \"0.0.0.0:25565\" # listen\nmax_players = 1000\nmotd = \"A blazingly fast Pumpkin server!\"\n\n[unknown_plugin]\nkept = 1\n";

    #[test]
    fn reads_and_updates_preserving_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(values(dir.path()).unwrap(), (false, BTreeMap::new()));
        std::fs::write(dir.path().join(FILE), SAMPLE).unwrap();
        let (exists, v) = values(dir.path()).unwrap();
        assert!(exists);
        assert_eq!(v["server-port"], "25565");
        assert_eq!(v["server-ip"], "");
        assert_eq!(v["networking.java.max_players"], "1000");
        assert_eq!(v["seed"], "42");

        for bad in [("networking.java.max_players", "lots"), ("default_gamemode", "1"), ("default_gamemode", "survival"), ("server-ip", "example.com"), ("default_level_name", "../x"), ("some.other.key", "1")] {
            let changes = HashMap::from([(bad.0.to_string(), bad.1.to_string())]);
            assert!(update(dir.path(), &changes).is_err(), "{bad:?} should be rejected");
        }
        assert_eq!(std::fs::read_to_string(dir.path().join(FILE)).unwrap(), SAMPLE);

        let changes = HashMap::from([
            ("server-port".to_string(), "25570".to_string()),
            ("server-ip".to_string(), "127.0.0.1".to_string()),
            ("networking.java.max_players".to_string(), "8".to_string()),
            ("default_gamemode".to_string(), "Creative".to_string()),
            ("white_list".to_string(), "true".to_string()),
            ("pvp.enabled".to_string(), "false".to_string()),
        ]);
        let v = update(dir.path(), &changes).unwrap();
        assert_eq!(v["server-port"], "25570");
        assert_eq!(v["server-ip"], "127.0.0.1");
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(text.starts_with("# Pumpkin settings\n"), "{text}");
        assert!(text.contains("address = \"127.0.0.1:25570\" # listen"), "{text}");
        assert!(text.contains("max_players = 8\n"), "{text}");
        assert!(text.contains("default_gamemode = \"Creative\""), "{text}");
        assert!(text.contains("[unknown_plugin]\nkept = 1"), "{text}");
        assert!(text.contains("[pvp]\nenabled = false"), "{text}");
        text.parse::<DocumentMut>().unwrap();

        assert_eq!(port(dir.path()), 25570);
        assert_eq!(bind_ip(dir.path()).as_deref(), Some("127.0.0.1"));
        assert_eq!(max_players(dir.path()), Some(8));
        assert!(whitelist_enabled(dir.path()));
        assert!(online_mode(dir.path()));
        assert_eq!(level_name(dir.path()), "world");
    }

    #[test]
    fn initialize_new_server() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(port(dir.path()), 25565);
        initialize(dir.path(), 25601, "My server").unwrap();
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        let doc: toml::Table = toml::from_str(&text).unwrap();
        assert_eq!(doc["networking"]["java"]["address"].as_str(), Some("0.0.0.0:25601"));
        assert_eq!(doc["networking"]["java"]["motd"].as_str(), Some("My server"));
        assert_eq!(doc["networking"]["java"]["max_players"].as_integer(), Some(20));
        assert_eq!(doc["networking"]["bedrock"]["enabled"].as_bool(), Some(false));
        assert_eq!(doc["telemetry"]["enabled"].as_bool(), Some(false));
        assert!(!text.contains("[networking]\n"), "intermediate tables stay implicit: {text}");

        set_port(dir.path(), 25602).unwrap();
        assert_eq!(port(dir.path()), 25602);
        set_favicon(dir.path(), Some("server-icon.png")).unwrap();
        assert!(std::fs::read_to_string(dir.path().join(FILE)).unwrap().contains("favicon_path = \"server-icon.png\""));
        set_favicon(dir.path(), None).unwrap();
        assert!(!std::fs::read_to_string(dir.path().join(FILE)).unwrap().contains("favicon_path"));
        // A second initialize (reinstall) keeps the user's choices.
        update(dir.path(), &HashMap::from([("telemetry.enabled".to_string(), "true".to_string())])).unwrap();
        initialize(dir.path(), 25602, "Other").unwrap();
        let (_, v) = values(dir.path()).unwrap();
        assert_eq!(v["telemetry.enabled"], "true");
        assert_eq!(v["networking.java.motd"], "My server");
    }

    #[test]
    fn proxy_backend() {
        let dir = tempfile::tempdir().unwrap();
        initialize(dir.path(), 25570, "Lobby").unwrap();
        join_network(dir.path(), ProxyForwarding::Velocity("s3cret")).unwrap();
        let doc: toml::Table = toml::from_str(&std::fs::read_to_string(dir.path().join(FILE)).unwrap()).unwrap();
        let net = &doc["networking"];
        assert_eq!(net["java"]["address"].as_str(), Some("127.0.0.1:25570"));
        assert_eq!(net["java"]["online_mode"].as_bool(), Some(false));
        assert_eq!(net["proxy"]["enabled"].as_bool(), Some(true));
        assert_eq!(net["proxy"]["velocity"]["enabled"].as_bool(), Some(true));
        assert_eq!(net["proxy"]["velocity"]["secret"].as_str(), Some("s3cret"));
        assert_eq!(net["proxy"]["bungeecord"]["enabled"].as_bool(), Some(false));
        leave_network(dir.path()).unwrap();
        let doc: toml::Table = toml::from_str(&std::fs::read_to_string(dir.path().join(FILE)).unwrap()).unwrap();
        let net = &doc["networking"];
        assert_eq!(net["java"]["address"].as_str(), Some("0.0.0.0:25570"));
        assert_eq!(net["java"]["online_mode"].as_bool(), Some(true));
        assert_eq!(net["proxy"]["enabled"].as_bool(), Some(false));
        assert_eq!(net["proxy"]["velocity"]["enabled"].as_bool(), Some(false));
    }

    #[test]
    fn ipv6_addresses() {
        assert_eq!(split_address("[::1]:25565"), Some(("::1".into(), 25565)));
        assert_eq!(join_address("::1", 1), "[::1]:1");
        assert_eq!(join_address("", 2), "0.0.0.0:2");
    }
}
