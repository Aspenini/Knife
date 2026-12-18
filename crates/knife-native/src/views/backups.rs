//! Backups: taking, restoring and pruning zip backups of a server or some of its worlds.

use crate::app::{Confirm, State, Tab};
use crate::ui::{self, Kind, Ui};
use knife_core::backup_ops::{BackupsView, CreateBackup};
use knife_core::backups::{BackupInfo, BackupReason, BackupScope, BackupSettings, ScheduledScope};
use knife_core::tasks::TaskState;
use knife_core::world_ops::WorldsView;
use knife_core::{ScheduledAction, ServerConfig, ServerId};
use rune::{col, el, row, El, ScrollSpec, TextEdit};

pub struct CreateForm {
    pub full: bool,
    pub worlds: Option<WorldsView>,
    pub picked: Vec<String>,
    pub note: TextEdit,
    pub error: Option<String>,
    pub starting: bool,
}

pub struct BackupsUi {
    pub id: Option<ServerId>,
    pub view: Option<BackupsView>,
    pub keep: TextEdit,
    pub create: Option<CreateForm>,
}

impl Default for BackupsUi {
    fn default() -> Self {
        BackupsUi { id: None, view: None, keep: TextEdit::new("10"), create: None }
    }
}

pub fn load(s: &mut State, id: ServerId) {
    s.backups_ui.id = Some(id);
    s.call(move |k| k.backups(id), move |s, v| shown(s, id, v));
}

fn shown(s: &mut State, id: ServerId, v: BackupsView) {
    if s.backups_ui.id == Some(id) {
        s.backups_ui.keep = TextEdit::new(v.settings.keep.to_string());
        s.backups_ui.view = Some(v);
    }
}

fn save_settings(s: &mut State, id: ServerId, settings: BackupSettings) {
    s.call(move |k| k.set_backup_settings(id, settings), move |s, v| shown(s, id, v));
}

fn open_create(s: &mut State, id: ServerId, proxy: bool) {
    s.backups_ui.create = Some(CreateForm { full: true, worlds: None, picked: Vec::new(), note: TextEdit::new(""), error: None, starting: false });
    if !proxy {
        s.call(move |k| k.worlds(id), |s, w| {
            if let Some(f) = s.backups_ui.create.as_mut() {
                f.picked = w.worlds.iter().filter(|x| x.active && x.generated).map(|x| x.name.clone()).collect();
                f.worlds = Some(w);
            }
        });
    }
}

fn create(s: &mut State) {
    let Some(id) = s.backups_ui.id else { return };
    let Some(f) = s.backups_ui.create.as_mut() else { return };
    let req = CreateBackup {
        scope: if f.full { BackupScope::Full } else { BackupScope::Worlds { names: f.picked.clone() } },
        note: f.note.text.trim().to_string(),
    };
    f.starting = true;
    f.error = None;
    let k = s.knife.clone();
    s.spawn_with(crate::app::blocking(move || k.create_backup(id, req)), |s, r| match r {
        Ok(task) => {
            s.backups_ui.create = None;
            s.when_done(task, |s, t| {
                if t.state == TaskState::Completed {
                    s.success("Backup created")
                }
            });
        }
        Err(e) => {
            if let Some(f) = s.backups_ui.create.as_mut() {
                f.starting = false;
                f.error = Some(e.to_string());
            }
        }
    });
}

fn scope_label(b: &BackupInfo) -> String {
    match &b.scope {
        BackupScope::Full => "Full server".into(),
        BackupScope::Worlds { names } if names.len() == 1 => names[0].clone(),
        BackupScope::Worlds { names } => format!("{} worlds", names.len()),
    }
}

fn restore(s: &mut State, srv: &ServerConfig, b: &BackupInfo) {
    let what = match &b.scope {
        BackupScope::Full => "the whole server folder".to_string(),
        BackupScope::Worlds { names } if names.len() == 1 => format!("the world {}", names[0]),
        BackupScope::Worlds { names } => format!("the worlds {}", names.join(", ")),
    };
    let mut body = format!("This replaces {what} with the backup from {}.", ui::local_time(b.created_at));
    body.push_str(if matches!(b.scope, BackupScope::Full) { " Files added since then are removed; logs are kept." } else { " Everything else is left as it is." });
    if b.kind != srv.kind || b.version != srv.version {
        body.push_str(&format!(" The backup was taken on {} {}; the server now runs {} {}.", b.kind.name(), b.version, srv.kind.name(), srv.version));
    }
    let (id, bid) = (srv.id, b.id.clone());
    s.ask(
        Confirm::new("Restore this backup?", body, "Restore", move |s, safety| {
            s.call_task(
                move |k| k.restore_backup(id, &bid, safety),
                |s, t| {
                    if t.state == TaskState::Completed {
                        s.success("Backup restored")
                    }
                },
            )
        })
        .danger()
        .option("Back up the current state first", true),
    );
}

