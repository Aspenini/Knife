//! World management on [`Knife`]: listing, creating, switching, renaming,
//! deleting and importing worlds, and per-world game rules.

use crate::config::{self, gamerules, schema};
use crate::error::{Error, Result};
use crate::instance::Status;
use crate::manager::{GameRuleItem, GameRulesView, Knife};
use crate::model::*;
use crate::worlds::{self, Generation, PendingWorld, WorldInfo};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldsView {
    pub worlds: Vec<WorldInfo>,
    /// `level-name`: the world the server loads.
    pub active: String,
    /// The server is running (or starting or stopping).
    pub running: bool,
    /// World types this version offers, for new worlds.
    pub level_types: Vec<schema::ChoiceOption>,
    /// Defaults for a new world on this version.
    pub defaults: Generation,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorld {
    pub name: String,
    pub generation: Generation,
    /// Make it the active world (requires the server to be stopped).
    #[serde(default)]
    pub activate: bool,
}

fn validate_generation(g: &Generation) -> Result<()> {
    for (field, v) in [("Seed", &g.seed), ("World type", &g.level_type), ("Generator settings", &g.generator_settings)] {
        if v.contains(['\n', '\r']) {
            return Err(Error::validation(field, "must be a single line"));
        }
    }
    if g.seed.len() > 128 {
        return Err(Error::validation("Seed", "is too long"));
    }
    if g.level_type.trim().is_empty() {
        return Err(Error::validation("World type", "is required"));
    }
    let gs = g.generator_settings.trim();
    if !gs.is_empty() && gs.starts_with(['{', '[']) && serde_json::from_str::<serde_json::Value>(gs).is_err() {
        return Err(Error::validation("Generator settings", "is not valid JSON"));
    }
    Ok(())
}

impl Knife {
    fn require_game_server(&self, id: ServerId) -> Result<ServerConfig> {
        let cfg = self.server(id)?;
        if cfg.kind.is_proxy() {
            return Err(Error::Unsupported("Proxies have no worlds".into()));
        }
        if !cfg.kind.uses_properties() {
            return Err(Error::Unsupported(format!("Knife does not manage {} worlds yet. Choose the world folder and seed in Settings, then World.", cfg.kind.name())));
        }
        Ok(cfg)
    }

    fn active_world_name(cfg: &ServerConfig) -> String {
        config::read_properties(&cfg.path).ok().and_then(|p| p.get("level-name").map(str::to_string)).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "world".into())
    }

    /// The generation settings `server.properties` currently holds.
    fn properties_generation(cfg: &ServerConfig) -> Generation {
        let defaults = Self::default_generation(cfg);
        let Ok(p) = config::read_properties(&cfg.path) else { return defaults };
        Generation {
            seed: p.get("level-seed").unwrap_or("").to_string(),
            level_type: p.get("level-type").filter(|s| !s.is_empty()).map(|s| s.replace("\\:", ":")).unwrap_or(defaults.level_type),
            structures: p.get("generate-structures").map(|v| v != "false").unwrap_or(true),
            hardcore: p.get("hardcore").map(|v| v == "true").unwrap_or(false),
            generator_settings: p.get("generator-settings").filter(|s| *s != "{}").unwrap_or("").to_string(),
        }
    }

    fn default_generation(cfg: &ServerConfig) -> Generation {
        let level_type = schema::server_properties(&cfg.version).into_iter().find(|f| f.key == "level-type").map(|f| f.default).unwrap_or_else(|| "minecraft:normal".into());
        Generation { seed: String::new(), level_type, structures: true, hardcore: false, generator_settings: String::new() }
    }

    fn list_worlds(&self, cfg: &ServerConfig) -> Vec<WorldInfo> {
        worlds::list(&cfg.path, &cfg.version, &Self::active_world_name(cfg), &cfg.pending_worlds, Self::properties_generation(cfg))
    }

    /// Resolve a world name from the frontend to its folder, refusing anything
    /// that is not a world of this server.
    fn world_path(&self, cfg: &ServerConfig, name: &str) -> Result<(WorldInfo, PathBuf)> {
        if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
            return Err(Error::validation("World", "is not a valid world name"));
        }
        let w = self.list_worlds(cfg).into_iter().find(|w| w.name == name).ok_or_else(|| Error::other(format!("There is no world named {name}")))?;
        Ok((w, cfg.path.join(name)))
    }

    pub fn worlds(&self, id: ServerId) -> Result<WorldsView> {
        let cfg = self.require_game_server(id)?;
        // Forget pending entries for worlds the server has since generated.
        if cfg.pending_worlds.iter().any(|p| cfg.path.join(&p.name).join("level.dat").is_file()) {
            let _ = self.modify(id, |c| {
                let path = c.path.clone();
                c.pending_worlds.retain(|p| !path.join(&p.name).join("level.dat").is_file());
                Ok(())
            });
        }
        let cfg = self.server(id)?;
        let level_types = schema::server_properties(&cfg.version)
            .into_iter()
            .find(|f| f.key == "level-type")
            .and_then(|f| match f.ty {
                schema::FieldType::Choice { options, .. } => Some(options),
                _ => None,
            })
            .unwrap_or_default();
        Ok(WorldsView {
            worlds: self.list_worlds(&cfg),
            active: Self::active_world_name(&cfg),
            running: self.instance(id).status().is_active(),
            level_types,
            defaults: Self::default_generation(&cfg),
        })
    }

    /// Add a world. It is generated the first time the server loads it.
    pub fn create_world(&self, id: ServerId, req: CreateWorld) -> Result<WorldsView> {
        let cfg = self.require_game_server(id)?;
        let name = worlds::validate_name(&req.name)?;
        validate_generation(&req.generation)?;
        if cfg.path.join(&name).exists() || cfg.pending_worlds.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
            return Err(Error::validation("Name", format!("a world named {name} already exists")));
        }
        if req.activate {
            self.ensure_stopped(id)?;
        }
        let mut generation = req.generation.clone();
        generation.seed = generation.seed.trim().to_string();
        self.modify(id, |c| {
            c.pending_worlds.push(PendingWorld { name: name.clone(), generation, created_at: chrono::Utc::now() });
            Ok(())
        })?;
        if req.activate {
            self.set_active_world(id, &name)?;
        }
        self.worlds(id)
    }

    /// Change the generation settings of a world that has not been generated yet.
    pub fn update_pending_world(&self, id: ServerId, name: &str, generation: Generation) -> Result<WorldsView> {
        let cfg = self.require_game_server(id)?;
        validate_generation(&generation)?;
        if cfg.path.join(name).join("level.dat").is_file() {
            return Err(Error::other("This world has already been generated; its generation settings can no longer change."));
        }
        let active = Self::active_world_name(&cfg) == name;
        self.modify(id, |c| {
            match c.pending_worlds.iter_mut().find(|p| p.name == name) {
                Some(p) => p.generation = generation.clone(),
                None if active => c.pending_worlds.push(PendingWorld { name: name.to_string(), generation: generation.clone(), created_at: chrono::Utc::now() }),
                None => return Err(Error::other(format!("There is no world named {name}"))),
            }
            Ok(())
        })?;
        if active {
            self.apply_pending_generation(&self.server(id)?)?;
        }
        self.worlds(id)
    }

    /// Make `name` the world the server loads. The server must be stopped.
    pub fn set_active_world(&self, id: ServerId, name: &str) -> Result<WorldsView> {
        let cfg = self.require_game_server(id)?;
        self.ensure_stopped(id)?;
        let (world, _) = self.world_path(&cfg, name)?;
        let mut props = config::read_properties(&cfg.path)?;
        props.set("level-name", name);
        if world.generated {
            // Keep the server's hardcore flag in line with the world's.
            if let Some(g) = &world.generation {
                props.set("hardcore", &g.hardcore.to_string());
            }
        }
        config::write_properties(&cfg.path, &props)?;
        if !world.generated {
            self.apply_pending_generation(&self.server(id)?)?;
        }
        self.worlds(id)
    }

    /// Before a start: if the active world has not been generated and Knife has
    /// generation settings for it, put them into `server.properties`.
    pub(crate) fn apply_pending_generation(&self, cfg: &ServerConfig) -> Result<()> {
        if !cfg.kind.uses_properties() {
            return Ok(());
        }
        let active = Self::active_world_name(cfg);
        if cfg.path.join(&active).join("level.dat").is_file() {
            return Ok(());
        }
        let Some(p) = cfg.pending_worlds.iter().find(|p| p.name == active) else { return Ok(()) };
        let mut props = config::read_properties(&cfg.path)?;
        for (k, v) in worlds::generation_properties(&p.generation) {
            props.set(k, &v);
        }
        config::write_properties(&cfg.path, &props)
    }

    pub fn rename_world(&self, id: ServerId, name: &str, new_name: &str) -> Result<WorldsView> {
        let cfg = self.require_game_server(id)?;
        self.ensure_stopped(id)?;
        let (world, _) = self.world_path(&cfg, name)?;
        let new_name = worlds::validate_name(new_name)?;
        if new_name == name {
            return self.worlds(id);
        }
        if cfg.path.join(&new_name).exists() || cfg.pending_worlds.iter().any(|p| p.name.eq_ignore_ascii_case(&new_name) && p.name != name) {
            return Err(Error::validation("Name", format!("a world named {new_name} already exists")));
        }
        // Move the main folder and Bukkit's dimension folders together.
        let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
        for folder in &world.folders {
            let from = cfg.path.join(folder);
            if !from.exists() {
                continue;
            }
            let to = cfg.path.join(format!("{new_name}{}", &folder[name.len()..]));
            if let Err(e) = std::fs::rename(&from, &to) {
                for (a, b) in done.iter().rev() {
                    let _ = std::fs::rename(b, a);
                }
                return Err(Error::other(format!("Could not rename {folder} (is it open in another program?): {e}")));
            }
            done.push((from, to));
        }
        self.modify(id, |c| {
            if let Some(p) = c.pending_worlds.iter_mut().find(|p| p.name == name) {
                p.name = new_name.clone();
            }
            Ok(())
        })?;
        if world.active {
            let mut props = config::read_properties(&cfg.path)?;
            props.set("level-name", &new_name);
            config::write_properties(&cfg.path, &props)?;
        }
        self.worlds(id)
    }

    /// Move a world's folders to the trash. Deleting the active world makes the
    /// server generate a new one with the current settings on its next start.
    pub fn delete_world(&self, id: ServerId, name: &str) -> Result<WorldsView> {
        let cfg = self.require_game_server(id)?;
        self.ensure_stopped(id)?;
        let (world, _) = self.world_path(&cfg, name)?;
        for folder in &world.folders {
            let p = cfg.path.join(folder);
            if p.exists() {
                trash::delete(&p).map_err(|e| Error::other(format!("Could not move {folder} to the trash: {e}")))?;
            }
        }
        self.modify(id, |c| {
            c.pending_worlds.retain(|p| p.name != name);
            Ok(())
        })?;
        self.worlds(id)
    }

    /// Copy a world folder (or extract a `.zip`) into the server as a new world.
    pub fn import_world(self: &Arc<Self>, id: ServerId, source: PathBuf, name: Option<String>) -> Result<Uuid> {
        let cfg = self.require_game_server(id)?;
        let fallback = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "imported".into());
        let name = worlds::validate_name(name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&fallback))?;
        let dest = cfg.path.join(&name);
        if dest.exists() || cfg.pending_worlds.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
            return Err(Error::validation("Name", format!("a world named {name} already exists")));
        }
        if !source.exists() {
            return Err(Error::validation("Source", "does not exist"));
        }
        let task = self.tasks.create(format!("Importing world {name}"), Some(id));
        let task_id = task.id;
        tokio::spawn(async move {
            task.stage("Copying world");
            let t = task.clone();
            let r = tokio::task::spawn_blocking(move || worlds::import(&source, &dest, &t)).await.map_err(|e| Error::other(e.to_string())).and_then(|r| r);
            task.finish(&r.map(|_| ()));
        });
        Ok(task_id)
    }

    /// Game rules of a world (the active one when `world` is `None`).
    pub fn world_game_rules(&self, id: ServerId, world: Option<&str>) -> Result<GameRulesView> {
        let cfg = self.server(id)?;
        let active = Self::active_world_name(&cfg);
        let name = world.unwrap_or(&active).to_string();
        let dir = if world.is_some() { self.world_path(&cfg, &name)?.1 } else { cfg.path.join(&name) };
        // Commands only reach the world that is loaded.
        let running = name == active && self.instance(id).status() == Status::Running;
        let rules = gamerules::read(&dir)?;
        Ok(GameRulesView {
            available: rules.as_ref().map(|r| !r.is_empty()).unwrap_or(false),
            running,
            world: name,
            rules: rules
                .unwrap_or_default()
                .into_iter()
                .map(|r| GameRuleItem { label: gamerules::label(&r.name), name: r.name, value: r.value, boolean: r.boolean })
                .collect(),
        })
    }

    /// Change a world's game rules: by command if it is the loaded world of a
    /// running server, otherwise in its files.
    pub fn set_world_game_rules(&self, id: ServerId, world: Option<&str>, changes: HashMap<String, String>) -> Result<()> {
        let cfg = self.server(id)?;
        let active = Self::active_world_name(&cfg);
        match world {
            Some(w) if w != active => {
                let (_, dir) = self.world_path(&cfg, w)?;
                for (k, v) in &changes {
                    if !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':' || c == '.') || v.contains(char::is_whitespace) || v.is_empty() {
                        return Err(Error::validation(k, "has an invalid value"));
                    }
                }
                gamerules::write(&dir, &changes)
            }
            _ => self.set_game_rules(id, changes),
        }
    }
}

/// Used by tests and the backup code: the active world's folder name.
pub fn active_world(server_dir: &Path) -> String {
    if server_dir.join(config::pumpkin::FILE).is_file() && !server_dir.join(config::SERVER_PROPERTIES).is_file() {
        return config::pumpkin::level_name(server_dir);
    }
    config::read_properties(server_dir).ok().and_then(|p| p.get("level-name").map(str::to_string)).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "world".into())
}
