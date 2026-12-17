//! Game rules stored in a world's NBT files (`level.dat` or, from 26.1, `game_rules.dat`).

use crate::error::{Error, Result};
use fastnbt::Value;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRule {
    pub name: String,
    pub value: String,
    pub boolean: bool,
}

fn read_nbt(path: &Path) -> Result<Value> {
    let raw = std::fs::read(path)?;
    let mut data = Vec::new();
    if raw.starts_with(&[0x1f, 0x8b]) {
        flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut data)?;
    } else {
        data = raw;
    }
    fastnbt::from_bytes(&data).map_err(|e| Error::other(format!("Could not read {}: {e}", file_name(path))))
}

fn write_nbt(path: &Path, root: &Value, backup: &str) -> Result<()> {
    let bytes = fastnbt::to_bytes(root).map_err(|e| Error::other(format!("Could not encode {}: {e}", file_name(path))))?;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&bytes)?;
    let compressed = enc.finish()?;
    std::fs::copy(path, path.with_file_name(backup))?;
    crate::store::write_atomic(path, &compressed)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Where a world keeps its game rules.
///
/// Up to 1.21.x they live in `level.dat` under `Data.GameRules` (values stored as
/// strings). From 26.1 they live in `game_rules.dat` files, with
/// namespaced snake_case names and typed values under `data`. Vanilla keeps one
/// file in `data/minecraft/`; Paper keeps one per dimension in
/// `dimensions/<ns>/<level>/data/minecraft/`.
enum Store {
    LevelDat(PathBuf),
    /// The world-wide or overworld file first, then any other dimensions.
    PerDimension(Vec<PathBuf>),
}

fn locate(world_dir: &Path) -> Option<Store> {
    // Vanilla 26.x: one world-wide file.
    let global = world_dir.join("data").join("minecraft").join("game_rules.dat");
    if global.is_file() {
        return Some(Store::PerDimension(vec![global]));
    }
    let dims = world_dir.join("dimensions");
    if dims.is_dir() {
        let mut files = Vec::new();
        if let Ok(namespaces) = std::fs::read_dir(&dims) {
            for ns in namespaces.flatten() {
                if let Ok(levels) = std::fs::read_dir(ns.path()) {
                    for level in levels.flatten() {
                        let f = level.path().join("data").join("minecraft").join("game_rules.dat");
                        if f.is_file() {
                            files.push(f);
                        }
                    }
                }
            }
        }
        let overworld = dims.join("minecraft").join("overworld");
        files.sort_by_key(|f| !f.starts_with(&overworld));
        if !files.is_empty() {
            return Some(Store::PerDimension(files));
        }
    }
    let level = world_dir.join("level.dat");
    level.is_file().then_some(Store::LevelDat(level))
}

fn rules_of(root: &Value, store: &Store) -> Option<HashMap<String, Value>> {
    let Value::Compound(root) = root else { return None };
    match store {
        Store::PerDimension(_) => match root.get("data") {
            Some(Value::Compound(rules)) => Some(rules.clone()),
            _ => None,
        },
        Store::LevelDat(_) => {
            let Some(Value::Compound(data)) = root.get("Data") else { return None };
            match data.get("GameRules").or_else(|| data.get("game_rules")) {
                Some(Value::Compound(rules)) => Some(rules.clone()),
                _ => None,
            }
        }
    }
}

fn rules_mut<'a>(root: &'a mut Value, store: &Store) -> Result<&'a mut HashMap<String, Value>> {
    let bad = || Error::other("The world's game rules have an unexpected format");
    let Value::Compound(top) = root else { return Err(bad()) };
    let target = match store {
        Store::PerDimension(_) => top.entry("data".to_string()).or_insert_with(|| Value::Compound(HashMap::new())),
        Store::LevelDat(_) => {
            let Some(Value::Compound(data)) = top.get_mut("Data") else { return Err(bad()) };
            let key = if data.contains_key("game_rules") { "game_rules" } else { "GameRules" };
            data.entry(key.to_string()).or_insert_with(|| Value::Compound(HashMap::new()))
        }
    };
    match target {
        Value::Compound(rules) => Ok(rules),
        _ => Err(bad()),
    }
}

