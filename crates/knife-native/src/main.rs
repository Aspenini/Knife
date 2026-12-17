//! Experimental native frontend for Knife, built with Rune (a GPU-rendered Rust UI).
//!
//! It talks to `knife-core` directly, in the same process: no IPC, no web view.
//! Knife's event bus is forwarded to the UI thread with `AppHandle::update`.
//!
//! Covered so far: the server list, start/stop/restart/force stop, live stats and the
//! console with command input. Everything else is still in the Tauri app.
//!
//! ```sh
//! cargo run -p knife-native
//! # render headless with demo data (no servers needed):
//! cargo run -p knife-native -- --snap target/knife-native.png --scene demo
//! ```
//!
//! Set `KNIFE_DATA_DIR` to use another data folder. By default it uses the Tauri app's, so
//! both show the same servers; don't run the two at the same time.

#![forbid(unsafe_code)]

use knife_core::console::strip_ansi;
use knife_core::events::{ConsoleLine, Event, ServerStats};
use knife_core::instance::{RuntimeSnapshot, Status};
use knife_core::tasks::{TaskSnapshot, TaskState};
use knife_core::{Knife, ServerConfig, ServerId};
use rune::tok::{self, type_, Theme};
use rune::{col, el, hex, row, text, text_input, App, AppHandle, AppSpec, Color, Cx, El, ScrollSpec, TextEdit};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Console lines kept per server in the UI.
const CONSOLE_KEEP: usize = 2000;
/// Console lines drawn (the newest).
const CONSOLE_SHOW: usize = 400;

struct State {
    knife: Arc<Knife>,
    rt: tokio::runtime::Handle,
    handle: Option<AppHandle<State>>,
    servers: Vec<ServerConfig>,
    runtimes: HashMap<ServerId, RuntimeSnapshot>,
    stats: HashMap<ServerId, ServerStats>,
    console: HashMap<ServerId, Vec<ConsoleLine>>,
    tasks: Vec<TaskSnapshot>,
    selected: Option<ServerId>,
    command: TextEdit,
    /// Shown as a banner until dismissed.
    error: Option<String>,
}

impl State {
    fn new(knife: Arc<Knife>, rt: tokio::runtime::Handle) -> Self {
        let mut servers = knife.servers();
        servers.sort_by_key(|s| s.order);
        let runtimes = servers.iter().map(|s| (s.id, knife.runtime(s.id))).collect();
        let mut s = State {
            selected: servers.first().map(|s| s.id),
            knife,
            rt,
            handle: None,
            servers,
            runtimes,
            stats: HashMap::new(),
            console: HashMap::new(),
            tasks: Vec::new(),
            command: TextEdit::new(""),
            error: None,
        };
        if let Some(id) = s.selected {
            s.select(id);
        }
        s
    }

    fn select(&mut self, id: ServerId) {
        self.selected = Some(id);
        if !self.console.contains_key(&id) {
            let lines = self.knife.console(id);
            self.console.insert(id, lines);
        }
    }

    fn server(&self) -> Option<&ServerConfig> {
        self.selected.and_then(|id| self.servers.iter().find(|s| s.id == id))
    }

    fn status(&self, id: ServerId) -> Status {
        self.runtimes.get(&id).map(|r| r.status).unwrap_or(Status::Stopped)
    }

