//! Reading, validating and writing server configuration.

pub mod gamerules;
pub mod properties;
pub mod pumpkin;
pub mod schema;
pub mod yaml_edit;

use crate::error::{Error, Result};
use crate::store::write_atomic;
use properties::Properties;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub const SERVER_PROPERTIES: &str = "server.properties";

pub fn read_properties(dir: &Path) -> Result<Properties> {
    match std::fs::read(dir.join(SERVER_PROPERTIES)) {
        Ok(bytes) => Ok(Properties::parse(&String::from_utf8_lossy(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Properties::default()),
        Err(e) => Err(e.into()),
    }
}

pub fn write_properties(dir: &Path, props: &Properties) -> Result<()> {
    write_atomic(&dir.join(SERVER_PROPERTIES), props.render().as_bytes())
}

/// Apply a set of changes to `server.properties`, validating every value first.
/// Keys that are not changed - including ones Knife does not know - are preserved.
pub fn update_properties(dir: &Path, mc_version: &str, changes: &HashMap<String, String>) -> Result<BTreeMap<String, String>> {
    let fields = schema::server_properties(mc_version);
    for (k, v) in changes {
        if k.trim().is_empty() || k.contains(['=', ':', '\n']) {
            return Err(Error::validation(k, "is not a valid property name"));
        }
        schema::validate(&fields, k, v)?;
    }
    let mut props = read_properties(dir)?;
    for (k, v) in changes {
        props.set(k, v);
    }
    write_properties(dir, &props)?;
    Ok(props.entries())
}

pub fn eula_accepted(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("eula.txt"))
        .map(|s| {
            s.lines().any(|l| {
                let l = l.trim();
                !l.starts_with('#') && l.replace(' ', "").eq_ignore_ascii_case("eula=true")
            })
        })
        .unwrap_or(false)
}

pub fn accept_eula(dir: &Path) -> Result<()> {
    let text = format!(
        "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\n#Accepted in Knife on {}\neula=true\n",
        chrono::Utc::now().format("%Y-%m-%d %H:%M:%S UTC")
    );
    write_atomic(&dir.join("eula.txt"), text.as_bytes())
}

/// Check that a text file is syntactically valid for its type before saving.
/// Returns a description of the first problem found.
pub fn check_syntax(file_name: &str, content: &str) -> Option<String> {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".json") || lower.ends_with(".mcmeta") {
        serde_json::from_str::<serde_json::Value>(content).err().map(|e| e.to_string())
    } else if lower.ends_with(".yml") || lower.ends_with(".yaml") {
        serde_yaml::from_str::<serde_yaml::Value>(content).err().map(|e| e.to_string())
    } else if lower.ends_with(".toml") {
        content.parse::<toml_edit::DocumentMut>().err().map(|e| e.to_string())
    } else {
        None
    }
}

/// Convert any common image to a 64x64 PNG suitable for `server-icon.png`.
pub fn set_server_icon(dir: &Path, image_bytes: &[u8]) -> Result<()> {
    let img = image::load_from_memory(image_bytes).map_err(|e| Error::validation("icon", format!("is not a supported image ({e})")))?;
    let img = img.resize_to_fill(64, 64, image::imageops::FilterType::Lanczos3);
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| Error::other(e.to_string()))?;
    write_atomic(&dir.join("server-icon.png"), &out.into_inner())
}

pub fn server_icon(dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(dir.join("server-icon.png")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_preserves_unknown_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(SERVER_PROPERTIES), "#comment\nmy-plugin-key=hello\nmax-players=20\n").unwrap();
        let bad = HashMap::from([("max-players".to_string(), "lots".to_string())]);
        assert!(update_properties(dir.path(), "1.21.4", &bad).is_err());
        // Nothing was written on failure.
        assert!(std::fs::read_to_string(dir.path().join(SERVER_PROPERTIES)).unwrap().contains("max-players=20"));
        let good = HashMap::from([("max-players".to_string(), "50".to_string()), ("motd".to_string(), "Hi".to_string())]);
        update_properties(dir.path(), "1.21.4", &good).unwrap();
        let text = std::fs::read_to_string(dir.path().join(SERVER_PROPERTIES)).unwrap();
        assert!(text.starts_with("#comment\nmy-plugin-key=hello\nmax-players=50\n"));
        assert!(text.contains("motd=Hi"));
    }

    #[test]
    fn eula_and_syntax() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!eula_accepted(dir.path()));
        std::fs::write(dir.path().join("eula.txt"), "eula=false\n").unwrap();
        assert!(!eula_accepted(dir.path()));
        accept_eula(dir.path()).unwrap();
        assert!(eula_accepted(dir.path()));
        assert!(check_syntax("a.json", "{\"a\":1}").is_none());
        assert!(check_syntax("a.json", "{a:1}").is_some());
        assert!(check_syntax("a.yml", "a: [1, 2").is_some());
        assert!(check_syntax("a.toml", "a = ").is_some());
        assert!(check_syntax("a.txt", "anything").is_none());
    }

    #[test]
    fn icon_is_resized() {
        let dir = tempfile::tempdir().unwrap();
        let img = image::RgbaImage::from_pixel(300, 200, image::Rgba([10, 20, 30, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut buf, image::ImageFormat::Png).unwrap();
        set_server_icon(dir.path(), &buf.into_inner()).unwrap();
        let out = image::load_from_memory(&server_icon(dir.path()).unwrap()).unwrap();
        assert_eq!((out.width(), out.height()), (64, 64));
        assert!(set_server_icon(dir.path(), b"not an image").is_err());
    }
}
