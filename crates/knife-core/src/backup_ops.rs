//! Backups on [`Knife`]: taking them (also from a running server), listing,
//! restoring, deleting and retention.

use crate::backups::{self, BackupInfo, BackupReason, BackupScope, BackupSettings, ScheduledScope};
use crate::error::{Error, Result};
use crate::instance::Status;
use crate::manager::Knife;
use crate::model::*;
use crate::tasks::TaskHandle;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupsView {
    pub backups: Vec<BackupInfo>,
    /// Folder this server's backups are stored in.
    pub dir: PathBuf,
    pub settings: BackupSettings,
    pub running: bool,
    /// Sum of all backup files.
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBackup {
    pub scope: BackupScope,
    #[serde(default)]
    pub note: String,
}

impl Knife {
    pub fn backups_root(&self) -> PathBuf {
        let s = self.settings();
        if s.backups_dir.as_os_str().is_empty() {
            self.paths().root.join("backups")
        } else {
            s.backups_dir
        }
    }

    pub fn backups(&self, id: ServerId) -> Result<BackupsView> {
        let cfg = self.server(id)?;
        let dir = backups::server_dir(&self.backups_root(), id);
        let list = backups::list(&dir);
        Ok(BackupsView {
            total_bytes: list.iter().map(|b| b.size).sum(),
            backups: list,
            dir,
            settings: cfg.backup.clone(),
            running: self.instance(id).status().is_active(),
        })
    }

    pub fn set_backup_settings(&self, id: ServerId, settings: BackupSettings) -> Result<BackupsView> {
        if settings.keep > 1000 {
            return Err(Error::validation("Keep", "must be 1000 or fewer"));
        }
        self.modify(id, |c| {
            c.backup = settings;
            Ok(())
        })?;
        backups::prune(&backups::server_dir(&self.backups_root(), id), self.server(id)?.backup.keep);
        self.backups(id)
    }

    /// Start a backup. Returns the task id.
    pub fn create_backup(self: &Arc<Self>, id: ServerId, req: CreateBackup) -> Result<Uuid> {
        self.start_backup(id, req.scope, req.note, BackupReason::Manual)
    }

    pub(crate) fn start_backup(self: &Arc<Self>, id: ServerId, scope: BackupScope, note: String, reason: BackupReason) -> Result<Uuid> {
        let cfg = self.server(id)?;
        if note.len() > 500 || note.contains(['\n', '\r']) {
            return Err(Error::validation("Note", "must be a single line of up to 500 characters"));
        }
        if let BackupScope::Worlds { names } = &scope {
            if names.is_empty() || names.iter().any(|n| n.contains(['/', '\\']) || n == ".." || n.is_empty()) {
                return Err(Error::validation("Worlds", "choose at least one world"));
            }
        }
        if self.busy.lock().unwrap().contains(&id) {
            return Err(Error::Other("The server is busy with another operation.".into()));
        }
        let entries = backups::entries_for(&cfg.path, &scope)?;
        let what = match &scope {
            BackupScope::Full => "server".to_string(),
            BackupScope::Worlds { names } if names.len() == 1 => format!("world {}", names[0]),
            BackupScope::Worlds { .. } => "worlds".to_string(),
        };
        let task = self.tasks.create(format!("Backing up {} ({what})", cfg.name), Some(id));
        let task_id = task.id;
        let me = self.clone();
        tokio::spawn(async move {
            let r = me.run_backup(&cfg, scope, entries, note, reason, &task).await;
            if let Err(e) = &r {
                me.instance(id).system_line(format!("Backup failed: {e}"));
            }
            task.finish(&r.map(|_| ()));
        });
        Ok(task_id)
    }

    async fn run_backup(self: &Arc<Self>, cfg: &ServerConfig, scope: BackupScope, entries: Vec<String>, note: String, reason: BackupReason, task: &TaskHandle) -> Result<BackupInfo> {
        let id = cfg.id;
        let inst = self.instance(id);
        let running = inst.status() == Status::Running && !cfg.kind.is_proxy();
        let stopped = !inst.status().is_active();
        if stopped {
            // Nothing may start the server while its files are read.
            self.busy.lock().unwrap().insert(id);
        } else if !running && !cfg.kind.is_proxy() {
            return Err(Error::Other("Wait until the server has finished starting or stopping.".into()));
        }
        let now = chrono::Utc::now();
        let mut info = BackupInfo {
            id: backups::new_id(now, reason),
            server_id: id,
            server_name: cfg.name.clone(),
            created_at: now,
            scope,
            reason,
            note,
            kind: cfg.kind,
            version: cfg.version.clone(),
            entries,
            files: 0,
            original_bytes: 0,
            size: 0,
            path: PathBuf::new(),
        };
        let dir = backups::server_dir(&self.backups_root(), id);
        let zip = dir.join(format!("{}.zip", info.id));

        if running {
            // Flush the world to disk and keep the server from writing to it
            // while the files are copied.
            task.stage("Saving the world");
            inst.system_line("Backup started: saving is paused until it finishes");
            let from = inst.console().last().map(|l| l.seq).unwrap_or(0);
            inst.send("save-off")?;
            inst.send("save-all flush")?;
            let deadline = Instant::now() + Duration::from_secs(120);
            loop {
                let saved = inst.console().iter().any(|l| l.seq > from && !l.system && (l.text.contains("Saved the game") || l.text.contains("Saved the world")));
                if saved || inst.status() != Status::Running {
                    break;
                }
                if Instant::now() > deadline {
                    let _ = inst.send("save-on");
                    return Err(Error::other("The server did not confirm the save within two minutes"));
                }
                if task.check().is_err() {
                    let _ = inst.send("save-on");
                    return Err(Error::Cancelled);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }

        task.stage("Writing backup");
        let server_dir = cfg.path.clone();
        let t = task.clone();
        let result = tokio::task::spawn_blocking(move || backups::write(&server_dir, &zip, &mut info, &t).map(|_| info))
            .await
            .map_err(|e| Error::other(e.to_string()))
            .and_then(|r| r);

        if running && inst.status() == Status::Running {
            let _ = inst.send("save-on");
        }
        if stopped {
            self.busy.lock().unwrap().remove(&id);
        }
        let info = result?;
        if running {
            inst.system_line(format!("Backup finished ({} files)", info.files));
        }
        if reason.automatic() {
            let keep = self.server(id).map(|c| c.backup.keep).unwrap_or(10);
            backups::prune(&dir, keep);
        }
        Ok(info)
    }

    /// Restore a backup. The server must be stopped. With `safety_backup`,
    /// the current state of the same files is backed up first.
    pub fn restore_backup(self: &Arc<Self>, id: ServerId, backup_id: &str, safety_backup: bool) -> Result<Uuid> {
        backups::check_id(backup_id)?;
        let cfg = self.server(id)?;
        self.ensure_stopped(id)?;
        let dir = backups::server_dir(&self.backups_root(), id);
        let info = backups::list(&dir).into_iter().find(|b| b.id == backup_id).ok_or_else(|| Error::other("This backup no longer exists"))?;
        let task = self.tasks.create(format!("Restoring {} from backup", cfg.name), Some(id));
        let task_id = task.id;
        self.busy.lock().unwrap().insert(id);
        let me = self.clone();
        tokio::spawn(async move {
            let r: Result<()> = async {
                if safety_backup {
                    task.stage("Backing up the current state");
                    // Nothing to save when, for example, the worlds were deleted.
                    let entries = backups::entries_for(&cfg.path, &info.scope).unwrap_or_default();
                    if !entries.is_empty() {
                        let now = chrono::Utc::now();
                        let mut safety = BackupInfo {
                            id: backups::new_id(now, BackupReason::BeforeRestore),
                            created_at: now,
                            reason: BackupReason::BeforeRestore,
                            note: format!("Before restoring the backup from {}", info.created_at.format("%Y-%m-%d %H:%M UTC")),
                            entries,
                            kind: cfg.kind,
                            version: cfg.version.clone(),
                            server_name: cfg.name.clone(),
                            ..info.clone()
                        };
                        let zip = dir.join(format!("{}.zip", safety.id));
                        let (src, t) = (cfg.path.clone(), task.clone());
                        tokio::task::spawn_blocking(move || backups::write(&src, &zip, &mut safety, &t)).await.map_err(|e| Error::other(e.to_string()))??;
                    }
                }
                let (src, zip, inf, t) = (cfg.path.clone(), info.path.clone(), info.clone(), task.clone());
                tokio::task::spawn_blocking(move || backups::restore(&src, &zip, &inf, &t)).await.map_err(|e| Error::other(e.to_string()))??;
                if info.kind != cfg.kind || info.version != cfg.version {
                    me.instance(id).system_line(format!(
                        "Restored a backup taken on {} {}; the server now runs {} {}.",
                        info.kind.name(),
                        info.version,
                        cfg.kind.name(),
                        cfg.version
                    ));
                }
                Ok(())
            }
            .await;
            me.busy.lock().unwrap().remove(&id);
            if r.is_ok() {
                let keep = me.server(id).map(|c| c.backup.keep).unwrap_or(10);
                backups::prune(&dir, keep);
            }
            task.finish(&r);
        });
        Ok(task_id)
    }

    pub fn delete_backup(&self, id: ServerId, backup_id: &str) -> Result<BackupsView> {
        self.server(id)?;
        backups::delete(&backups::server_dir(&self.backups_root(), id), backup_id)?;
        self.backups(id)
    }

    /// A scheduled backup, using the server's backup settings.
    pub(crate) fn scheduled_backup(self: &Arc<Self>, id: ServerId) -> Result<Uuid> {
        let cfg = self.server(id)?;
        let scope = match (cfg.backup.scheduled_scope, cfg.kind.is_proxy()) {
            (ScheduledScope::ActiveWorld, false) => BackupScope::Worlds { names: vec![crate::world_ops::active_world(&cfg.path)] },
            _ => BackupScope::Full,
        };
        self.start_backup(id, scope, String::new(), BackupReason::Scheduled)
    }
}