fn value_to_string(v: &Value) -> Option<String> {
    Some(match v {
        Value::String(s) => s.clone(),
        Value::Byte(b) => if *b != 0 { "true".into() } else { "false".into() },
        Value::Int(i) => i.to_string(),
        Value::Short(i) => i.to_string(),
        Value::Long(i) => i.to_string(),
        _ => return None,
    })
}

/// Read game rules. Returns `Ok(None)` if the world has not been generated yet.
pub fn read(world_dir: &Path) -> Result<Option<Vec<GameRule>>> {
    let Some(store) = locate(world_dir) else { return Ok(None) };
    let path = match &store {
        Store::LevelDat(p) => p.clone(),
        Store::PerDimension(files) => files[0].clone(),
    };
    let root = read_nbt(&path)?;
    let Some(rules) = rules_of(&root, &store) else { return Ok(Some(Vec::new())) };
    let mut out: Vec<GameRule> = rules
        .iter()
        .filter_map(|(k, v)| {
            let value = value_to_string(v)?;
            let boolean = matches!(v, Value::Byte(_)) || value == "true" || value == "false";
            Some(GameRule { name: k.clone(), value, boolean })
        })
        .collect();
    out.sort_by(|a, b| label(&a.name).to_ascii_lowercase().cmp(&label(&b.name).to_ascii_lowercase()));
    Ok(Some(out))
}

fn encode(name: &str, existing: Option<&Value>, value: &str) -> Result<Value> {
    Ok(match existing {
        Some(Value::Byte(_)) => match value {
            "true" => Value::Byte(1),
            "false" => Value::Byte(0),
            _ => return Err(Error::validation(name, "must be true or false")),
        },
        Some(Value::Int(_)) => Value::Int(value.parse().map_err(|_| Error::validation(name, "must be a whole number"))?),
        Some(Value::Long(_)) => Value::Long(value.parse().map_err(|_| Error::validation(name, "must be a whole number"))?),
        _ => {
            if value != "true" && value != "false" && value.parse::<i64>().is_err() {
                return Err(Error::validation(name, "must be true, false or a number"));
            }
            Value::String(value.to_string())
        }
    })
}

/// Write game rules while the server is stopped, keeping each rule's stored NBT
/// type. The previous file is kept with a `_knife_old` suffix.
pub fn write(world_dir: &Path, changes: &HashMap<String, String>) -> Result<()> {
    let Some(store) = locate(world_dir) else {
        return Err(Error::other("The world has not been generated yet. Start the server once first."));
    };
    let files = match &store {
        Store::LevelDat(p) => vec![p.clone()],
        Store::PerDimension(f) => f.clone(),
    };
    // Validate and encode everything before touching any file.
    let mut roots = Vec::new();
    for path in &files {
        let mut root = read_nbt(path)?;
        {
            let rules = rules_mut(&mut root, &store)?;
            for (name, value) in changes {
                let new = encode(name, rules.get(name), value)?;
                rules.insert(name.clone(), new);
            }
        }
        roots.push(root);
    }
    for (path, root) in files.iter().zip(&roots) {
        let backup = format!("{}_knife_old", file_name(path));
        write_nbt(path, root, &backup)?;
    }
    Ok(())
}

