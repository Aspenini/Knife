//! Worlds of a server. A server can hold any number of world folders; the one
//! named by `level-name` in `server.properties` is the one it loads.
//!
//! A world has two kinds of settings:
//! - **generation settings** (seed, world type, structures, hardcore, generator
//!   settings), used once when the world is first generated and fixed after
//!   that. Knife reads them back from the world's files.
//! - **live settings** (game rules), which can change at any time.
//!
//! Layouts handled:
//! - 26.1 and later: `level.dat` plus `data/minecraft/world_gen_settings.dat`
//!   (Vanilla) or `dimensions/minecraft/overworld/data/minecraft/world_gen_settings.dat`
//!   (Paper); dimensions live in `dimensions/<ns>/<name>/`.
//! - 1.16 to 1.21: everything in `level.dat` under `Data.WorldGenSettings`.
//! - Before 1.16: `Data.RandomSeed` and `Data.generatorName`.
//! - Bukkit servers before 26.1 keep the Nether and End in sibling folders
//!   (`world_nether`, `world_the_end`); those count as part of `world`.

use crate::error::{Error, Result};
use crate::modpack::safe_relative;
use crate::tasks::TaskHandle;
use chrono::{DateTime, TimeZone, Utc};
use fastnbt::Value;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Sibling folders Bukkit servers use for a world's other dimensions.
pub const BUKKIT_DIMENSION_SUFFIXES: [&str; 2] = ["_nether", "_the_end"];

/// Settings used when a world is generated.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Generation {
    /// Empty for a random seed.
    pub seed: String,
    /// `level-type` value, e.g. `minecraft:normal` (or `default` before 1.19).
    pub level_type: String,
    pub structures: bool,
    pub hardcore: bool,
    /// `generator-settings` (flat world layers and similar), raw JSON.
    pub generator_settings: String,
}

/// A world Knife was asked to create that the server has not generated yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingWorld {
    pub name: String,
    pub generation: Generation,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldInfo {
    /// Folder name, as used by `level-name`.
    pub name: String,
    pub active: bool,
    /// The world has been generated (it has a `level.dat`).
    pub generated: bool,
    /// Generation settings: read from the world when generated, otherwise the
    /// ones Knife will apply on first start.
    pub generation: Option<Generation>,
    /// Bytes on disk, including Bukkit's sibling dimension folders.
    pub size: u64,
    /// Minecraft version that last saved the world.
    pub minecraft_version: Option<String>,
    pub last_played: Option<DateTime<Utc>>,
    pub created: Option<DateTime<Utc>>,
    pub difficulty: Option<String>,
    pub spawn: Option<[i32; 3]>,
    /// Dimensions found on disk, e.g. `minecraft:overworld`.
    pub dimensions: Vec<String>,
    /// Folders that make up the world (the main one first).
    pub folders: Vec<String>,
}

// -- NBT helpers ---------------------------------------------------------------

fn read_nbt(path: &Path) -> Option<Value> {
    let raw = std::fs::read(path).ok()?;
    let mut data = Vec::new();
    if raw.starts_with(&[0x1f, 0x8b]) {
        flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut data).ok()?;
    } else {
        data = raw;
    }
    fastnbt::from_bytes(&data).ok()
}

fn get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = v;
    for key in path {
        match cur {
            Value::Compound(m) => cur = m.get(*key)?,
            _ => return None,
        }
    }
    Some(cur)
}

fn as_i64(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Byte(b) => Some(*b as i64),
        Value::Short(s) => Some(*s as i64),
        Value::Int(i) => Some(*i as i64),
        Value::Long(l) => Some(*l),
        _ => None,
    }
}