    /// Apply one event from Knife's bus. Returns whether anything the view reads changed.
    fn apply(&mut self, ev: Event) -> bool {
        match ev {
            Event::Console { id, lines } => {
                if let Some(buf) = self.console.get_mut(&id) {
                    // Lines already loaded with `Knife::console` may arrive again as events.
                    let last = buf.last().map(|l| l.seq);
                    buf.extend(lines.into_iter().filter(|l| last.is_none_or(|last| l.seq > last)));
                    if buf.len() > CONSOLE_KEEP {
                        buf.drain(..buf.len() - CONSOLE_KEEP);
                    }
                    Some(id) == self.selected
                } else {
                    false
                }
            }
            Event::ConsoleCleared { id } => {
                self.console.insert(id, Vec::new());
                Some(id) == self.selected
            }
            Event::Runtime(snap) => {
                if !snap.status.is_active() {
                    self.stats.remove(&snap.id);
                }
                self.runtimes.insert(snap.id, snap);
                true
            }
            Event::Stats { stats } => {
                for st in stats {
                    self.stats.insert(st.id, st);
                }
                true
            }
            Event::Task(task) => {
                if task.state == TaskState::Failed {
                    if let Some(e) = &task.error {
                        self.error = Some(format!("{} failed: {}", task.title, e.message));
                    }
                }
                self.tasks.retain(|t| t.id != task.id);
                if task.state == TaskState::Running {
                    self.tasks.push(task);
                }
                true
            }
            Event::ServerUpdated(cfg) => {
                match self.servers.iter_mut().find(|s| s.id == cfg.id) {
                    Some(s) => *s = *cfg,
                    None => self.servers.push(*cfg),
                }
                self.servers.sort_by_key(|s| s.order);
                true
            }
            Event::ServerRemoved { id } => {
                self.servers.retain(|s| s.id != id);
                self.runtimes.remove(&id);
                self.console.remove(&id);
                if self.selected == Some(id) {
                    self.selected = self.servers.first().map(|s| s.id);
                }
                true
            }
            Event::PlayersChanged { .. } => false,
        }
    }

    /// Re-read everything (after missing events).
    fn resync(&mut self) {
        let mut servers = self.knife.servers();
        servers.sort_by_key(|s| s.order);
        self.runtimes = servers.iter().map(|s| (s.id, self.knife.runtime(s.id))).collect();
        self.servers = servers;
        let ids: Vec<ServerId> = self.console.keys().copied().collect();
        for id in ids {
            self.console.insert(id, self.knife.console(id));
        }
        self.tasks = self.knife.tasks().into_iter().filter(|t| t.state == TaskState::Running).collect();
    }

    fn report(&self, r: knife_core::Result<()>) {
        if let (Err(e), Some(h)) = (r, &self.handle) {
            let msg = e.to_string();
            h.update(move |s, _| s.error = Some(msg));
        }
    }

    // ---- actions ------------------------------------------------------------------

    fn start(&mut self, id: ServerId) {
        let (knife, handle) = (self.knife.clone(), self.handle.clone());
        self.rt.spawn(async move {
            if let (Err(e), Some(h)) = (knife.start(id).await, handle) {
                let msg = e.to_string();
                h.update(move |s, _| s.error = Some(msg));
            }
        });
    }

    fn restart(&mut self, id: ServerId) {
        let (knife, handle) = (self.knife.clone(), self.handle.clone());
        self.rt.spawn(async move {
            if let (Err(e), Some(h)) = (knife.restart(id).await, handle) {
                let msg = e.to_string();
                h.update(move |s, _| s.error = Some(msg));
            }
        });
    }

    // knife-core spawns Tokio tasks even from its synchronous calls, and the UI thread is not
    // a Tokio thread, so each call enters the runtime first.

    fn stop(&mut self, id: ServerId) {
        let _rt = self.rt.enter();
        let r = self.knife.stop(id);
        self.report(r);
    }

    fn kill(&mut self, id: ServerId) {
        let _rt = self.rt.enter();
        let r = self.knife.kill(id);
        self.report(r);
    }

    fn send(&mut self) {
        let Some(id) = self.selected else { return };
        let cmd = self.command.text.trim().to_string();
        if cmd.is_empty() {
            return;
        }
        let _rt = self.rt.enter();
        let r = self.knife.send_command(id, cmd.trim_start_matches('/'));
        self.report(r);
        self.command = TextEdit::new("");
    }
}

// ---- look -------------------------------------------------------------------------

struct Palette {
    t: Theme,
    accent: Color,
    ok: Color,
    warn: Color,
    err: Color,
    sidebar: Color,
    /// Fill for secondary buttons and the selected row.
    subtle: Color,
    /// The "stopped" dot.
    idle: Color,
}

fn palette(dark: bool) -> Palette {
    let c = |s: &str| hex(s).expect("valid colour");
    let t = tok::theme(dark);
    Palette {
        sidebar: if dark { c("#141416") } else { c("#ebebee") },
        subtle: if dark { t.control_off } else { t.text.alpha(0.07) },
        idle: t.text_secondary.alpha(0.55),
        accent: if dark { c("#8d7dff") } else { c("#5847e6") },
        ok: if dark { c("#3ecf8e") } else { c("#18a46b") },
        warn: if dark { c("#f2b544") } else { c("#c98a12") },
        err: if dark { c("#f87171") } else { c("#d93f3f") },
        t,
    }
}