/// The rule name to use in a `/gamerule` command.
pub fn command_name(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// Human-readable label for a game rule name (`doDaylightCycle` -> `Do daylight cycle`).
pub fn label(name: &str) -> String {
    let name = name.rsplit(':').next().unwrap_or(name);
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c == '_' {
            out.push(' ');
        } else if c.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else if i == 0 {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_level_dat() {
        let dir = tempfile::tempdir().unwrap();
        let mut rules = HashMap::new();
        rules.insert("keepInventory".to_string(), Value::String("false".into()));
        rules.insert("randomTickSpeed".to_string(), Value::String("3".into()));
        let mut data = HashMap::new();
        data.insert("GameRules".to_string(), Value::Compound(rules));
        data.insert("LevelName".to_string(), Value::String("world".into()));
        let mut root = HashMap::new();
        root.insert("Data".to_string(), Value::Compound(data));
        let bytes = fastnbt::to_bytes(&Value::Compound(root)).unwrap();
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&bytes).unwrap();
        std::fs::write(dir.path().join("level.dat"), enc.finish().unwrap()).unwrap();

        let list = read(dir.path()).unwrap().unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().find(|r| r.name == "keepInventory").unwrap().boolean);

        let mut changes = HashMap::new();
        changes.insert("keepInventory".to_string(), "true".to_string());
        write(dir.path(), &changes).unwrap();
        let list = read(dir.path()).unwrap().unwrap();
        assert_eq!(list.iter().find(|r| r.name == "keepInventory").unwrap().value, "true");
        assert!(dir.path().join("level.dat_knife_old").exists());
        assert!(write(dir.path(), &HashMap::from([("randomTickSpeed".into(), "fast".into())])).is_err());
        assert_eq!(label("doDaylightCycle"), "Do daylight cycle");
        assert_eq!(label("minecraft:keep_inventory"), "Keep inventory");
    }

    fn write_gz(path: &Path, v: &Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&fastnbt::to_bytes(v).unwrap()).unwrap();
        std::fs::write(path, enc.finish().unwrap()).unwrap();
    }

    #[test]
    fn roundtrip_per_dimension_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut rules = HashMap::new();
        rules.insert("minecraft:keep_inventory".to_string(), Value::Byte(0));
        rules.insert("minecraft:random_tick_speed".to_string(), Value::Int(3));
        let mut root = HashMap::new();
        root.insert("DataVersion".to_string(), Value::Int(5136));
        root.insert("data".to_string(), Value::Compound(rules));
        let root = Value::Compound(root);
        let ow = dir.path().join("dimensions/minecraft/overworld/data/minecraft/game_rules.dat");
        let nether = dir.path().join("dimensions/minecraft/the_nether/data/minecraft/game_rules.dat");
        write_gz(&ow, &root);
        write_gz(&nether, &root);
        write_gz(&dir.path().join("level.dat"), &Value::Compound(HashMap::new()));

        let list = read(dir.path()).unwrap().unwrap();
        assert_eq!(list.len(), 2);
        let keep = list.iter().find(|r| r.name == "minecraft:keep_inventory").unwrap();
        assert!(keep.boolean);
        assert_eq!(keep.value, "false");

        let changes = HashMap::from([
            ("minecraft:keep_inventory".to_string(), "true".to_string()),
            ("minecraft:random_tick_speed".to_string(), "10".to_string()),
        ]);
        write(dir.path(), &changes).unwrap();
        for f in [&ow, &nether] {
            let Value::Compound(top) = read_nbt(f).unwrap() else { panic!() };
            let Some(Value::Compound(data)) = top.get("data") else { panic!() };
            assert_eq!(data.get("minecraft:keep_inventory"), Some(&Value::Byte(1)));
            assert_eq!(data.get("minecraft:random_tick_speed"), Some(&Value::Int(10)));
            assert!(f.with_file_name("game_rules.dat_knife_old").exists());
        }
        // Wrong types are rejected without writing anything.
        assert!(write(dir.path(), &HashMap::from([("minecraft:keep_inventory".into(), "3".into())])).is_err());
        assert_eq!(command_name("minecraft:keep_inventory"), "keep_inventory");
        assert_eq!(command_name("keepInventory"), "keepInventory");
    }

    #[test]
    fn missing_world_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(dir.path()).unwrap().is_none());
    }
}
