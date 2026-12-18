//! Typed descriptions of common `server.properties` settings, used to render
//! graphical editors and validate input.

use crate::error::{Error, Result};
use crate::version;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FieldType {
    Bool,
    Int { min: i64, max: i64 },
    Text { max_len: Option<usize> },
    Secret,
    Choice { options: Vec<ChoiceOption>, allow_custom: bool },
}

#[derive(Debug, Clone, Serialize)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub section: &'static str,
    #[serde(flatten)]
    pub ty: FieldType,
    pub default: String,
    /// Shown under the label; only for settings whose effect is not obvious.
    pub help: Option<&'static str>,
}

pub(crate) fn opts(pairs: &[(&str, &str)]) -> Vec<ChoiceOption> {
    pairs.iter().map(|(v, l)| ChoiceOption { value: v.to_string(), label: l.to_string() }).collect()
}

pub(crate) fn f(key: &'static str, label: &'static str, section: &'static str, ty: FieldType, default: &str) -> Field {
    Field { key, label, section, ty, default: default.to_string(), help: None }
}

pub(crate) fn help(mut field: Field, text: &'static str) -> Field {
    field.help = Some(text);
    field
}

pub(crate) fn int(min: i64, max: i64) -> FieldType {
    FieldType::Int { min, max }
}

pub(crate) fn text() -> FieldType {
    FieldType::Text { max_len: None }
}

/// Settings relevant for the given Minecraft version.
pub fn server_properties(mc: &str) -> Vec<Field> {
    let modern_level_types = version::at_least(mc, "1.19");
    let level_types = if modern_level_types {
        opts(&[
            ("minecraft:normal", "Normal"),
            ("minecraft:flat", "Superflat"),
            ("minecraft:large_biomes", "Large biomes"),
            ("minecraft:amplified", "Amplified"),
            ("minecraft:single_biome_surface", "Single biome"),
        ])
    } else {
        opts(&[("default", "Normal"), ("flat", "Superflat"), ("largeBiomes", "Large biomes"), ("amplified", "Amplified")])
    };
    let mut fields = vec![
        // General
        f("motd", "Message of the day", "general", FieldType::Text { max_len: Some(256) }, "A Minecraft Server"),
        f("max-players", "Max players", "general", int(0, 100_000), "20"),
        f(
            "difficulty",
            "Difficulty",
            "general",
            FieldType::Choice {
                options: opts(&[("peaceful", "Peaceful"), ("easy", "Easy"), ("normal", "Normal"), ("hard", "Hard")]),
                allow_custom: false,
            },
            "easy",
        ),
        f(
            "gamemode",
            "Game mode",
            "general",
            FieldType::Choice {
                options: opts(&[
                    ("survival", "Survival"),
                    ("creative", "Creative"),
                    ("adventure", "Adventure"),
                    ("spectator", "Spectator"),
                ]),
                allow_custom: false,
            },
            "survival",
        ),
        help(f("force-gamemode", "Force game mode", "general", FieldType::Bool, "false"), "Players always join in the default game mode."),
        f("pvp", "PvP", "general", FieldType::Bool, "true"),
        f("allow-flight", "Allow flight", "general", FieldType::Bool, "false"),
        help(f("spawn-protection", "Spawn protection radius", "general", int(0, 1000), "16"), "Blocks around spawn only operators can modify. 0 disables it."),
        help(f("player-idle-timeout", "Idle kick (minutes)", "general", int(0, 100_000), "0"), "0 never kicks idle players."),
        f(
            "op-permission-level",
            "Operator permission level",
            "general",
            FieldType::Choice {
                options: opts(&[("1", "1 - Bypass spawn protection"), ("2", "2 - Cheat commands"), ("3", "3 - Moderation"), ("4", "4 - Everything")]),
                allow_custom: false,
            },
            "4",
        ),
        f("enable-command-block", "Command blocks", "general", FieldType::Bool, "false"),
        // World
        // Generation: used once, when a world is first generated. Managed per
        // world in the Worlds view rather than as server settings.
        help(f("level-name", "Active world", "generation", text(), "world"), "The world folder the server loads."),
        help(f("level-seed", "Seed", "generation", text(), ""), "Empty picks a random seed."),
        f("level-type", "World type", "generation", FieldType::Choice { options: level_types, allow_custom: true }, if modern_level_types { "minecraft:normal" } else { "default" }),
        f("generate-structures", "Generate structures", "generation", FieldType::Bool, "true"),
        f("hardcore", "Hardcore", "generation", FieldType::Bool, "false"),
        help(f("generator-settings", "Generator settings", "generation", text(), "{}"), "Advanced: JSON for flat worlds and custom generators."),
        f("allow-nether", "Allow the Nether", "world", FieldType::Bool, "true"),
        f("view-distance", "View distance", "world", int(3, 32), "10"),
        f("max-world-size", "World border radius", "world", int(1, 29_999_984), "29999984"),
        // Players
        help(f("white-list", "Whitelist", "players", FieldType::Bool, "false"), "Only whitelisted players can join."),
        help(f("enforce-whitelist", "Enforce whitelist", "players", FieldType::Bool, "false"), "Kick players who are removed from the whitelist while online."),
        help(f("online-mode", "Verify accounts (online mode)", "players", FieldType::Bool, "true"), "Checks players against Mojang. Turn off only behind a proxy."),
        // Network
        f("server-port", "Port", "network", int(1, 65535), "25565"),
        help(f("server-ip", "Bind address", "network", text(), ""), "Leave empty to listen on all network interfaces."),
        f("enable-status", "Show in server list", "network", FieldType::Bool, "true"),
        f("network-compression-threshold", "Compression threshold", "network", int(-1, 65535), "256"),
        f("rate-limit", "Packet rate limit", "network", int(0, 100_000), "0"),
        f("prevent-proxy-connections", "Block VPN/proxy connections", "network", FieldType::Bool, "false"),
        f("enable-query", "Enable query", "network", FieldType::Bool, "false"),
        f("query.port", "Query port", "network", int(1, 65535), "25565"),
        f("enable-rcon", "Enable RCON", "network", FieldType::Bool, "false"),
        f("rcon.port", "RCON port", "network", int(1, 65535), "25575"),
        f("rcon.password", "RCON password", "network", FieldType::Secret, ""),
        // Resource pack
        f("resource-pack", "Resource pack URL", "resourcePack", text(), ""),
        help(f("resource-pack-sha1", "Resource pack SHA-1", "resourcePack", text(), ""), "Lets clients verify and cache the pack. Knife can compute it for you."),
        f("require-resource-pack", "Require resource pack", "resourcePack", FieldType::Bool, "false"),
        f("resource-pack-prompt", "Prompt message", "resourcePack", text(), ""),
    ];
    if version::at_least(mc, "1.18") {
        let idx = fields.iter().position(|f| f.key == "view-distance").unwrap() + 1;
        fields.insert(idx, f("simulation-distance", "Simulation distance", "world", int(3, 32), "10"));
    }
    if version::at_least(mc, "1.19") {
        fields.push(help(
            f("enforce-secure-profile", "Require chat signing", "players", FieldType::Bool, "true"),
            "Players without Mojang-signed chat keys cannot join.",
        ));
    }
    if !version::at_least(mc, "1.18") {
        for (key, label) in [("spawn-monsters", "Spawn monsters"), ("spawn-animals", "Spawn animals"), ("spawn-npcs", "Spawn villagers")] {
            fields.push(f(key, label, "world", FieldType::Bool, "true"));
        }
    }
    fields
}