fn status_color(p: &Palette, status: Status) -> Color {
    match status {
        Status::Running => p.ok,
        Status::Starting | Status::Stopping => p.warn,
        Status::Crashed => p.err,
        Status::Stopped => p.idle,
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Stopped => "Stopped",
        Status::Starting => "Starting",
        Status::Running => "Running",
        Status::Stopping => "Stopping",
        Status::Crashed => "Crashed",
    }
}

fn dot(color: Color) -> El {
    el().size(8.0, 8.0).radius(4.0).fill(color)
}

/// A text button. Without `on`, it's drawn disabled.
fn button(key: &str, label: &str, fill: Color, fg: Color, p: &Palette, on: Option<fn(&mut State)>) -> El {
    let mut b = row()
        .key(key)
        .h(30.0)
        .px(12.0)
        .center()
        .radius(6.0)
        .fill(fill)
        .role("button")
        .label(label)
        .child(text(label).font(type_::LABEL).color(if on.is_some() { fg } else { p.t.text_secondary.alpha(0.5) }));
    if let Some(f) = on {
        b = b.focusable(true).hover_fill(fill.alpha(0.85)).on_press(move |s: &mut State| f(s));
    } else {
        b = b.disabled(true);
    }
    b
}

fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[i]) }
}

fn uptime(since: chrono::DateTime<chrono::Utc>) -> String {
    let s = (chrono::Utc::now() - since).num_seconds().max(0);
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}

// ---- view -------------------------------------------------------------------------

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let p = palette(cx.system_dark());
    row().w_full().h_full().fill(p.t.bg).child(sidebar(s, &p)).child(content(s, &p))
}

fn sidebar(s: &State, p: &Palette) -> El {
    let mut list = col().key("servers").gap(2.0).px(8.0);
    for srv in &s.servers {
        let id = srv.id;
        let status = s.status(id);
        let selected = s.selected == Some(id);
        let item = row()
            .key(format!("server-{id}"))
            .w_full()
            .h(44.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(6.0)
            .fill(if selected { p.subtle } else { p.sidebar })
            .hover_fill(if selected { p.subtle } else { p.t.hover })
            .role("button")
            .label(srv.name.clone())
            .focusable(true)
            .on_press(move |s: &mut State| s.select(id))
            .child(dot(status_color(p, status)))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .gap(1.0)
                    .child(text(srv.name.clone()).font(type_::BODY).color(p.t.text).max_lines(1))
                    .child(text(format!("{} {}", srv.kind.name(), srv.version)).font(type_::LABEL).color(p.t.text_secondary).max_lines(1)),
            );
        list = list.child(item);
    }
    if s.servers.is_empty() {
        list = list.child(text("No servers yet. Create one in the Knife app.").font(type_::LABEL).color(p.t.text_secondary).px(10.0).py(8.0));
    }

    let mut side = col()
        .key("sidebar")
        .w(240.0)
        .h_full()
        .fill(p.sidebar)
        .child(
            row()
                .h(48.0)
                .px(18.0)
                .gap(8.0)
                .center_y()
                .child(text("Knife").font(type_::TITLE).color(p.t.text))
                .child(text("native").font(type_::LABEL).color(p.accent)),
        )
        .child(text("SERVERS").font(type_::SECTION).color(p.t.text_secondary).px(18.0).pb(6.0))
        .child(list.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0));

    // Running tasks (downloads, backups, installs).
    for task in &s.tasks {
        let frac = task.progress.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
        side = side.child(
            col()
                .key(format!("task-{}", task.id))
                .mx(10.0)
                .mb(8.0)
                .padding(10.0)
                .gap(6.0)
                .radius(6.0)
                .fill(p.t.card)
                .child(text(task.title.clone()).font(type_::LABEL).color(p.t.text).max_lines(1))
                .child(text(task.stage.clone()).font(type_::LABEL).color(p.t.text_secondary).max_lines(1))
                .child(
                    el().w_full().h(3.0).radius(1.5).fill(p.t.control_track).child(
                        el().h(3.0).radius(1.5).fill(p.accent).w(200.0 * frac).motion(tok::motion::SNAPPY),
                    ),
                ),
        );
    }
    side
}

