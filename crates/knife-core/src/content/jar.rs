//! Reading plugin/mod metadata from inside jar files.

use serde::Serialize;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JarMeta {
    pub id: Option<String>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    /// Loader family the jar declares: bukkit, paper, velocity, bungee, fabric, quilt, forge, neoforge.
    pub platform: Option<String>,
}

fn read_entry(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let mut f = zip.by_name(name).ok()?;
    if f.size() > 4 * 1024 * 1024 {
        return None;
    }
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

fn yaml_str(v: &serde_yaml::Value, key: &str) -> Option<String> {
    match &v[key] {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn yaml_authors(v: &serde_yaml::Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(a) = yaml_str(v, "author") {
        out.push(a);
    }
    if let Some(list) = v["authors"].as_sequence() {
        out.extend(list.iter().filter_map(|a| a.as_str().map(str::to_string)));
    }
    out
}

fn manifest_version(zip: &mut zip::ZipArchive<std::fs::File>) -> Option<String> {
    let mf = read_entry(zip, "META-INF/MANIFEST.MF")?;
    mf.lines().find_map(|l| l.strip_prefix("Implementation-Version:").map(|v| v.trim().to_string()))
}

pub fn read(path: &Path) -> JarMeta {
    let Ok(file) = std::fs::File::open(path) else { return JarMeta::default() };
    let Ok(mut zip) = zip::ZipArchive::new(file) else { return JarMeta::default() };

    for (entry, platform) in [("paper-plugin.yml", "paper"), ("plugin.yml", "bukkit"), ("bungee.yml", "bungee")] {
        if let Some(text) = read_entry(&mut zip, entry) {
            if let Ok(v) = serde_yaml::from_str::<serde_yaml::Value>(&text) {
                return JarMeta {
                    id: yaml_str(&v, "name"),
                    name: yaml_str(&v, "name"),
                    version: yaml_str(&v, "version"),
                    authors: yaml_authors(&v),
                    description: yaml_str(&v, "description"),
                    platform: Some(platform.into()),
                };
            }
        }
    }
    if let Some(text) = read_entry(&mut zip, "velocity-plugin.json") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            return JarMeta {
                id: v["id"].as_str().map(str::to_string),
                name: v["name"].as_str().or(v["id"].as_str()).map(str::to_string),
                version: v["version"].as_str().map(str::to_string),
                authors: v["authors"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                description: v["description"].as_str().map(str::to_string),
                platform: Some("velocity".into()),
            };
        }
    }
    for (entry, platform) in [("fabric.mod.json", "fabric"), ("quilt.mod.json", "quilt")] {
        if let Some(text) = read_entry(&mut zip, entry) {
            if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&text) {
                if platform == "quilt" {
                    v = v["quilt_loader"].clone();
                    if let Some(m) = v.get("metadata").cloned() {
                        v["name"] = m["name"].clone();
                        v["description"] = m["description"].clone();
                    }
                }
                let authors = v["authors"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x.as_str().or(x["name"].as_str()).map(str::to_string)).collect())
                    .unwrap_or_default();
                return JarMeta {
                    id: v["id"].as_str().map(str::to_string),
                    name: v["name"].as_str().or(v["id"].as_str()).map(str::to_string),
                    version: v["version"].as_str().map(str::to_string),
                    authors,
                    description: v["description"].as_str().map(str::to_string),
                    platform: Some(platform.into()),
                };
            }
        }
    }
    for (entry, platform) in [("META-INF/neoforge.mods.toml", "neoforge"), ("META-INF/mods.toml", "forge")] {
        if let Some(text) = read_entry(&mut zip, entry) {
            if let Ok(v) = text.parse::<toml::Table>() {
                let m = v.get("mods").and_then(|m| m.as_array()).and_then(|a| a.first()).and_then(|m| m.as_table());
                if let Some(m) = m {
                    let s = |k: &str| m.get(k).and_then(|x| x.as_str()).map(str::to_string);
                    let mut version = s("version");
                    if version.as_deref().map(|v| v.contains("${")).unwrap_or(true) {
                        version = manifest_version(&mut zip).or(version);
                    }
                    let authors = s("authors").or_else(|| v.get("authors").and_then(|a| a.as_str()).map(str::to_string));
                    return JarMeta {
                        id: s("modId"),
                        name: s("displayName").or(s("modId")),
                        version,
                        authors: authors.map(|a| vec![a]).unwrap_or_default(),
                        description: s("description").map(|d| d.trim().to_string()),
                        platform: Some(platform.into()),
                    };
                }
            }
        }
    }
    if let Some(text) = read_entry(&mut zip, "mcmod.info") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            let m = v.as_array().and_then(|a| a.first()).cloned().or_else(|| v["modList"].as_array().and_then(|a| a.first()).cloned());
            if let Some(m) = m {
                return JarMeta {
                    id: m["modid"].as_str().map(str::to_string),
                    name: m["name"].as_str().map(str::to_string),
                    version: m["version"].as_str().map(str::to_string),
                    authors: m["authorList"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                    description: m["description"].as_str().map(str::to_string),
                    platform: Some("forge".into()),
                };
            }
        }
    }
    JarMeta::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn jar(entries: &[(&str, &str)]) -> tempfile::NamedTempFile {
        let f = tempfile::Builder::new().suffix(".jar").tempfile().unwrap();
        let mut w = zip::ZipWriter::new(f.reopen().unwrap());
        for (name, body) in entries {
            w.start_file::<_, ()>(*name, Default::default()).unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        f
    }

    #[test]
    fn reads_formats() {
        let j = jar(&[("plugin.yml", "name: Essentials\nversion: 2.20.1\nauthors: [a, b]\nmain: x.Y\n")]);
        let m = read(j.path());
        assert_eq!(m.name.as_deref(), Some("Essentials"));
        assert_eq!(m.version.as_deref(), Some("2.20.1"));
        assert_eq!(m.authors, vec!["a", "b"]);

        let j = jar(&[("fabric.mod.json", r#"{"id":"lithium","name":"Lithium","version":"0.15.0","authors":["jellysquid3",{"name":"x"}]}"#)]);
        let m = read(j.path());
        assert_eq!(m.platform.as_deref(), Some("fabric"));
        assert_eq!(m.authors, vec!["jellysquid3", "x"]);

        let j = jar(&[
            ("META-INF/mods.toml", "modLoader=\"javafml\"\n[[mods]]\nmodId=\"jei\"\nversion=\"${file.jarVersion}\"\ndisplayName=\"JEI\"\n"),
            ("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nImplementation-Version: 15.2.0\n"),
        ]);
        let m = read(j.path());
        assert_eq!(m.name.as_deref(), Some("JEI"));
        assert_eq!(m.version.as_deref(), Some("15.2.0"));
    }
}
