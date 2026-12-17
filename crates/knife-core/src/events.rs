use crate::instance::RuntimeSnapshot;
use crate::model::{ServerConfig, ServerId};
use crate::tasks::TaskSnapshot;
use serde::Serialize;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleLine {
    pub seq: u64,
    pub text: String,
    /// `true` for lines Knife itself wrote (status messages, echoed commands).
    pub system: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStats {
    pub id: ServerId,
    /// Percentage of total system CPU.
    pub cpu: f32,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    #[serde(rename_all = "camelCase")]
    Console { id: ServerId, lines: Vec<ConsoleLine> },
    #[serde(rename_all = "camelCase")]
    ConsoleCleared { id: ServerId },
    Runtime(RuntimeSnapshot),
    Stats { stats: Vec<ServerStats> },
    Task(TaskSnapshot),
    ServerUpdated(Box<ServerConfig>),
    #[serde(rename_all = "camelCase")]
    ServerRemoved { id: ServerId },
    /// A list file (ops, whitelist, bans) changed on disk.
    #[serde(rename_all = "camelCase")]
    PlayersChanged { id: ServerId },
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Event>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(4096);
        EventBus { tx }
    }

    pub fn emit(&self, event: Event) {
        // No subscribers is not an error.
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
}