fn content(s: &State, p: &Palette) -> El {
    let mut body = col().key("main").grow(1.0).shrink().h_full().min_w(0.0);
    if let Some(e) = &s.error {
        body = body.child(
            row()
                .key("error")
                .mx(16.0)
                .mt(12.0)
                .px(12.0)
                .py(8.0)
                .gap(12.0)
                .center_y()
                .radius(6.0)
                .fill(p.err.alpha(0.12))
                .child(text(e.clone()).font(type_::BODY).color(p.err).grow(1.0).shrink())
                .child(text("Dismiss").key("dismiss").font(type_::LABEL).color(p.t.text_secondary).on_press(|s: &mut State| s.error = None)),
        );
    }
    let Some(srv) = s.server() else {
        return body.child(col().grow(1.0).center().child(text("Select a server").font(type_::BODY).color(p.t.text_secondary)));
    };
    body.child(header(s, srv, p)).child(console(s, srv, p))
}

fn header(s: &State, srv: &ServerConfig, p: &Palette) -> El {
    let id = srv.id;
    let status = s.status(id);
    let active = status.is_active();
    let rt = s.runtimes.get(&id);

    let mut facts: Vec<String> = vec![format!("{} {}", srv.kind.name(), srv.version)];
    if let Some(r) = rt {
        if status == Status::Running {
            if let Some(since) = r.ready_at.or(r.started_at) {
                facts.push(format!("up {}", uptime(since)));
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
        facts.push(bytes(st.memory_bytes));
    }

    // Buttons depend on the selected server, so they find it from state when pressed.
    fn selected(s: &State) -> Option<ServerId> {
        s.selected
    }
    let start: fn(&mut State) = |s| {
        if let Some(id) = selected(s) {
            s.start(id)
        }
    };
    let stop: fn(&mut State) = |s| {
        if let Some(id) = selected(s) {
            s.stop(id)
        }
    };
    let restart: fn(&mut State) = |s| {
        if let Some(id) = selected(s) {
            s.restart(id)
        }
    };
    let kill: fn(&mut State) = |s| {
        if let Some(id) = selected(s) {
            s.kill(id)
        }
    };

    let mut actions = row().gap(8.0).center_y();
    if active {
        actions = actions
            .child(button("restart", "Restart", p.subtle, p.t.text, p, (status == Status::Running).then_some(restart)))
            .child(button("stop", "Stop", p.subtle, p.t.text, p, (status != Status::Stopping).then_some(stop)))
            .child(button("kill", "Force stop", p.err.alpha(0.14), p.err, p, Some(kill)));
    } else {
        actions = actions.child(button("start", "Start", p.accent, hex("#ffffff").unwrap(), p, Some(start)));
    }

    row()
        .key("header")
        .w_full()
        .h(64.0)
        .px(20.0)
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
                        .child(text(srv.name.clone()).font(type_::TITLE).color(p.t.text).max_lines(1))
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .px(8.0)
                                .h(20.0)
                                .radius(10.0)
                                .fill(status_color(p, status).alpha(0.14))
                                .child(dot(status_color(p, status)))
                                .child(text(status_label(status)).font(type_::LABEL).color(status_color(p, status))),
                        ),
                )
                .child(text(facts.join("  ·  ")).font(type_::LABEL).color(p.t.text_secondary).max_lines(1)),
        )
        .child(actions)
}

fn line_color(p: &Palette, line: &ConsoleLine, plain: &str) -> Color {
    if line.system {
        return p.accent;
    }
    let upper = plain.get(..plain.len().min(80)).unwrap_or(plain);
    if upper.contains("ERROR") || upper.contains("SEVERE") || upper.contains("FATAL") {
        p.err
    } else if upper.contains("WARN") {
        p.warn
    } else {
        p.t.text
    }
}

