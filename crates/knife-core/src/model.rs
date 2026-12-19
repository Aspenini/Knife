use crate::kind::ServerKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

pub type ServerId = Uuid;

/// How the server process is launched, relative to the server directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum LaunchTarget {
    /// `java -jar <file>`
    Jar { file: String },
    /// `java @<file>` (modern Forge / NeoForge argument files)
    ArgsFile { file: String },
    /// A native executable run directly, without Java (Pumpkin).
    Native { file: String },
}

impl LaunchTarget {
    /// The file the target launches, relative to the server directory.
    pub fn file(&self) -> &str {
        match self {
            LaunchTarget::Jar { file } | LaunchTarget::ArgsFile { file } | LaunchTarget::Native { file } => file,
        }
    }
}

impl Default for LaunchTarget {
    fn default() -> Self {
        LaunchTarget::Jar { file: "server.jar".into() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum JavaChoice {
    /// Pick the best installed or managed runtime for the server's version.
    #[default]
    Auto,
    /// Use a specific Java executable.
    Custom { path: PathBuf },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduledAction {
    Start,
    Stop,
    Restart,
    Backup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleEntry {
    pub id: Uuid,
    pub enabled: bool,
    pub action: ScheduledAction,
    /// Local time, 24h.
    pub hour: u8,
    pub minute: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JvmSettings {
    pub java: JavaChoice,
    pub min_memory_mb: u32,
    pub max_memory_mb: u32,
    /// Additional JVM arguments, one per entry.
    pub extra_args: Vec<String>,
    /// Use the recommended G1 garbage collector tuning.
    pub optimized_flags: bool,
}

impl Default for JvmSettings {
    fn default() -> Self {
        JvmSettings {
            java: JavaChoice::Auto,
            min_memory_mb: 1024,
            max_memory_mb: 4096,
            extra_args: Vec::new(),
            optimized_flags: true,
        }
    }
}

/// A backend server that belongs to a proxy network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkMember {
    /// Name of the server inside the proxy configuration.
    pub name: String,
    /// Knife server, when the backend is managed by Knife.
    pub server_id: Option<ServerId>,
    /// Address used when the backend is not managed by Knife.
    pub address: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ForwardingMode {
    None,
    Legacy,
    #[default]
    Modern,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSettings {
    pub members: Vec<NetworkMember>,
    pub forwarding: ForwardingMode,
    /// Start every managed backend before the proxy, and stop them after it.
    pub manage_backends: bool,
}

/// A server registered with Knife. Persisted in `servers.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub id: ServerId,
    pub name: String,
    pub path: PathBuf,
    pub kind: ServerKind,
    /// Minecraft version (or proxy version).
    pub version: String,
    /// Loader version for Fabric / Forge / NeoForge, build number for Paper.
    #[serde(default)]
    pub build: Option<String>,
    #[serde(default)]
    pub launch: LaunchTarget,
    #[serde(default)]
    pub jvm: JvmSettings,
    /// Extra arguments passed to the server after the jar.
    #[serde(default)]
    pub server_args: Vec<String>,
    /// Start this server when Knife opens.
    #[serde(default)]
    pub auto_start: bool,
    /// Restart automatically after a crash.
    #[serde(default)]
    pub restart_on_crash: bool,
    #[serde(default)]
    pub schedule: Vec<ScheduleEntry>,
    #[serde(default)]
    pub network: Option<NetworkSettings>,
    /// Required Java major version, recorded at install time.
    #[serde(default)]
    pub java_major: Option<u32>,
    pub created_at: DateTime<Utc>,
    /// The server was imported rather than created by Knife.
    #[serde(default)]
    pub imported: bool,
    /// Sidebar order.
    #[serde(default)]
    pub order: i64,
    /// Worlds created in Knife that the server has not generated yet.
    #[serde(default)]
    pub pending_worlds: Vec<crate::worlds::PendingWorld>,
    #[serde(default)]
    pub backup: crate::backups::BackupSettings,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

/// Application settings. Persisted in `settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub theme: Theme,
    /// Folder new servers are created in.
    pub servers_dir: PathBuf,
    pub default_memory_mb: u32,
    /// Lines of console history kept per server.
    pub console_history: usize,
    /// Seconds to wait for a graceful stop before the process is terminated.
    pub stop_timeout_secs: u64,
    /// Download a matching Java runtime when no installed one is compatible.
    pub auto_download_java: bool,
    pub check_for_updates: bool,
    /// Show snapshots and pre-releases in version lists.
    pub show_snapshots: bool,
    /// Where backups are stored. Empty means `<data folder>/backups`.
    pub backups_dir: PathBuf,
    /// Closing the window hides it to the tray; servers keep running.
    pub close_to_tray: bool,
    /// Look up the internet connection's public address (from a public IP service)
    /// to show next to each server's address.
    pub public_address: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            theme: Theme::System,
            servers_dir: PathBuf::new(),
            default_memory_mb: 4096,
            console_history: 5000,
            stop_timeout_secs: 90,
            auto_download_java: true,
            check_for_updates: true,
            show_snapshots: false,
            backups_dir: PathBuf::new(),
            close_to_tray: false,
            public_address: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_without_close_to_tray_default_to_off() {
        let s: AppSettings = serde_json::from_str(r#"{"theme":"dark","autoDownloadJava":false}"#).unwrap();
        assert!(!s.close_to_tray);
        assert!(!s.public_address, "no lookups unless turned on");
        assert!(!s.auto_download_java);
        let s: AppSettings = serde_json::from_str(r#"{"closeToTray":true}"#).unwrap();
        assert!(s.close_to_tray);
    }
}