fn remove(s: &mut State, id: ServerId, b: &BackupInfo) {
    let bid = b.id.clone();
    s.ask(
        Confirm::new(
            "Delete this backup?",
            format!("The backup from {} ({}) is permanently deleted. This cannot be undone.", ui::local_time(b.created_at), ui::bytes(b.size)),
            "Delete",
            move |s, _| s.call(move |k| k.delete_backup(id, &bid), move |s, v| shown(s, id, v)),
        )
        .danger(),
    );
}

fn day(t: chrono::DateTime<chrono::Utc>) -> String {
    let d = t.with_timezone(&chrono::Local).date_naive();
    let today = chrono::Local::now().date_naive();
    if d == today {
        "Today".into()
    } else if Some(d) == today.pred_opt() {
        "Yesterday".into()
    } else {
        d.format("%a, %-d %b %Y").to_string()
    }
}

pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig) -> El {
    let id = srv.id;
    let proxy = srv.kind.is_proxy();
    let b = &s.backups_ui;
    let Some(v) = &b.view else { return ui::empty(u, "Loading...") };
    let working = s.busy(id);
    let scheduled = srv.schedule.iter().any(|e| e.enabled && e.action == ScheduledAction::Backup);

    let mut page = col().w_full().max_w(820.0).px(28.0).py(22.0).gap(8.0);
    page = page.child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .gap(2.0)
                    .child(ui::heading(u, "Backups"))
                    .child(ui::muted(u, format!("{} backup{} · {} · stored in {}", v.backups.len(), if v.backups.len() == 1 { "" } else { "s" }, ui::bytes(v.total_bytes), v.dir.display())).max_lines(1).elide_middle()),
            )
            .child(ui::small_button_tx(u, "backups-folder", "Open folder", Kind::Ghost, true, {
                let dir = v.dir.clone();
                move |s, tx| {
                    let _ = std::fs::create_dir_all(&dir);
                    ui::open_path(s, tx, &dir)
                }
            }))
            .child(ui::button(u, "backup-now", if v.running || working { "Working..." } else { "Back up now" }, Kind::Primary, !v.running && !working, move |s| open_create(s, id, proxy))),
    );

    // Settings.
    let settings = v.settings.clone();
    let keep_ok = b.keep.text.trim().parse::<u32>().ok().filter(|n| *n >= 1);
    let keep_changed = keep_ok.is_some_and(|n| n != settings.keep);
    let s2 = settings.clone();
    page = page.child(ui::setting(
        u,
        "Keep automatic backups",
        Some("Older scheduled and before-restore backups are deleted beyond this many. Manual backups are kept until you delete them."),
        row()
            .gap(8.0)
            .center_y()
            .child(ui::input(u, "backup-keep", &b.keep, "10", |s| Some(&mut s.backups_ui.keep)).w(80.0))
            .child(ui::small_button(u, "backup-keep-save", "Save", Kind::Normal, keep_changed, move |s| {
                if let Some(keep) = s.backups_ui.keep.text.trim().parse::<u32>().ok().filter(|n| *n >= 1) {
                    save_settings(s, id, BackupSettings { keep, ..s2.clone() })
                }
            })),
    ));
    if !proxy {
        let cur = match settings.scheduled_scope {
            ScheduledScope::Full => "full",
            ScheduledScope::ActiveWorld => "world",
        };
        let s3 = settings.clone();
        page = page.child(ui::setting(
            u,
            "Scheduled backups include",
            None,
            ui::select(u, s, layer, "scheduled-scope", &ui::opts([("full", "The whole server"), ("world", "The active world")]), Some(cur), 200.0, move |s, val| {
                save_settings(s, id, BackupSettings { scheduled_scope: if val == "world" { ScheduledScope::ActiveWorld } else { ScheduledScope::Full }, ..s3.clone() })
            }),
        ));
    }
    page = page.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(ui::muted(u, if scheduled { "Backups are scheduled for this server." } else { "No backups are scheduled. Add a daily backup in Settings, Automation." }).grow(1.0).shrink())
            .child(ui::small_button(u, "backup-schedule", "Schedule", Kind::Ghost, true, |s| {
                s.set_tab(Tab::Settings);
                if let Some(f) = s.settings_ui.as_mut() {
                    f.page = crate::views::settings::Page::Automation
                }
            })),
    );
    page = page.child(ui::divider(u).mt(6.0));

    if v.backups.is_empty() {
        page = page.child(ui::empty(u, "No backups yet"));
    }
    let mut last_day = String::new();
    for (i, bk) in v.backups.iter().enumerate() {
        let d = day(bk.created_at);
        if d != last_day {
            page = page.child(ui::caption(u, &d).mt(10.0));
            last_day = d;
        }
        let reason = match bk.reason {
            BackupReason::Manual => "Manual",
            BackupReason::Scheduled => "Scheduled",
            BackupReason::BeforeRestore => "Before restore",
        };
        let mut meta = vec![reason.to_string(), ui::bytes(bk.size), format!("{} {}", bk.kind.name(), bk.version)];
        if !bk.note.is_empty() {
            meta.insert(0, bk.note.clone());
        }
        let (b1, b2) = (bk.clone(), bk.clone());
        let srv1 = srv.clone();
        let path = bk.path.clone();
        let entries = vec![ui::item_tx_if("Show in folder", true, move |s, tx| ui::reveal_path(s, tx, &path)), ui::Entry::Separator, ui::danger_item("Delete", true, move |s| remove(s, id, &b2))];
        page = page.child(
            row()
                .key(format!("backup-{i}"))
                .w_full()
                .min_h(52.0)
                .py(6.0)
                .gap(12.0)
                .center_y()
                .child(ui::label(u, bk.created_at.with_timezone(&chrono::Local).format("%H:%M").to_string()).w(48.0))
                .child(col().grow(1.0).shrink().gap(1.0).child(ui::label(u, scope_label(bk))).child(ui::muted(u, meta.join(" · "))))
                .child(ui::small_button(u, format!("backup-{i}-restore"), "Restore", Kind::Normal, s.stopped(id) && !working, move |s| restore(s, &srv1, &b1)))
                .child(ui::menu(u, s, layer, &format!("backup-{i}-menu"), "More", entries)),
        );
    }
    if !s.stopped(id) && !v.backups.is_empty() {
        page = page.child(ui::muted(u, "Stop the server to restore a backup.").mt(6.0));
    }

    if let Some(f) = &b.create {
        create_dialog(u, layer, f, proxy);
    }
    page.scroll(ScrollSpec { stick_bottom: false }).w_full().grow(1.0).shrink().min_h(0.0)
}