fn console(s: &State, srv: &ServerConfig, p: &Palette) -> El {
    let lines = s.console.get(&srv.id).map(Vec::as_slice).unwrap_or(&[]);
    let shown = &lines[lines.len().saturating_sub(CONSOLE_SHOW)..];
    let mono = type_::BODY.mono();
    let mut log = col().key(format!("console-{}", srv.id)).w_full().gap(1.0).padding(12.0);
    if shown.is_empty() {
        log = log.child(text("No output yet. Start the server to see its console.").font(type_::BODY).color(p.t.text_secondary));
    }
    for line in shown {
        let plain = strip_ansi(&line.text);
        let color = line_color(p, line, &plain);
        log = log.child(text(plain).font(mono).color(color).w_full());
    }

    let running = s.status(srv.id) == Status::Running;
    let input = text_input(&s.command, mono)
        .single_line()
        .align_y(rune::Align::Center)
        .key("command")
        .label("Console command")
        .placeholder(if running { "Type a command, e.g. say hello" } else { "Start the server to send commands" }, p.t.text_secondary)
        .color(p.t.text)
        .grow(1.0)
        .h(34.0)
        .px(12.0)
        .radius(6.0)
        .fill(p.t.card)
        .on_edit(|s: &mut State| &mut s.command)
        .on_submit(|s: &mut State, _| s.send());

    col()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .mx(16.0)
        .mb(16.0)
        .gap(8.0)
        .child(
            log.scroll(ScrollSpec::stick_bottom())
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .radius(8.0)
                .fill(p.t.card),
        )
        .child(row().w_full().gap(8.0).child(input).child(button(
            "send",
            "Send",
            p.subtle,
            p.t.text,
            p,
            running.then_some(State::send as fn(&mut State)),
        )))
}

// ---- demo scene (headless snapshots without real servers) ----------------------------

fn demo(s: &mut State) {
    use knife_core::model::*;
    let make = |name: &str, kind: knife_core::ServerKind, version: &str, order: i64| ServerConfig {
        id: uuid::Uuid::new_v4(),
        name: name.into(),
        path: PathBuf::from("demo"),
        kind,
        version: version.into(),
        build: None,
        launch: LaunchTarget::Jar { file: "server.jar".into() },
        jvm: JvmSettings::default(),
        server_args: Vec::new(),
        auto_start: false,
        restart_on_crash: true,
        schedule: Vec::new(),
        network: None,
        java_major: Some(25),
        created_at: chrono::Utc::now(),
        imported: false,
        order,
        pending_worlds: Vec::new(),
        backup: Default::default(),
    };
    s.servers = vec![
        make("Survival", knife_core::ServerKind::Paper, "26.4.1", 0),
        make("Creative build", knife_core::ServerKind::Fabric, "26.4", 1),
        make("Lobby proxy", knife_core::ServerKind::Velocity, "4.4.1", 2),
    ];
    let snap = |id, status| RuntimeSnapshot {
        id,
        status,
        pid: None,
        started_at: Some(chrono::Utc::now() - chrono::Duration::minutes(42)),
        ready_at: Some(chrono::Utc::now() - chrono::Duration::minutes(41)),
        players: vec!["Steve".into(), "Alex".into()],
        player_count: Some(2),
        max_players: Some(20),
        last_exit: None,
        java: None,
    };
    let ids: Vec<ServerId> = s.servers.iter().map(|x| x.id).collect();
    s.runtimes = HashMap::from([(ids[0], snap(ids[0], Status::Running)), (ids[1], snap(ids[1], Status::Starting))]);
    s.stats.insert(ids[0], ServerStats { id: ids[0], cpu: 7.5, memory_bytes: 1_610_612_736 });
    let lines = [
        (false, "[12:00:01 INFO]: Starting minecraft server version 26.4.1"),
        (false, "[12:00:01 INFO]: Loading properties"),
        (false, "[12:00:02 INFO]: Default game type: SURVIVAL"),
        (false, "[12:00:03 WARN]: Can't keep up! Is the server overloaded? Running 2034ms behind"),
        (false, "[12:00:04 INFO]: Preparing level \"world\""),
        (false, "[12:00:09 INFO]: Done (6.812s)! For help, type \"help\""),
        (false, "[12:03:15 INFO]: Steve joined the game"),
        (false, "[12:04:02 INFO]: Alex joined the game"),
        (true, "> say hello from Knife"),
        (false, "[12:05:10 INFO]: [Server] hello from Knife"),
        (false, "[12:06:44 ERROR]: Could not pass event PlayerMoveEvent to ExamplePlugin"),
    ];
    s.console.insert(ids[0], lines.iter().enumerate().map(|(i, (system, t))| ConsoleLine { seq: i as u64, text: t.to_string(), system: *system }).collect());
    s.tasks = vec![TaskSnapshot {
        id: uuid::Uuid::new_v4(),
        title: "Backing up Survival".into(),
        server_id: Some(ids[0]),
        state: TaskState::Running,
        stage: "Writing backup".into(),
        progress: Some(0.62),
        bytes_done: 0,
        bytes_total: None,
        error: None,
        cancellable: true,
    }];
    s.selected = Some(ids[0]);
}

