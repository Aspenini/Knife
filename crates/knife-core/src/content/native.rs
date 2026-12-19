//! Pumpkin plugins: WebAssembly components (`.wasm`, any OS) and native libraries
//! (`.dll`, `.so`, `.dylib`, only for the OS they were built for). Pumpkin loads them
//! from a flat `plugins/` folder and skips files ending in `.deactivated`.
//!
//! Files are identified by their first bytes. Knife never loads them, because loading
//! a native library runs its code.

use super::jar::JarMeta;
use std::io::Read;
use std::path::Path;

/// Suffix Pumpkin skips when it scans `plugins/`.
pub(crate) const DEACTIVATED_SUFFIX: &str = ".deactivated";

/// What a plugin file is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Wasm,
    Windows,
    Linux,
    MacOs,
}

impl Format {
    /// Value for [`JarMeta::platform`].
    pub fn id(self) -> &'static str {
        match self {
            Format::Wasm => "wasm",
            Format::Windows => "windows",
            Format::Linux => "linux",
            Format::MacOs => "macos",
        }
    }

    fn os_name(self) -> &'static str {
        match self {
            Format::Wasm => "WebAssembly",
            Format::Windows => "Windows",
            Format::Linux => "Linux",
            Format::MacOs => "macOS",
        }
    }

    /// The native format this machine loads.
    pub fn this_os() -> Format {
        if cfg!(windows) {
            Format::Windows
        } else if cfg!(target_os = "macos") {
            Format::MacOs
        } else {
            Format::Linux
        }
    }

    /// Whether Pumpkin on this machine can load it.
    pub fn loads_here(self) -> bool {
        self == Format::Wasm || self == Format::this_os()
    }
}

/// The format a file name claims (lowercase name expected).
pub fn by_name(lower: &str) -> Option<Format> {
    let ext = lower.rsplit_once('.')?.1;
    match ext {
        "wasm" => Some(Format::Wasm),
        "dll" => Some(Format::Windows),
        "so" => Some(Format::Linux),
        "dylib" => Some(Format::MacOs),
        _ => None,
    }
}

/// The format a file's contents show.
pub fn sniff(path: &Path) -> Option<Format> {
    let mut head = [0u8; 4];
    std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    by_magic(&head)
}

fn by_magic(head: &[u8; 4]) -> Option<Format> {
    match head {
        [0x00, b'a', b's', b'm'] => Some(Format::Wasm),
        [b'M', b'Z', _, _] => Some(Format::Windows),
        [0x7f, b'E', b'L', b'F'] => Some(Format::Linux),
        // Mach-O, 32/64-bit in either byte order, and universal binaries.
        [0xfe, 0xed, 0xfa, 0xce | 0xcf] | [0xce | 0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe] => Some(Format::MacOs),
        _ => None,
    }
}

/// Metadata for the installed list. Pumpkin keeps a plugin's name and version inside
/// the compiled code, so only the format is known without loading it.
pub fn read(path: &Path) -> JarMeta {
    let lower = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let lower = lower.strip_suffix(DEACTIVATED_SUFFIX).unwrap_or(&lower);
    JarMeta { platform: sniff(path).or_else(|| by_name(lower)).map(|f| f.id().to_string()), ..Default::default() }
}

/// Why a file can't be added as a Pumpkin plugin, if it can't.
pub fn check(path: &Path, name: &str) -> Result<(), String> {
    let Some(claimed) = by_name(&name.to_ascii_lowercase()) else {
        return Err(format!("{name} is not a Pumpkin plugin. Pumpkin loads .wasm files and native libraries (.dll, .so, .dylib)."));
    };
    let Some(actual) = sniff(path) else {
        return Err(format!("{name} is not a valid {} file.", if claimed == Format::Wasm { "WebAssembly" } else { "library" }));
    };
    if actual != claimed {
        return Err(format!("{name} is named like a {} file but contains a {} one.", claimed.os_name(), actual.os_name()));
    }
    if !actual.loads_here() {
        return Err(format!(
            "{name} is built for {}, so Pumpkin on {} can't load it. Get the {} build of the plugin, or a .wasm one.",
            actual.os_name(),
            Format::this_os().os_name(),
            Format::this_os().os_name()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(by_name("foo.wasm"), Some(Format::Wasm));
        assert_eq!(by_name("foo.dll"), Some(Format::Windows));
        assert_eq!(by_name("libfoo.so"), Some(Format::Linux));
        assert_eq!(by_name("libfoo.dylib"), Some(Format::MacOs));
        assert_eq!(by_name("foo.jar"), None);
        assert_eq!(by_name("permission_cache.json"), None);
        assert_eq!(by_magic(b"\0asm"), Some(Format::Wasm));
        assert_eq!(by_magic(b"MZ\x90\0"), Some(Format::Windows));
        assert_eq!(by_magic(b"\x7fELF"), Some(Format::Linux));
        assert_eq!(by_magic(&[0xcf, 0xfa, 0xed, 0xfe]), Some(Format::MacOs));
        assert_eq!(by_magic(b"PK\x03\x04"), None);
    }

    #[test]
    fn checks_files() {
        let dir = tempfile::tempdir().unwrap();
        let wasm = dir.path().join("hello.wasm");
        std::fs::write(&wasm, b"\0asm\x01\0\0\0").unwrap();
        assert_eq!(check(&wasm, "hello.wasm"), Ok(()));
        assert_eq!(read(&wasm).platform.as_deref(), Some("wasm"));

        let fake = dir.path().join("fake.wasm");
        std::fs::write(&fake, b"PK\x03\x04").unwrap();
        assert!(check(&fake, "fake.wasm").unwrap_err().contains("not a valid WebAssembly"));

        let jar = dir.path().join("plugin.jar");
        std::fs::write(&jar, b"PK\x03\x04").unwrap();
        assert!(check(&jar, "plugin.jar").unwrap_err().contains("not a Pumpkin plugin"));

        // A library for another OS than this one.
        let (other, bytes): (&str, &[u8]) = if cfg!(windows) { ("libx.so", b"\x7fELF") } else { ("x.dll", b"MZ\x90\0") };
        let p = dir.path().join(other);
        std::fs::write(&p, bytes).unwrap();
        assert!(check(&p, other).unwrap_err().contains("can't load it"));

        // A library for this OS.
        let (mine, bytes): (&str, &[u8]) = match Format::this_os() {
            Format::Windows => ("x.dll", b"MZ\x90\0"),
            Format::MacOs => ("libx.dylib", &[0xcf, 0xfa, 0xed, 0xfe]),
            _ => ("libx.so", b"\x7fELF"),
        };
        let p = dir.path().join(mine);
        std::fs::write(&p, bytes).unwrap();
        assert_eq!(check(&p, mine), Ok(()));
    }
}
