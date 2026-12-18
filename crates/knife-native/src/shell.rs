//! The window: server list, tasks, the selected server's header and tabs, and toasts.

use crate::app::{State, Tab, ToastKind};
use crate::dialogs;
use crate::ui::{self, Kind, Ui};
use crate::views;
use knife_core::instance::Status;
use knife_core::tasks::TaskState;
use knife_core::ServerConfig;
use rune::{col, el, row, text, Cx, El, ScrollSpec};
use rune_kit::{Toast, ToastRegion};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let u = Ui::new(s.dark(cx.system_dark()));
    let mut layer = Vec::new();
    let body = row().w_full().h_full().fill(u.p.bg).child(sidebar(s, &u, &mut layer)).child(el().w(1.0).h_full().fill(u.p.border)).child(content(s, &u, &mut layer));
    dialogs::view(s, &u, &mut layer);
    if !s.toasts.is_empty() {
        let mut region = ToastRegion::new();
        for t in &s.toasts {
            let id = t.id;
            let mut toast = Toast::new(format!("toast-{id}"), t.text.clone()).closable().on_close(move |s: &mut State| s.toasts.retain(|x| x.id != id));
            if let Some(h) = &t.hint {
                toast = toast.description(h.clone());
            }
            let mut e = toast.build(&u.k);
            if t.kind == ToastKind::Error {
                e = e.key(format!("toast-error-{id}"));
            }
            region = region.toast(e);
        }
        layer.push(region.build(&u.k));
    }
    rune_kit::root(body, layer)
}

fn subtitle(s: &State, srv: &ServerConfig) -> String {
    let rt = s.runtimes.get(&srv.id);
    match rt.map(|r| r.status).unwrap_or(Status::Stopped) {
        Status::Running => {
            let r = rt.unwrap();
            let n = r.player_count.unwrap_or(r.players.len() as u32);
            match r.max_players {
                Some(m) => format!("{n}/{m} online"),
                None => format!("{n} online"),
            }
        }
        Status::Starting => "Starting".into(),
        Status::Stopping => "Stopping".into(),
        Status::Crashed => "Crashed".into(),
        Status::Stopped => match s.tasks.iter().find(|t| t.server_id == Some(srv.id) && t.state == TaskState::Running) {
            Some(t) if !t.stage.is_empty() => t.stage.clone(),
            Some(_) => "Working".into(),
            None => format!("{} {}", srv.kind.name(), if srv.version == "latest" { "" } else { &srv.version }).trim().to_string(),
        },
    }
}