// ---- startup ----------------------------------------------------------------------

/// The data folder the Tauri app uses (`app_data_dir` for `app.knife.manager`).
fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("KNIFE_DATA_DIR") {
        return PathBuf::from(d);
    }
    const ID: &str = "app.knife.manager";
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(home).join(ID)
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support").join(ID)
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join(ID)
    }
}

fn main() {
    // Knife runs on Tokio; the runtime lives as long as the process.
    let runtime: &'static tokio::runtime::Runtime = Box::leak(Box::new(tokio::runtime::Runtime::new().expect("Tokio runtime")));
    let rt = runtime.handle().clone();
    let knife = {
        let _guard = runtime.enter();
        let knife = match Knife::open(data_dir()) {
            Ok(k) => k,
            Err(e) => {
                eprintln!("Knife could not open its data folder: {e}");
                std::process::exit(1);
            }
        };
        knife.start_background();
        knife
    };

    let spec = AppSpec::<State> {
        min_size: Some((720.0, 420.0)),
        scenes: &[("demo", demo)],
        ..AppSpec::new("Knife", (1100.0, 700.0), || unreachable!("state comes from App::init"), view)
    };
    let app = App::new(spec);
    let handle = app.handle();

    // Forward Knife's events to the UI thread.
    {
        let (knife, handle) = (knife.clone(), handle.clone());
        rt.spawn(async move {
            let mut rx = knife.events().subscribe();
            loop {
                match rx.recv().await {
                    Ok(ev) => handle.update_if(move |s, _| s.apply(ev)),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => handle.update(|s, _| s.resync()),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }
    // Uptime ticks once a second while something runs.
    {
        let handle = handle.clone();
        rt.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tick.tick().await;
                handle.update_if(|s, _| s.runtimes.values().any(|r| r.status == Status::Running));
            }
        });
    }

    let init_handle = handle.clone();
    let (init_knife, init_rt) = (knife.clone(), rt.clone());
    app.init(move || {
        let mut s = State::new(init_knife, init_rt);
        s.handle = Some(init_handle);
        s
    })
    // Stop running servers gracefully before the process exits.
    .on_quit_cleanup(Duration::from_secs(150), |s, cleanup, _| {
        let knife = s.knife.clone();
        s.rt.spawn(async move {
            knife.stop_all().await;
            cleanup.finish();
        });
    })
    .run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    use std::time::Instant;

    fn press(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    fn knife_in(dir: &std::path::Path, runtime: &tokio::runtime::Runtime) -> Arc<Knife> {
        let _g = runtime.enter();
        let k = Knife::open(dir).unwrap();
        k.start_background();
        k
    }

    #[test]
    fn demo_scene_lays_out_and_selects() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::new(knife_in(dir.path(), &runtime), runtime.handle().clone());
        demo(&mut state);
        let second = state.servers[1].id;
        let mut rt = Runtime::new(state, view, (1000.0, 640.0), Env { system_dark: true, scale: 1.0 });
        rt.frame(0.0);
        // A running server offers restart, stop and force stop, not start.
        assert!(rt.find("restart").is_some() && rt.find("kill").is_some() && rt.find("start").is_none());
        assert!(rt.find("command").is_some());
        press(&mut rt, &format!("server-{second}"));
        assert_eq!(rt.state.selected, Some(second));
    }

    #[test]
    fn events_update_state() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(knife_in(dir.path(), &runtime), runtime.handle().clone());
        demo(&mut s);
        let id = s.servers[0].id;
        let before = s.console[&id].len();
        assert!(s.apply(Event::Console { id, lines: vec![ConsoleLine { seq: 99, text: "x".into(), system: false }] }));
        assert_eq!(s.console[&id].len(), before + 1);
        let lines = (0..CONSOLE_KEEP + 10).map(|i| ConsoleLine { seq: 1000 + i as u64, text: String::new(), system: false }).collect();
        s.apply(Event::Console { id, lines });
        assert_eq!(s.console[&id].len(), CONSOLE_KEEP, "the buffer is capped");
        let again = vec![ConsoleLine { seq: 1005, text: "old".into(), system: false }];
        assert!(s.apply(Event::Console { id, lines: again }));
        assert_eq!(s.console[&id].len(), CONSOLE_KEEP, "lines already shown are skipped");
        s.apply(Event::ServerRemoved { id });
        assert!(s.servers.iter().all(|x| x.id != id));
        assert_ne!(s.selected, Some(id));
    }

    /// Drives a real server through the UI: Start, wait for Running, send a command, Stop.
    /// Downloads Vanilla, so it only runs with `KNIFE_E2E=1`.
    #[test]
    fn real_server_through_the_ui() {
        if std::env::var("KNIFE_E2E").as_deref() != Ok("1") {
            eprintln!("skipped: set KNIFE_E2E=1");
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let knife = knife_in(dir.path(), &runtime);
        let _rt = runtime.enter();
        let version = runtime.block_on(knife.game_versions(knife_core::ServerKind::Vanilla)).unwrap().iter().find(|v| v.stable).unwrap().id.clone();
        let (id, task) = knife
            .create_server(knife_core::CreateServer {
                name: "Native UI".into(),
                kind: knife_core::ServerKind::Vanilla,
                version,
                loader: None,
                memory_mb: Some(1536),
                port: Some(knife.next_free_port(25870)),
                accept_eula: true,
                java: None,
                location: None,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(600);
        while knife.tasks().iter().any(|t| t.id == task && t.state == TaskState::Running) {
            assert!(Instant::now() < deadline, "create timed out");
            std::thread::sleep(Duration::from_millis(200));
        }

        let mut rx = knife.events().subscribe();
        let mut state = State::new(knife.clone(), runtime.handle().clone());
        state.select(id);
        let mut rt = Runtime::new(state, view, (1000.0, 640.0), Env { system_dark: true, scale: 1.0 });
        rt.frame(0.0);

        // Pump Knife's events into the UI the way the app's bridge does, until `done`.
        let mut pump = |rt: &mut Runtime<State>, what: &str, done: &dyn Fn(&State) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(300);
            while !done(&rt.state) {
                while let Ok(ev) = rx.try_recv() {
                    rt.update(move |s, _| {
                        s.apply(ev);
                    });
                }
                rt.frame(1.0 / 60.0);
                assert!(rt.state.error.is_none(), "error shown: {:?}", rt.state.error);
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(50));
            }
            rt.frame(1.0 / 60.0);
        };

        press(&mut rt, "start");
        pump(&mut rt, "running", &|s| s.status(id) == Status::Running);
        assert!(rt.find("stop").is_some() && rt.find("start").is_none(), "buttons follow the status");
        pump(&mut rt, "the startup log", &|s| s.console[&id].iter().any(|l| l.text.contains("Done (")));
        let seqs: Vec<u64> = rt.state.console[&id].iter().map(|l| l.seq).collect();
        assert!(seqs.windows(2).all(|w| w[0] < w[1]), "no line twice, in order");

        rt.update(|s, _| s.command = TextEdit::new("say hello-from-native"));
        rt.frame(1.0 / 60.0);
        press(&mut rt, "send");
        assert!(rt.state.command.text.is_empty(), "the input clears after sending");
        pump(&mut rt, "the command's output", &|s| s.console[&id].iter().any(|l| !l.system && l.text.contains("hello-from-native")));

        press(&mut rt, "stop");
        pump(&mut rt, "stopped", &|s| s.status(id) == Status::Stopped);
        assert!(rt.find("start").is_some());

        let path = knife.server(id).unwrap().path;
        knife.delete_server(id, false).unwrap();
        let _ = std::fs::remove_dir_all(path);
    }
}
