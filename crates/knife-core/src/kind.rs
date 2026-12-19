use serde::{Deserialize, Serialize};

/// The server software a Knife server runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerKind {
    Vanilla,
    Paper,
    Purpur,
    Spigot,
    Fabric,
    Forge,
    NeoForge,
    /// Pumpkin, a native server written in Rust (no Java).
    Pumpkin,
    Velocity,
    Waterfall,
    BungeeCord,
}

/// What kind of add-on content a server type supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentKind {
    Plugins,
    Mods,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindInfo {
    pub kind: ServerKind,
    pub name: &'static str,
    pub description: &'static str,
    pub proxy: bool,
    pub content: Option<ContentKind>,
    pub has_loader_versions: bool,
    pub legacy: bool,
    /// Runs on Java: memory, JVM and Java runtime settings apply.
    pub java: bool,
    /// Requires accepting the Minecraft EULA in `eula.txt`.
    pub eula: bool,
    /// Knife manages its worlds (Worlds tab: multiple worlds, generation, game rules).
    pub worlds: bool,
    /// Early-stage software that is missing parts of vanilla behaviour.
    pub experimental: bool,
}

impl ServerKind {
    pub const ALL: [ServerKind; 11] = [
        ServerKind::Paper,
        ServerKind::Vanilla,
        ServerKind::Purpur,
        ServerKind::Fabric,
        ServerKind::NeoForge,
        ServerKind::Forge,
        ServerKind::Spigot,
        ServerKind::Pumpkin,
        ServerKind::Velocity,
        ServerKind::Waterfall,
        ServerKind::BungeeCord,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ServerKind::Vanilla => "Vanilla",
            ServerKind::Paper => "Paper",
            ServerKind::Purpur => "Purpur",
            ServerKind::Spigot => "Spigot",
            ServerKind::Fabric => "Fabric",
            ServerKind::Forge => "Forge",
            ServerKind::NeoForge => "NeoForge",
            ServerKind::Pumpkin => "Pumpkin",
            ServerKind::Velocity => "Velocity",
            ServerKind::Waterfall => "Waterfall",
            ServerKind::BungeeCord => "BungeeCord",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ServerKind::Vanilla => "The official server from Mojang",
            ServerKind::Paper => "Fast, plugin-ready server. Recommended",
            ServerKind::Purpur => "Paper with extra gameplay options",
            ServerKind::Spigot => "Classic plugin server, compiled locally",
            ServerKind::Fabric => "Lightweight mod loader",
            ServerKind::Forge => "The original mod loader",
            ServerKind::NeoForge => "Modern fork of Forge",
            ServerKind::Pumpkin => "Fast native server written in Rust. Experimental",
            ServerKind::Velocity => "Modern proxy for server networks",
            ServerKind::Waterfall => "BungeeCord fork (end of life)",
            ServerKind::BungeeCord => "The original proxy",
        }
    }

    pub fn is_proxy(self) -> bool {
        matches!(self, ServerKind::Velocity | ServerKind::Waterfall | ServerKind::BungeeCord)
    }

    pub fn is_bungee_family(self) -> bool {
        matches!(self, ServerKind::Waterfall | ServerKind::BungeeCord)
    }

    /// Bukkit-API servers that read `plugins/`, `spigot.yml` and friends.
    /// Mod loaders (as opposed to plugin servers and vanilla).
    pub fn is_modded(self) -> bool {
        matches!(self, ServerKind::Fabric | ServerKind::Forge | ServerKind::NeoForge)
    }

    pub fn is_bukkit(self) -> bool {
        matches!(self, ServerKind::Paper | ServerKind::Purpur | ServerKind::Spigot)
    }

    pub fn is_paper_family(self) -> bool {
        matches!(self, ServerKind::Paper | ServerKind::Purpur)
    }

    /// Runs on the Java Virtual Machine (everything except Pumpkin).
    pub fn uses_java(self) -> bool {
        !matches!(self, ServerKind::Pumpkin)
    }

    /// Configured through `server.properties` (game servers other than Pumpkin).
    pub fn uses_properties(self) -> bool {
        !self.is_proxy() && self != ServerKind::Pumpkin
    }

    /// Requires the Minecraft EULA to be accepted in `eula.txt` before it starts.
    pub fn needs_eula(self) -> bool {
        self.uses_properties()
    }

    pub fn content(self) -> Option<ContentKind> {
        match self {
            // Pumpkin's plugins (.wasm and native libraries) are added from files:
            // Modrinth and Hangar don't list them.
            ServerKind::Vanilla => None,
            ServerKind::Fabric | ServerKind::Forge | ServerKind::NeoForge => Some(ContentKind::Mods),
            _ => Some(ContentKind::Plugins),
        }
    }

    /// Directory add-ons are installed into, relative to the server root.
    pub fn content_dir(self) -> Option<&'static str> {
        match self.content()? {
            ContentKind::Plugins => Some("plugins"),
            ContentKind::Mods => Some("mods"),
        }
    }

    pub fn has_loader_versions(self) -> bool {
        matches!(self, ServerKind::Fabric | ServerKind::Forge | ServerKind::NeoForge)
    }

    /// Modrinth loader identifiers whose content runs on this server type.
    pub fn modrinth_loaders(self) -> &'static [&'static str] {
        match self {
            ServerKind::Vanilla | ServerKind::Pumpkin => &[],
            ServerKind::Paper => &["paper", "spigot", "bukkit"],
            ServerKind::Purpur => &["purpur", "paper", "spigot", "bukkit"],
            ServerKind::Spigot => &["spigot", "bukkit"],
            ServerKind::Fabric => &["fabric"],
            ServerKind::Forge => &["forge"],
            ServerKind::NeoForge => &["neoforge"],
            ServerKind::Velocity => &["velocity"],
            ServerKind::Waterfall => &["waterfall", "bungeecord"],
            ServerKind::BungeeCord => &["bungeecord"],
        }
    }

    /// Hangar platform identifier, if Hangar hosts content for this type.
    pub fn hangar_platform(self) -> Option<&'static str> {
        match self {
            ServerKind::Paper | ServerKind::Purpur => Some("PAPER"),
            ServerKind::Velocity => Some("VELOCITY"),
            ServerKind::Waterfall => Some("WATERFALL"),
            _ => None,
        }
    }

    /// Console command that shuts the server down gracefully.
    pub fn stop_command(self) -> &'static str {
        match self {
            ServerKind::Velocity => "shutdown",
            ServerKind::Waterfall | ServerKind::BungeeCord => "end",
            _ => "stop",
        }
    }

    pub fn default_port(self) -> u16 {
        if self.is_proxy() {
            25577
        } else {
            25565
        }
    }

    pub fn info(self) -> KindInfo {
        KindInfo {
            kind: self,
            name: self.name(),
            description: self.description(),
            proxy: self.is_proxy(),
            content: self.content(),
            has_loader_versions: self.has_loader_versions(),
            legacy: matches!(self, ServerKind::Waterfall),
            java: self.uses_java(),
            eula: self.needs_eula(),
            worlds: self.uses_properties(),
            experimental: self == ServerKind::Pumpkin,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pumpkin_is_a_native_game_server() {
        let k = ServerKind::Pumpkin;
        assert!(ServerKind::ALL.contains(&k));
        assert_eq!(serde_json::to_string(&k).unwrap(), "\"pumpkin\"");
        assert!(!k.is_proxy() && !k.uses_java() && !k.uses_properties() && !k.needs_eula());
        assert_eq!(k.content(), Some(ContentKind::Plugins));
        assert_eq!(k.content_dir(), Some("plugins"));
        assert_eq!(k.stop_command(), "stop");
        assert_eq!(k.default_port(), 25565);
        let info = k.info();
        assert!(!info.java && !info.eula && !info.worlds && info.experimental);
        assert!(ServerKind::Paper.info().java && ServerKind::Paper.info().eula && ServerKind::Paper.info().worlds);
        assert!(!ServerKind::Velocity.needs_eula() && ServerKind::Velocity.uses_java());
    }
}