fn as_str(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn as_bool(v: Option<&Value>) -> Option<bool> {
    as_i64(v).map(|n| n != 0)
}

// -- reading a world -----------------------------------------------------------

/// Where the world's generation settings file is (26.1 and later), if present.
fn world_gen_file(dir: &Path) -> Option<PathBuf> {
    [
        dir.join("data").join("minecraft").join("world_gen_settings.dat"),
        dir.join("dimensions").join("minecraft").join("overworld").join("data").join("minecraft").join("world_gen_settings.dat"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// The world type from a `WorldGenSettings`-style compound (1.16 and later).
fn level_type_from_dimensions(gen: &Value, modern_names: bool) -> String {
    let over = get(gen, &["dimensions", "minecraft:overworld", "generator"]);
    let kind = over.and_then(|g| as_str(get(g, &["type"]))).unwrap_or_default();
    let settings = over.and_then(|g| as_str(get(g, &["settings"]))).unwrap_or_default();
    let biome_source = over.and_then(|g| as_str(get(g, &["biome_source", "type"]))).unwrap_or_default();
    let (modern, legacy) = match kind.as_str() {
        "minecraft:flat" => ("minecraft:flat", "flat"),
        "minecraft:debug" => ("minecraft:debug", "debug_all_block_states"),
        _ if settings == "minecraft:amplified" => ("minecraft:amplified", "amplified"),
        _ if settings == "minecraft:large_biomes" => ("minecraft:large_biomes", "largeBiomes"),
        _ if biome_source == "minecraft:fixed" => ("minecraft:single_biome_surface", "single_biome_surface"),
        _ => ("minecraft:normal", "default"),
    };
    (if modern_names { modern } else { legacy }).to_string()
}

/// World type names changed to namespaced ids in 1.19.
fn modern_level_types(minecraft: &str) -> bool {
    crate::version::at_least(minecraft, "1.19")
}

/// What `level.dat` says about a world: generation settings, game version, last
/// played, difficulty and spawn point.
type LevelInfo = (Option<Generation>, Option<String>, Option<DateTime<Utc>>, Option<String>, Option<[i32; 3]>);

/// Read what can be read about a generated world.
fn read_generated(dir: &Path, server_version: &str) -> LevelInfo {
    let Some(level) = read_nbt(&dir.join("level.dat")) else { return (None, None, None, None, None) };
    let data = get(&level, &["Data"]).unwrap_or(&level);
    let version = as_str(get(data, &["Version", "Name"]));
    let last_played = as_i64(get(data, &["LastPlayed"])).and_then(|ms| Utc.timestamp_millis_opt(ms).single());
    let mc = version.clone().unwrap_or_else(|| server_version.to_string());
    let modern = modern_level_types(&mc);

    // Difficulty and hardcore: `difficulty_settings` from 26.1, flat fields before.
    let (difficulty, hardcore) = match get(data, &["difficulty_settings"]) {
        Some(ds) => (as_str(get(ds, &["difficulty"])), as_bool(get(ds, &["hardcore"])).unwrap_or(false)),
        None => {
            let d = as_i64(get(data, &["Difficulty"])).map(|d| match d {
                0 => "peaceful",
                1 => "easy",
                2 => "normal",
                _ => "hard",
            });
            (d.map(str::to_string), as_bool(get(data, &["hardcore"])).unwrap_or(false))
        }
    };
    let spawn = match get(data, &["spawn", "pos"]) {
        Some(Value::IntArray(a)) if a.len() == 3 => Some([a[0], a[1], a[2]]),
        _ => match (as_i64(get(data, &["SpawnX"])), as_i64(get(data, &["SpawnY"])), as_i64(get(data, &["SpawnZ"]))) {
            (Some(x), Some(y), Some(z)) => Some([x as i32, y as i32, z as i32]),
            _ => None,
        },
    };

    let generation = if let Some(file) = world_gen_file(dir) {
        // 26.1+: separate file, settings under `data`.
        read_nbt(&file).map(|root| {
            let gen = get(&root, &["data"]).unwrap_or(&root);
            Generation {
                seed: as_i64(get(gen, &["seed"])).map(|s| s.to_string()).unwrap_or_default(),
                level_type: level_type_from_dimensions(gen, modern),
                structures: as_bool(get(gen, &["generate_structures"])).unwrap_or(true),
                hardcore,
                generator_settings: String::new(),
            }
        })
    } else if let Some(gen) = get(data, &["WorldGenSettings"]) {
        // 1.16 to 1.21.
        Some(Generation {
            seed: as_i64(get(gen, &["seed"])).map(|s| s.to_string()).unwrap_or_default(),
            level_type: level_type_from_dimensions(gen, modern),
            structures: as_bool(get(gen, &["generate_features"])).unwrap_or(true),
            hardcore,
            generator_settings: String::new(),
        })
    } else {
        // Before 1.16.
        as_i64(get(data, &["RandomSeed"])).map(|seed| Generation {
            seed: seed.to_string(),
            level_type: as_str(get(data, &["generatorName"])).unwrap_or_else(|| "default".into()),
            structures: as_bool(get(data, &["MapFeatures"])).unwrap_or(true),
            hardcore,
            generator_settings: as_str(get(data, &["generatorOptions"])).unwrap_or_default(),
        })
    };
    (generation, version, last_played, difficulty, spawn)
}

fn dimensions_of(dir: &Path, siblings: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let dims = dir.join("dimensions");
    if let Ok(namespaces) = std::fs::read_dir(&dims) {
        for ns in namespaces.flatten().filter(|e| e.path().is_dir()) {
            if let Ok(levels) = std::fs::read_dir(ns.path()) {
                for level in levels.flatten().filter(|e| e.path().is_dir()) {
                    out.push(format!("{}:{}", ns.file_name().to_string_lossy(), level.file_name().to_string_lossy()));
                }
            }
        }
    }
    if out.is_empty() && dir.join("level.dat").is_file() {
        out.push("minecraft:overworld".into());
        if dir.join("DIM-1").is_dir() || siblings.iter().any(|s| s.ends_with("_nether")) {
            out.push("minecraft:the_nether".into());
        }
        if dir.join("DIM1").is_dir() || siblings.iter().any(|s| s.ends_with("_the_end")) {
            out.push("minecraft:the_end".into());
        }
    }
    out.sort_by_key(|d| match d.as_str() {
        "minecraft:overworld" => 0,
        "minecraft:the_nether" => 1,
        "minecraft:the_end" => 2,
        _ => 3,
    });
    out
}

fn folder_created(dir: &Path) -> Option<DateTime<Utc>> {
    let m = std::fs::metadata(dir).ok()?;
    m.created().ok().map(DateTime::<Utc>::from)
}

/// The folders (relative to the server) that belong to world `name`.
pub fn world_folders(server_dir: &Path, name: &str) -> Vec<String> {
    let mut out = vec![name.to_string()];
    for suffix in BUKKIT_DIMENSION_SUFFIXES {
        let sib = format!("{name}{suffix}");
        if server_dir.join(&sib).join("level.dat").is_file() || server_dir.join(&sib).join("region").is_dir() || server_dir.join(&sib).join("DIM-1").is_dir() || server_dir.join(&sib).join("DIM1").is_dir() {
            out.push(sib);
        }
    }
    out
}

/// Every world in a server folder: generated worlds, pending ones and the
/// active world even if it does not exist yet.
pub fn list(server_dir: &Path, server_version: &str, active: &str, pending: &[PendingWorld], properties_generation: Generation) -> Vec<WorldInfo> {
    let mut names: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(server_dir) {
        for e in rd.flatten().filter(|e| e.path().is_dir()) {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.path().join("level.dat").is_file() {
                names.push(n);
            }
        }
    }
    // Drop Bukkit's sibling dimension folders when their main world exists.
    let all = names.clone();
    names.retain(|n| !BUKKIT_DIMENSION_SUFFIXES.iter().any(|s| n.strip_suffix(s).map(|base| all.iter().any(|a| a == base)).unwrap_or(false)));
    for p in pending {
        if !names.iter().any(|n| n == &p.name) {
            names.push(p.name.clone());
        }
    }
    if !active.is_empty() && !names.iter().any(|n| n == active) {
        names.push(active.to_string());
    }

    let mut out: Vec<WorldInfo> = names
        .into_iter()
        .map(|name| {
            let dir = server_dir.join(&name);
            let generated = dir.join("level.dat").is_file();
            let folders = if generated { world_folders(server_dir, &name) } else { vec![name.clone()] };
            let pending_entry = pending.iter().find(|p| p.name == name);
            let (generation, minecraft_version, last_played, difficulty, spawn) = if generated {
                read_generated(&dir, server_version)
            } else {
                let g = pending_entry.map(|p| p.generation.clone()).unwrap_or_else(|| properties_generation.clone());
                (Some(g), None, None, None, None)
            };
            let size = if generated { folders.iter().map(|f| crate::files::dir_size(&server_dir.join(f))).sum() } else { 0 };
            WorldInfo {
                active: name == active,
                generated,
                generation,
                size,
                minecraft_version,
                last_played,
                created: if generated { folder_created(&dir) } else { pending_entry.map(|p| p.created_at) },
                difficulty,
                spawn,
                dimensions: if generated { dimensions_of(&dir, &folders[1..]) } else { Vec::new() },
                folders,
                name,
            }
        })
        .collect();
    // Active first, then most recently played, then by name.
    out.sort_by(|a, b| b.active.cmp(&a.active).then(b.last_played.cmp(&a.last_played)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Validate a world folder name.
pub fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::validation("Name", "is required"));
    }
    if name.len() > 64 {
        return Err(Error::validation("Name", "is too long"));
    }
    if name.starts_with('.') || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name.chars().any(|c| c.is_control()) {
        return Err(Error::validation("Name", "may not contain / \\ : * ? \" < > | or start with a dot"));
    }
    // Same rules as archive paths: no reserved device names or trailing dots.
    safe_relative(name).map_err(|_| Error::validation("Name", "is not a valid folder name"))?;
    if BUKKIT_DIMENSION_SUFFIXES.iter().any(|s| name.ends_with(s)) {
        return Err(Error::validation("Name", "may not end in _nether or _the_end, which Bukkit servers use for dimensions"));
    }
    Ok(name.to_string())
}

/// `server.properties` changes that make the server generate a world with `g`.
pub fn generation_properties(g: &Generation) -> Vec<(&'static str, String)> {
    vec![
        ("level-seed", g.seed.trim().to_string()),
        ("level-type", g.level_type.clone()),
        ("generate-structures", g.structures.to_string()),
        ("hardcore", g.hardcore.to_string()),
        ("generator-settings", if g.generator_settings.trim().is_empty() { "{}".to_string() } else { g.generator_settings.trim().to_string() }),
    ]
}

// -- importing -----------------------------------------------------------------

/// Where a world's `level.dat` sits inside a folder (the folder itself or its
/// shallowest subfolder that has one).
fn find_world_root(dir: &Path, depth: usize) -> Option<PathBuf> {
    if dir.join("level.dat").is_file() {
        return Some(dir.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    let mut subs: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    subs.sort();
    subs.into_iter().find_map(|s| find_world_root(&s, depth - 1))
}

/// Copy or extract a world (a folder, or a `.zip` containing one) into
/// `dest`, which must not exist. Returns the number of files written.
pub fn import(source: &Path, dest: &Path, task: &TaskHandle) -> Result<u64> {
    if dest.exists() {
        return Err(Error::validation("Name", "a world with this name already exists"));
    }
    let is_zip = source.is_file() && source.extension().map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false);
    let tmp = dest.with_file_name(format!(".knife-import-{}", uuid::Uuid::new_v4().simple()));
    let r = (|| -> Result<u64> {
        if is_zip {
            let file = std::fs::File::open(source)?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| Error::Incompatible(format!("This is not a readable zip file: {e}")))?;
            // Find the shallowest level.dat to know which folder is the world.
            let mut roots: Vec<String> = Vec::new();
            for i in 0..zip.len() {
                let name = zip.by_index(i).map(|f| f.name().replace('\\', "/")).unwrap_or_default();
                if name == "level.dat" || name.ends_with("/level.dat") {
                    roots.push(name.trim_end_matches("level.dat").to_string());
                }
            }
            roots.sort_by_key(|r| r.matches('/').count());
            let root = roots.into_iter().next().ok_or_else(|| Error::Incompatible("The zip file does not contain a Minecraft world (no level.dat).".into()))?;
            let total = zip.len().max(1);
            let mut written = 0u64;
            for i in 0..zip.len() {
                task.check()?;
                let mut f = zip.by_index(i).map_err(|e| Error::Incompatible(format!("The zip file is damaged: {e}")))?;
                let name = f.name().replace('\\', "/");
                let Some(rel) = name.strip_prefix(&root) else { continue };
                if rel.is_empty() || f.is_dir() || rel.ends_with("session.lock") {
                    continue;
                }
                if f.unix_mode().map(|m| m & 0o170000 == 0o120000).unwrap_or(false) {
                    return Err(Error::Incompatible(format!("The zip file contains a link ({rel}), which is not allowed.")));
                }
                let out = tmp.join(safe_relative(rel)?);
                std::fs::create_dir_all(out.parent().unwrap())?;
                let mut w = std::fs::File::create(&out)?;
                std::io::copy(&mut f, &mut w)?;
                written += 1;
                task.fraction(i as f64 / total as f64);
            }
            Ok(written)
        } else if source.is_dir() {
            let root = find_world_root(source, 2).ok_or_else(|| Error::Incompatible("This folder does not contain a Minecraft world (no level.dat).".into()))?;
            crate::files::copy_recursive(&root, &tmp, &["session.lock"])?;
            Ok(walk_count(&tmp))
        } else {
            Err(Error::validation("Source", "choose a world folder or a .zip file"))
        }
    })();
    match r {
        Ok(n) => {
            std::fs::rename(&tmp, dest)?;
            Ok(n)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

fn walk_count(dir: &Path) -> u64 {
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                n += walk_count(&p);
            } else {
                n += 1;
            }
        }
    }
    n
}

/// Map of world folder -> generation for quick lookups.
pub fn by_name(list: &[WorldInfo]) -> HashMap<&str, &WorldInfo> {
    list.iter().map(|w| (w.name.as_str(), w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::IntArray;
    use std::io::Write;

    fn write_nbt(path: &Path, v: &Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bytes = fastnbt::to_bytes(v).unwrap();
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&bytes).unwrap();
        std::fs::write(path, enc.finish().unwrap()).unwrap();
    }

    fn compound(items: Vec<(&str, Value)>) -> Value {
        Value::Compound(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    fn overworld(gen_type: &str, settings: &str) -> Value {
        compound(vec![(
            "minecraft:overworld",
            compound(vec![
                ("type", Value::String("minecraft:overworld".into())),
                (
                    "generator",
                    compound(vec![
                        ("type", Value::String(gen_type.into())),
                        ("settings", Value::String(settings.into())),
                        ("biome_source", compound(vec![("type", Value::String("minecraft:multi_noise".into()))])),
                    ]),
                ),
            ]),
        )])
    }

    /// A 26.x Vanilla world, as observed on 26.4.1.
    fn modern_world(dir: &Path, seed: i64, gen_type: &str, settings: &str, hardcore: bool) {
        write_nbt(
            &dir.join("level.dat"),
            &compound(vec![(
                "Data",
                compound(vec![
                    ("LastPlayed", Value::Long(1_797_538_693_548)),
                    ("Version", compound(vec![("Name", Value::String("26.4.1".into()))])),
                    (
                        "difficulty_settings",
                        compound(vec![("difficulty", Value::String("hard".into())), ("hardcore", Value::Byte(hardcore as i8))]),
                    ),
                    ("spawn", compound(vec![("pos", Value::IntArray(IntArray::new(vec![-32, 98, 48])))])),
                ]),
            )]),
        );
        write_nbt(
            &dir.join("data/minecraft/world_gen_settings.dat"),
            &compound(vec![(
                "data",
                compound(vec![
                    ("seed", Value::Long(seed)),
                    ("generate_structures", Value::Byte(0)),
                    ("dimensions", overworld(gen_type, settings)),
                ]),
            )]),
        );
        std::fs::create_dir_all(dir.join("dimensions/minecraft/overworld")).unwrap();
        std::fs::create_dir_all(dir.join("dimensions/minecraft/the_nether")).unwrap();
    }

    #[test]
    fn reads_modern_and_legacy_worlds() {
        let server = tempfile::tempdir().unwrap();
        modern_world(&server.path().join("world"), -6339810208578643281, "minecraft:noise", "minecraft:amplified", true);

        // A 1.20 world with WorldGenSettings in level.dat, plus Bukkit sibling folders.
        write_nbt(
            &server.path().join("old/level.dat"),
            &compound(vec![(
                "Data",
                compound(vec![
                    ("Version", compound(vec![("Name", Value::String("1.20.4".into()))])),
                    ("Difficulty", Value::Byte(2)),
                    ("hardcore", Value::Byte(0)),
                    ("SpawnX", Value::Int(10)),
                    ("SpawnY", Value::Int(64)),
                    ("SpawnZ", Value::Int(-5)),
                    (
                        "WorldGenSettings",
                        compound(vec![("seed", Value::Long(42)), ("generate_features", Value::Byte(1)), ("dimensions", overworld("minecraft:flat", ""))]),
                    ),
                ]),
            )]),
        );
        write_nbt(&server.path().join("old_nether/level.dat"), &compound(vec![]));
        std::fs::create_dir_all(server.path().join("old_nether/DIM-1/region")).unwrap();

        let pending = vec![PendingWorld {
            name: "creative".into(),
            generation: Generation { seed: "123".into(), level_type: "minecraft:flat".into(), structures: false, hardcore: false, generator_settings: String::new() },
            created_at: Utc::now(),
        }];
        let list = list(server.path(), "26.4.1", "world", &pending, Generation::default());
        let names: Vec<&str> = list.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names[0], "world", "active world first");
        assert!(names.contains(&"old") && names.contains(&"creative"));
        assert!(!names.contains(&"old_nether"), "Bukkit sibling folders belong to their world");

        let w = &list[0];
        assert!(w.active && w.generated);
        let g = w.generation.as_ref().unwrap();
        assert_eq!(g.seed, "-6339810208578643281");
        assert_eq!(g.level_type, "minecraft:amplified");
        assert!(!g.structures && g.hardcore);
        assert_eq!(w.difficulty.as_deref(), Some("hard"));
        assert_eq!(w.spawn, Some([-32, 98, 48]));
        assert_eq!(w.minecraft_version.as_deref(), Some("26.4.1"));
        assert_eq!(w.dimensions, vec!["minecraft:overworld", "minecraft:the_nether"]);
        assert!(w.last_played.is_some());

        let old = list.iter().find(|w| w.name == "old").unwrap();
        assert_eq!(old.folders, vec!["old", "old_nether"]);
        let g = old.generation.as_ref().unwrap();
        assert_eq!((g.seed.as_str(), g.level_type.as_str(), g.structures), ("42", "minecraft:flat", true));
        assert_eq!(old.difficulty.as_deref(), Some("normal"));
        assert_eq!(old.spawn, Some([10, 64, -5]));

        let c = list.iter().find(|w| w.name == "creative").unwrap();
        assert!(!c.generated && !c.active);
        assert_eq!(c.generation.as_ref().unwrap().seed, "123");
    }

    #[test]
    fn world_names() {
        assert_eq!(validate_name(" Survival 2 ").unwrap(), "Survival 2");
        for bad in ["", "a/b", "..", ".hidden", "con", "world_nether", "x:y", "a\\b"] {
            assert!(validate_name(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn import_from_folder_and_zip() {
        let src = tempfile::tempdir().unwrap();
        let world = src.path().join("downloads/MyWorld");
        modern_world(&world, 7, "minecraft:noise", "minecraft:overworld", false);
        std::fs::write(world.join("session.lock"), b"x").unwrap();

        let server = tempfile::tempdir().unwrap();
        import(src.path(), &server.path().join("copied"), &TaskHandle::detached()).unwrap();
        assert!(server.path().join("copied/level.dat").is_file(), "world root found below the chosen folder");
        assert!(!server.path().join("copied/session.lock").exists());

        // Zip with the world inside a folder.
        let zip_path = src.path().join("w.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for (name, file) in [("MyWorld/level.dat", "level.dat"), ("MyWorld/data/minecraft/world_gen_settings.dat", "data/minecraft/world_gen_settings.dat")] {
                z.start_file(name, o).unwrap();
                z.write_all(&std::fs::read(world.join(file)).unwrap()).unwrap();
            }
            z.finish().unwrap();
        }
        import(&zip_path, &server.path().join("zipped"), &TaskHandle::detached()).unwrap();
        let list = list(server.path(), "26.4.1", "zipped", &[], Generation::default());
        assert_eq!(list.iter().find(|w| w.name == "zipped").unwrap().generation.as_ref().unwrap().seed, "7");

        // Unsafe and empty archives are refused, and nothing is left behind.
        let bad = src.path().join("bad.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&bad).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("level.dat", o).unwrap();
            z.write_all(b"x").unwrap();
            z.start_file("../evil.txt", o).unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        assert!(import(&bad, &server.path().join("bad"), &TaskHandle::detached()).is_err());
        assert!(!server.path().join("bad").exists());
        assert!(std::fs::read_dir(server.path()).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".knife-import")));
        assert!(import(&zip_path, &server.path().join("zipped"), &TaskHandle::detached()).is_err(), "existing name refused");
    }
}
