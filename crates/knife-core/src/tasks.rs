//! Long-running, cancellable background operations with progress reporting.

use crate::error::{Error, Result};
use crate::events::{Event, EventBus};
use crate::model::ServerId;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSnapshot {
    pub id: Uuid,
    pub title: String,
    pub server_id: Option<ServerId>,
    pub state: TaskState,
    /// Current step, e.g. "Downloading Paper 1.21.4".
    pub stage: String,
    /// 0..=1 when known.
    pub progress: Option<f64>,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub error: Option<crate::error::ErrorInfo>,
    pub cancellable: bool,
}

struct TaskEntry {
    snapshot: TaskSnapshot,
    token: CancellationToken,
}

#[derive(Clone, Default)]
pub struct TaskManager {
    inner: Arc<Mutex<HashMap<Uuid, TaskEntry>>>,
    bus: Option<EventBus>,
}

impl TaskManager {
    pub fn new(bus: EventBus) -> Self {
        TaskManager { inner: Default::default(), bus: Some(bus) }
    }

    pub fn create(&self, title: impl Into<String>, server_id: Option<ServerId>) -> TaskHandle {
        let id = Uuid::new_v4();
        let token = CancellationToken::new();
        let snapshot = TaskSnapshot {
            id,
            title: title.into(),
            server_id,
            state: TaskState::Running,
            stage: String::new(),
            progress: None,
            bytes_done: 0,
            bytes_total: None,
            error: None,
            cancellable: true,
        };
        self.inner
            .lock()
            .unwrap()
            .insert(id, TaskEntry { snapshot: snapshot.clone(), token: token.clone() });
        if let Some(bus) = &self.bus {
            bus.emit(Event::Task(snapshot));
        }
        TaskHandle {
            id,
            token,
            manager: self.clone(),
            last_emit: Arc::new(Mutex::new(Instant::now() - Duration::from_secs(1))),
        }
    }

    pub fn cancel(&self, id: Uuid) -> bool {
        if let Some(entry) = self.inner.lock().unwrap().get(&id) {
            entry.token.cancel();
            true
        } else {
            false
        }
    }

    pub fn list(&self) -> Vec<TaskSnapshot> {
        self.inner.lock().unwrap().values().map(|e| e.snapshot.clone()).collect()
    }

    /// Remove finished tasks from the list.
    pub fn dismiss(&self, id: Uuid) {
        let mut map = self.inner.lock().unwrap();
        if map.get(&id).map(|e| e.snapshot.state != TaskState::Running).unwrap_or(false) {
            map.remove(&id);
        }
    }

    fn update(&self, id: Uuid, force: bool, f: impl FnOnce(&mut TaskSnapshot)) -> Option<TaskSnapshot> {
        let mut map = self.inner.lock().unwrap();
        let entry = map.get_mut(&id)?;
        f(&mut entry.snapshot);
        let snap = entry.snapshot.clone();
        drop(map);
        if force {
            if let Some(bus) = &self.bus {
                bus.emit(Event::Task(snap.clone()));
            }
        }
        Some(snap)
    }
}

/// Handle given to the code performing a task.
#[derive(Clone)]
pub struct TaskHandle {
    pub id: Uuid,
    token: CancellationToken,
    manager: TaskManager,
    last_emit: Arc<Mutex<Instant>>,
}

impl TaskHandle {
    /// A handle that reports nowhere; used by tests and internal callers.
    pub fn detached() -> Self {
        TaskManager::default().create("", None)
    }

    /// A handle that reports nowhere but is cancelled together with this task.
    /// Used for work running in parallel under one task (e.g. concurrent downloads).
    pub fn quiet_child(&self) -> Self {
        let mut h = Self::detached();
        h.token = self.token.child_token();
        h
    }

    pub fn token(&self) -> &CancellationToken {
        &self.token
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    pub fn check(&self) -> Result<()> {
        if self.token.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn stage(&self, stage: impl Into<String>) {
        let stage = stage.into();
        tracing::info!("task {}: {}", self.id, stage);
        self.manager.update(self.id, true, |s| {
            s.stage = stage;
            s.progress = None;
            s.bytes_done = 0;
            s.bytes_total = None;
        });
    }

    pub fn set_cancellable(&self, cancellable: bool) {
        self.manager.update(self.id, true, |s| s.cancellable = cancellable);
    }

    /// Report byte progress. Events are throttled to ~10/s.
    pub fn bytes(&self, done: u64, total: Option<u64>) {
        let force = {
            let mut last = self.last_emit.lock().unwrap();
            let due = last.elapsed() >= Duration::from_millis(100) || Some(done) == total;
            if due {
                *last = Instant::now();
            }
            due
        };
        self.manager.update(self.id, force, |s| {
            s.bytes_done = done;
            s.bytes_total = total;
            s.progress = total.filter(|t| *t > 0).map(|t| (done as f64 / t as f64).min(1.0));
        });
    }

    pub fn fraction(&self, progress: f64) {
        self.manager.update(self.id, true, |s| s.progress = Some(progress.clamp(0.0, 1.0)));
    }

    pub fn finish<T>(&self, result: &Result<T>) {
        self.manager.update(self.id, true, |s| {
            s.cancellable = false;
            match result {
                Ok(_) => {
                    s.state = TaskState::Completed;
                    s.progress = Some(1.0);
                }
                Err(Error::Cancelled) => s.state = TaskState::Cancelled,
                Err(e) => {
                    s.state = TaskState::Failed;
                    s.error = Some(e.into());
                }
            }
        });
    }
}
