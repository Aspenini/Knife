//! Knife core: everything needed to create, configure and run Minecraft
//! servers, independent of any user interface.
//!
//! The [`Knife`] type is the entry point. Front ends subscribe to its
//! [`EventBus`] for console output, status changes and task progress.

pub mod backup_ops;
pub mod backups;
pub mod config;
pub mod console;
pub mod content;
pub mod download;
pub mod error;
pub mod events;
pub mod files;
pub mod import;
pub mod instance;
pub mod java;
pub mod kind;
mod manager;
pub mod model;
pub mod netaddr;
pub mod modpack;
pub mod ping;
pub mod players;
pub mod process;
pub mod providers;
pub mod proxy;
pub mod release;
pub mod world_ops;
pub mod worlds;
mod runtime;
pub mod store;
pub mod tasks;
pub mod version;

pub use error::{Error, Result};
pub use events::{Event, EventBus};
pub use kind::ServerKind;
pub use manager::*;
pub use model::*;

/// Total physical memory of this machine in bytes.
pub fn total_memory() -> u64 {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    sys.total_memory()
}
