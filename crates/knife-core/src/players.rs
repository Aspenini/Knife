//! Operators, whitelist and bans, stored in the server's JSON list files.

use crate::download::Http;
use crate::error::{Error, Result};
use crate::store::write_atomic;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ListKind {
    Ops,
    Whitelist,
    BannedPlayers,
    BannedIps,
}

impl ListKind {
    pub fn file(self) -> &'static str {
        match self {
            ListKind::Ops => "ops.json",
            ListKind::Whitelist => "whitelist.json",
            ListKind::BannedPlayers => "banned-players.json",
            ListKind::BannedIps => "banned-ips.json",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ListEntry {
    pub uuid: Option<String>,
    pub name: Option<String>,
    pub ip: Option<String>,
    pub level: Option<u8>,
    pub reason: Option<String>,
    pub created: Option<String>,
    pub expires: Option<String>,
    pub source: Option<String>,
}

fn read_raw(dir: &Path, kind: ListKind) -> Result<Vec<serde_json::Value>> {
    match std::fs::read(dir.join(kind.file())) {
        Ok(b) if b.iter().all(|c| c.is_ascii_whitespace()) => Ok(Vec::new()),
        Ok(b) => Ok(serde_json::from_slice(&b)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn write_raw(dir: &Path, kind: ListKind, items: &[serde_json::Value]) -> Result<()> {
    let text = serde_json::to_string_pretty(items)?;
    write_atomic(&dir.join(kind.file()), text.as_bytes())
}

pub fn read_list(dir: &Path, kind: ListKind) -> Result<Vec<ListEntry>> {
    Ok(read_raw(dir, kind)?
        .into_iter()
        .map(|v| ListEntry {
            uuid: v["uuid"].as_str().map(str::to_string),
            name: v["name"].as_str().map(str::to_string),
            ip: v["ip"].as_str().map(str::to_string),
            level: v["level"].as_u64().map(|l| l as u8),
            reason: v["reason"].as_str().map(str::to_string),
            created: v["created"].as_str().map(str::to_string),
            expires: v["expires"].as_str().map(str::to_string),
            source: v["source"].as_str().map(str::to_string),
        })
        .collect())
}

/// The UUID an offline-mode server assigns to a player name.
pub fn offline_uuid(name: &str) -> Uuid {
    let mut hash: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}").as_bytes()).into();
    hash[6] = (hash[6] & 0x0f) | 0x30;
    hash[8] = (hash[8] & 0x3f) | 0x80;
    Uuid::from_bytes(hash)
}

pub fn valid_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Debug, Clone, Serialize)]
pub struct Profile {
    pub uuid: String,
    pub name: String,
}

/// Resolve a player name to a profile, using Mojang for online-mode servers.
pub async fn resolve(http: &Http, name: &str, online_mode: bool) -> Result<Profile> {
    if !valid_name(name) {
        return Err(Error::validation("Player name", "must be 1-16 letters, numbers or underscores"));
    }
    if !online_mode {
        return Ok(Profile { uuid: offline_uuid(name).hyphenated().to_string(), name: name.to_string() });
    }
    let url = format!("https://api.mojang.com/users/profiles/minecraft/{name}");
    let resp = http.client().get(&url).send().await?;
    if resp.status().as_u16() == 404 || resp.status().as_u16() == 204 {
        return Err(Error::validation("Player", format!("no Minecraft account named {name} exists")));
    }
    let v: serde_json::Value = resp.error_for_status()?.json().await?;
    let id = v["id"].as_str().ok_or_else(|| Error::other("Unexpected response from Mojang"))?;
    let uuid = Uuid::parse_str(id).map_err(|_| Error::other("Unexpected response from Mojang"))?;
    Ok(Profile { uuid: uuid.hyphenated().to_string(), name: v["name"].as_str().unwrap_or(name).to_string() })
}

fn now_stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S %z").to_string()
}

fn matches(v: &serde_json::Value, key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    v["name"].as_str().map(|n| n.to_ascii_lowercase() == k).unwrap_or(false)
        || v["uuid"].as_str().map(|u| u.to_ascii_lowercase() == k).unwrap_or(false)
        || v["ip"].as_str().map(|i| i == key).unwrap_or(false)
}

/// Add (or replace) an entry in a list file. Only used while the server is stopped;
/// running servers are changed through console commands so they stay in sync.
pub fn add(dir: &Path, kind: ListKind, profile: Option<&Profile>, ip: Option<&str>, reason: Option<&str>) -> Result<()> {
    let mut items = read_raw(dir, kind)?;
    let key = profile.map(|p| p.name.clone()).or(ip.map(str::to_string)).ok_or_else(|| Error::validation("entry", "is empty"))?;
    items.retain(|v| !matches(v, &key) && profile.map(|p| !matches(v, &p.uuid)).unwrap_or(true));
    let entry = match (kind, profile, ip) {
        (ListKind::Ops, Some(p), _) => serde_json::json!({ "uuid": p.uuid, "name": p.name, "level": 4, "bypassesPlayerLimit": false }),
        (ListKind::Whitelist, Some(p), _) => serde_json::json!({ "uuid": p.uuid, "name": p.name }),
        (ListKind::BannedPlayers, Some(p), _) => serde_json::json!({
            "uuid": p.uuid, "name": p.name, "created": now_stamp(), "source": "Knife", "expires": "forever",
            "reason": reason.unwrap_or("Banned by an operator.")
        }),
        (ListKind::BannedIps, _, Some(ip)) => {
            if ip.parse::<std::net::IpAddr>().is_err() {
                return Err(Error::validation("IP address", "is not valid"));
            }
            serde_json::json!({ "ip": ip, "created": now_stamp(), "source": "Knife", "expires": "forever",
                "reason": reason.unwrap_or("Banned by an operator.") })
        }
        _ => return Err(Error::validation("entry", "is missing a player or IP")),
    };
    items.push(entry);
    write_raw(dir, kind, &items)
}

pub fn remove(dir: &Path, kind: ListKind, key: &str) -> Result<()> {
    let mut items = read_raw(dir, kind)?;
    let before = items.len();
    items.retain(|v| !matches(v, key));
    if items.len() != before {
        write_raw(dir, kind, &items)?;
    }
    Ok(())
}

/// Console command that performs a list change on a running server.
pub fn command_for(kind: ListKind, add: bool, key: &str, reason: Option<&str>) -> String {
    let reason = reason.map(|r| format!(" {r}")).unwrap_or_default();
    match (kind, add) {
        (ListKind::Ops, true) => format!("op {key}"),
        (ListKind::Ops, false) => format!("deop {key}"),
        (ListKind::Whitelist, true) => format!("whitelist add {key}"),
        (ListKind::Whitelist, false) => format!("whitelist remove {key}"),
        (ListKind::BannedPlayers, true) => format!("ban {key}{reason}"),
        (ListKind::BannedPlayers, false) => format!("pardon {key}"),
        (ListKind::BannedIps, true) => format!("ban-ip {key}{reason}"),
        (ListKind::BannedIps, false) => format!("pardon-ip {key}"),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedUser {
    pub name: String,
    pub uuid: String,
}

/// Players who have joined before, from `usercache.json`.
pub fn known_players(dir: &Path) -> Vec<CachedUser> {
    std::fs::read(dir.join("usercache.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<CachedUser>>(&b).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuid_matches_minecraft() {
        // Known value: offline UUID for "Notch".
        assert_eq!(offline_uuid("Notch").to_string(), "b50ad385-829d-3141-a216-7e7d7539ba7f");
    }

    #[test]
    fn list_editing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ops.json"), r#"[{"uuid":"x","name":"Old","level":2,"bypassesPlayerLimit":false,"extra":"kept"}]"#).unwrap();
        let p = Profile { uuid: offline_uuid("Steve").to_string(), name: "Steve".into() };
        add(dir.path(), ListKind::Ops, Some(&p), None, None).unwrap();
        let ops = read_list(dir.path(), ListKind::Ops).unwrap();
        assert_eq!(ops.len(), 2);
        let raw = std::fs::read_to_string(dir.path().join("ops.json")).unwrap();
        assert!(raw.contains("\"extra\": \"kept\""));
        remove(dir.path(), ListKind::Ops, "steve").unwrap();
        assert_eq!(read_list(dir.path(), ListKind::Ops).unwrap().len(), 1);
        add(dir.path(), ListKind::BannedIps, None, Some("10.0.0.1"), Some("spam")).unwrap();
        assert_eq!(read_list(dir.path(), ListKind::BannedIps).unwrap()[0].reason.as_deref(), Some("spam"));
        assert!(add(dir.path(), ListKind::BannedIps, None, Some("nope"), None).is_err());
        assert_eq!(command_for(ListKind::BannedPlayers, true, "Steve", Some("griefing")), "ban Steve griefing");
        assert!(!valid_name("bad name"));
    }
}