fn sidebar(s: &State, u: &Ui, layer: &mut Vec<El>) -> El {
    let add = vec![
        ui::item("New server", dialogs::open_create),
        ui::item("Import modpack", dialogs::open_modpack),
        ui::item("Import existing", dialogs::open_import),
    ];
    let head = row()
        .w_full()
        .h(48.0)
        .pl(16.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .child(text("Knife").font(u.heading()).color(u.p.text))
        .child(text("native").font(u.small()).color(u.p.accent))
        .child(el().grow(1.0))
        .child(ui::menu(u, s, layer, "add-server", "Add", add));

    let mut list = col().key("servers").w_full().gap(1.0).px(8.0);
    let count = s.servers.len();
    for (i, srv) in s.servers.iter().enumerate() {
        let id = srv.id;
        let status = s.status(id);
        let selected = s.selected == Some(id);
        let renaming = s.renaming.as_ref().filter(|(r, _)| *r == id);
        let name: El = match renaming {
            Some((_, edit)) => ui::input_submit(u, "rename-server", edit, "Name", |s| s.renaming.as_mut().map(|r| &mut r.1), State::commit_rename),
            None => text(srv.name.clone()).font(u.body()).color(if selected { u.p.text } else { u.p.muted }).max_lines(1),
        };
        let item = row()
            .key(format!("server-{id}"))
            .w_full()
            .h(44.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(6.0)
            .fill(if selected { u.p.subtle } else { u.p.sidebar })
            .hover_fill(if selected { u.p.subtle } else { u.p.hover })
            .role("button")
            .label(srv.name.clone())
            .focusable(true)
            .on_press(move |s: &mut State| {
                if s.renaming.as_ref().is_some_and(|r| r.0 != id) {
                    s.commit_rename();
                }
                s.select(id)
            })
            .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(name).child(text(subtitle(s, srv)).font(u.small()).color(u.p.faint).max_lines(1)))
            .child(ui::dot(ui::status_color(&u.p, status)));
        let active = status.is_active();
        let path = srv.path.clone();
        let name = srv.name.clone();
        let entries = vec![
            if active { ui::item_if("Stop", status != Status::Stopping, move |s| s.stop(id)) } else { ui::item("Start", move |s| s.start(id)) },
            ui::item_if("Restart", active, move |s| s.restart(id)),
            ui::Entry::Separator,
            ui::item("Rename", move |s| s.renaming = Some((id, rune::TextEdit::new(&name)))),
            ui::item_if("Duplicate", !active, move |s| s.duplicate(id)),
            ui::item_tx_if("Open folder", true, move |s, tx| ui::open_path(s, tx, &path)),
            ui::item_if("Move up", i > 0, move |s| s.move_server(id, -1)),
            ui::item_if("Move down", i + 1 < count, move |s| s.move_server(id, 1)),
            ui::Entry::Separator,
            ui::danger_item("Remove", !active, move |s| s.remove_server(id)),
        ];
        list = list.child(ui::context_menu(u, s, layer, &format!("server-menu-{id}"), item, entries));
    }
    if s.servers.is_empty() {
        list = list.child(ui::muted(u, "No servers yet").px(10.0).py(16.0));
    }

    let mut side = col().key("sidebar").w(240.0).h_full().fill(u.p.sidebar).child(head).child(list.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0));

    if let Some(up) = &s.update {
        let url = up.url.clone();
        side = side.child(
            col()
                .key("update")
                .mx(10.0)
                .mb(8.0)
                .padding(10.0)
                .gap(6.0)
                .radius(6.0)
                .fill(u.p.accent.alpha(0.12))
                .child(ui::label(u, format!("Knife {} is available", up.version)))
                .child(row().gap(6.0).child(ui::small_button_tx(u, "update-open", "Download", Kind::Primary, true, move |s, tx| dialogs::open_url(s, tx, &url))).child(ui::small_button(u, "update-dismiss", "Later", Kind::Ghost, true, |s| s.update = None))),
        );
    }

    // Tasks: downloads, installs, backups.
    let tasks: Vec<_> = s.tasks.iter().filter(|t| !t.title.is_empty()).collect();
    if !tasks.is_empty() {
        let mut box_ = col().key("tasks").w_full().px(8.0).pb(8.0).gap(6.0);
        for t in tasks {
            let id = t.id;
            let mut card = col().key(format!("task-{id}")).w_full().padding(10.0).gap(5.0).radius(6.0).fill(u.p.card);
            let mut top = row().w_full().gap(6.0).center_y();
            match t.state {
                TaskState::Failed => top = top.child(ui::dot(u.p.err)),
                TaskState::Completed => top = top.child(ui::dot(u.p.ok)),
                _ => {}
            }
            top = top.child(text(t.title.clone()).font(u.strong()).color(u.p.text).max_lines(1).grow(1.0).shrink());
            if t.state == TaskState::Running && t.cancellable {
                top = top.child(ui::small_button(u, format!("task-{id}-cancel"), "Cancel", Kind::Ghost, true, move |s| {
                    s.knife.cancel_task(id);
                }));
            } else if t.state != TaskState::Running {
                top = top.child(ui::small_button(u, format!("task-{id}-dismiss"), "Dismiss", Kind::Ghost, true, move |s| s.dismiss_task(id)));
            }
            card = card.child(top);
            match t.state {
                TaskState::Running => {
                    let mut stage = t.stage.clone();
                    if let Some(total) = t.bytes_total {
                        stage.push_str(&format!(" · {} / {}", ui::bytes(t.bytes_done), ui::bytes(total)));
                    }
                    card = card.child(ui::muted(u, stage).max_lines(1)).child(ui::progress(u, t.progress));
                }
                TaskState::Failed => {
                    if let Some(e) = &t.error {
                        card = card.child(text(e.message.clone()).font(u.small()).color(u.p.err).max_lines(4));
                    }
                }
                TaskState::Cancelled => card = card.child(ui::muted(u, "Cancelled")),
                TaskState::Completed => {}
            }
            box_ = box_.child(card);
        }
        side = side.child(box_.scroll(ScrollSpec { stick_bottom: false }).max_h(300.0));
    }

    side.child(
        row()
            .w_full()
            .h(44.0)
            .px(8.0)
            .center_y()
            .child(ui::small_button(u, "app-settings-open", "Settings", Kind::Ghost, true, dialogs::open_settings))
            .child(el().grow(1.0))
            .child(ui::muted(u, format!("v{}", s.info.version)).pr(8.0)),
    )
}