/// Keys whose values are credentials and must never be shown in plain text by default.
pub fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("password") || k.contains("secret") || k.ends_with("token")
}

/// Validate a value against its field description. Unknown keys are accepted as-is.
pub fn validate(fields: &[Field], key: &str, value: &str) -> Result<()> {
    if value.contains('\n') || value.contains('\r') {
        return Err(Error::validation(key, "must be a single line"));
    }
    let Some(field) = fields.iter().find(|f| f.key == key) else { return Ok(()) };
    match &field.ty {
        FieldType::Bool => {
            if value != "true" && value != "false" {
                return Err(Error::validation(field.label, "must be true or false"));
            }
        }
        FieldType::Int { min, max } => {
            let n: i64 = value.trim().parse().map_err(|_| Error::validation(field.label, "must be a whole number"))?;
            if n < *min || n > *max {
                return Err(Error::validation(field.label, format!("must be between {min} and {max}")));
            }
        }
        FieldType::Text { max_len: Some(max) } if value.chars().count() > *max => {
            return Err(Error::validation(field.label, format!("must be at most {max} characters")));
        }
        FieldType::Choice { options, allow_custom: false } => {
            // Old servers store difficulty/gamemode as numbers; accept those too.
            let numeric_ok = value.parse::<u8>().map(|n| (n as usize) < options.len()).unwrap_or(false);
            if !numeric_ok && !options.iter().any(|o| o.value == value) {
                return Err(Error::validation(field.label, "is not a valid option"));
            }
        }
        _ => {}
    }
    if key == "level-name" && (value.trim().is_empty() || value.contains("..") || value.contains(['/', '\\', ':'])) {
        return Err(Error::validation(field.label, "must be a plain folder name"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_types() {
        let fields = server_properties("1.21.4");
        assert!(validate(&fields, "max-players", "50").is_ok());
        assert!(validate(&fields, "max-players", "-1").is_err());
        assert!(validate(&fields, "server-port", "abc").is_err());
        assert!(validate(&fields, "pvp", "yes").is_err());
        assert!(validate(&fields, "difficulty", "hard").is_ok());
        assert!(validate(&fields, "difficulty", "2").is_ok());
        assert!(validate(&fields, "difficulty", "insane").is_err());
        assert!(validate(&fields, "level-name", "../evil").is_err());
        assert!(validate(&fields, "unknown-plugin-key", "anything").is_ok());
        assert!(validate(&fields, "motd", "a\nb").is_err());
        assert!(fields.iter().any(|f| f.key == "simulation-distance"));
        assert!(!server_properties("1.16.5").iter().any(|f| f.key == "simulation-distance"));
    }
}