fn create_dialog(u: &Ui, layer: &mut Vec<El>, f: &CreateForm, proxy: bool) {
    let mut b = col().w_full().gap(8.0);
    if !proxy {
        b = b.child(ui::tabs(u, "backup-scope", &["Whole server".to_string(), "Worlds".to_string()], if f.full { 0 } else { 1 }, |s, i| {
            if let Some(f) = s.backups_ui.create.as_mut() {
                f.full = i == 0
            }
        }));
    }
    if f.full {
        b = b.child(ui::muted(u, "Everything in the server folder except logs, caches and crash reports."));
    } else {
        match &f.worlds {
            None => b = b.child(ui::muted(u, "Loading worlds...")),
            Some(w) => {
                for (i, x) in w.worlds.iter().filter(|x| x.generated).enumerate() {
                    let on = f.picked.contains(&x.name);
                    let name = x.name.clone();
                    b = b.child(ui::checkbox(u, format!("backup-world-{i}"), on, &format!("{}  ({})", x.name, ui::bytes(x.size)), move |s| {
                        if let Some(f) = s.backups_ui.create.as_mut() {
                            if on {
                                f.picked.retain(|n| *n != name);
                            } else {
                                f.picked.push(name.clone());
                            }
                        }
                    }));
                }
            }
        }
    }
    b = b.child(ui::setting_stacked(u, "Note", None, ui::input(u, "backup-note", &f.note, "Optional, e.g. before updating plugins", |s| s.backups_ui.create.as_mut().map(|f| &mut f.note)).w_full()));
    if let Some(e) = &f.error {
        b = b.child(ui::note(u, u.p.err, e.clone()));
    }
    let ready = !f.starting && (f.full || !f.picked.is_empty());
    let footer = row()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(ui::button(u, "backup-cancel", "Cancel", Kind::Ghost, true, |s| s.backups_ui.create = None))
        .child(ui::button(u, "backup-create", "Back up", Kind::Primary, ready, create));
    ui::dialog("backup-create-dialog", "Back up now").width(460.0).open(true).on_close(|s: &mut State| s.backups_ui.create = None).child(b).footer(footer).build(&u.k, layer);
}