fn content(s: &State, u: &Ui, layer: &mut Vec<El>) -> El {
    let main = col().key("main").grow(1.0).shrink().h_full().min_w(0.0);
    let Some(srv) = s.server() else {
        return main.child(
            col()
                .grow(1.0)
                .center()
                .gap(12.0)
                .child(ui::heading(u, "No server selected"))
                .child(ui::muted(u, "Create a server, import a modpack, or import one you already have."))
                .child(
                    row()
                        .gap(8.0)
                        .child(ui::button(u, "empty-create", "New server", Kind::Primary, true, dialogs::open_create))
                        .child(ui::button(u, "empty-modpack", "Import modpack", Kind::Normal, true, dialogs::open_modpack))
                        .child(ui::button(u, "empty-import", "Import existing", Kind::Normal, true, dialogs::open_import)),
                ),
        );
    };
    let body = match s.tab {
        Tab::Console => views::console::view(s, u, layer, srv),
        Tab::Settings => views::settings::view(s, u, layer, srv),
        Tab::Players => views::players::view(s, u, layer, srv),
        Tab::Content => views::content::view(s, u, layer, srv),
        Tab::Network => views::network::view(s, u, layer, srv),
        Tab::Worlds => views::worlds::view(s, u, layer, srv),
        Tab::Backups => views::backups::view(s, u, layer, srv),
        Tab::Files => views::files::view(s, u, layer, srv),
    };
    main.child(header(s, u, srv)).child(ui::divider(u)).child(body)
}

fn header(s: &State, u: &Ui, srv: &ServerConfig) -> El {
    let id = srv.id;
    let status = s.status(id);
    let rt = s.runtimes.get(&id);

    let mut facts: Vec<String> = vec![format!("{} {}", srv.kind.name(), srv.version)];
    if let Some(r) = rt {
        if status == Status::Running {
            if let Some(since) = r.ready_at.or(r.started_at) {
                facts.push(format!("up {}", ui::uptime(since)));
            }
            match (r.player_count, r.max_players) {
                (Some(n), Some(m)) => facts.push(format!("{n}/{m} players")),
                (Some(n), None) => facts.push(format!("{n} players")),
                _ => {}
            }
        }
        if status == Status::Crashed {
            if let Some(exit) = &r.last_exit {
                facts.push(format!("exited with code {}", exit.code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())));
            }
        }
    }
    if let Some(st) = s.stats.get(&id) {
        facts.push(format!("CPU {:.0}%", st.cpu));
        facts.push(ui::bytes(st.memory_bytes));
    }
    if let Some(port) = s.knife.server_port(srv) {
        facts.push(format!("port {port}"));
    }

    let busy = s.busy(id);
    let mut actions = row().gap(8.0).center_y();
    if status.is_active() {
        actions = actions
            .child(ui::button(u, "restart", "Restart", Kind::Normal, status == Status::Running, move |s| s.restart(id)))
            .child(ui::button(u, "stop", "Stop", Kind::Normal, status != Status::Stopping, move |s| s.stop(id)))
            .child(ui::button(u, "kill", "Force stop", Kind::Danger, true, move |s| s.kill(id)));
    } else {
        actions = actions.child(ui::button(u, "start", "Start", Kind::Primary, !busy, move |s| s.start(id)));
    }

    let color = ui::status_color(&u.p, status);
    let tabs = Tab::for_kind(srv.kind);
    let labels: Vec<String> = tabs.iter().map(|t| t.label(srv.kind).to_string()).collect();
    let current = tabs.iter().position(|t| *t == s.tab).unwrap_or(0);
    col()
        .key("header")
        .w_full()
        .px(20.0)
        .pt(14.0)
        .pb(10.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .gap(14.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(3.0)
                        .child(
                            row()
                                .gap(10.0)
                                .center_y()
                                .child(ui::heading(u, srv.name.clone()).max_lines(1))
                                .child(
                                    row()
                                        .gap(6.0)
                                        .center_y()
                                        .px(8.0)
                                        .h(20.0)
                                        .radius(10.0)
                                        .fill(color.alpha(0.14))
                                        .child(ui::dot(color))
                                        .child(text(ui::status_label(status)).font(u.small()).color(color)),
                                ),
                        )
                        .child(ui::muted(u, facts.join("  ·  ")).max_lines(1)),
                )
                .child(actions),
        )
        .child(ui::tabs(u, "server-tabs", &labels, current, move |s, i| s.set_tab(tabs[i])))
}
