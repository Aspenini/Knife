//! The UI state, how Knife's events update it, and the helpers every view uses to call
//! into `knife-core` without blocking the UI thread.

use crate::dialogs::Dialog;
use crate::views::{backups, content, files, network, players, settings, worlds, ConsoleUi};
use knife_core::events::{ConsoleLine, Event, ServerStats};
use knife_core::instance::{RuntimeSnapshot, Status};
use knife_core::kind::KindInfo;
use knife_core::release::KnifeRelease;
use knife_core::tasks::{TaskSnapshot, TaskState};
use knife_core::{AppSettings, Error, Knife, ServerConfig, ServerId, ServerKind, Theme};
use rune::{AppHandle, PointerPress};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Console lines kept per server in the UI.
pub const CONSOLE_KEEP: usize = 2000;
/// Console lines drawn (the newest).
pub const CONSOLE_SHOW: usize = 400;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Console,
    Network,
    Players,
    Content,
    Worlds,
    Backups,
    Files,
    Settings,
}

impl Tab {
    pub fn label(self, kind: ServerKind) -> &'static str {
        match self {
            Tab::Console => "Console",
            Tab::Network => "Network",
            Tab::Players => "Players",
            Tab::Content => match kind.content() {
                Some(knife_core::kind::ContentKind::Mods) => "Mods",
                _ => "Plugins",
            },
            Tab::Worlds => "Worlds",
            Tab::Backups => "Backups",
            Tab::Files => "Files",
            Tab::Settings => "Settings",
        }
    }

    /// The tabs a server of `kind` has, in order.
    pub fn for_kind(kind: ServerKind) -> Vec<Tab> {
        let mut t = vec![Tab::Console];
        if kind.is_proxy() {
            t.push(Tab::Network);
        }
        t.push(Tab::Players);
        if kind.content().is_some() {
            t.push(Tab::Content);
        }
        if !kind.is_proxy() {
            t.push(Tab::Worlds);
        }
        t.extend([Tab::Backups, Tab::Files, Tab::Settings]);
        t
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub text: String,
    pub hint: Option<String>,
    pub until: Instant,
}

/// A yes/no question. `action` gets whether the optional checkbox was ticked.
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub confirm: String,
    pub danger: bool,
    pub option: Option<(String, bool)>,
    pub action: Box<dyn FnOnce(&mut State, bool)>,
}

impl Confirm {
    pub fn new(title: impl Into<String>, body: impl Into<String>, confirm: impl Into<String>, action: impl FnOnce(&mut State, bool) + 'static) -> Confirm {
        Confirm { title: title.into(), body: body.into(), confirm: confirm.into(), danger: false, option: None, action: Box::new(action) }
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn option(mut self, label: impl Into<String>, default: bool) -> Self {
        self.option = Some((label.into(), default));
        self
    }
}

pub struct AppInfo {
    pub version: &'static str,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub total_memory: u64,
}

type TaskCallback = Box<dyn FnOnce(&mut State, &TaskSnapshot)>;

pub struct State {
    pub knife: Arc<Knife>,
    pub rt: tokio::runtime::Handle,
    pub handle: Option<AppHandle<State>>,
    pub info: AppInfo,
    pub settings: AppSettings,
    pub kinds: Vec<KindInfo>,
    pub servers: Vec<ServerConfig>,
    pub runtimes: HashMap<ServerId, RuntimeSnapshot>,
    pub stats: HashMap<ServerId, ServerStats>,
    pub console: HashMap<ServerId, Vec<ConsoleLine>>,
    /// Tasks with a title, kept after they finish until dismissed.
    pub tasks: Vec<TaskSnapshot>,
    task_done: HashMap<Uuid, Vec<TaskCallback>>,
    pub selected: Option<ServerId>,
    pub tab: Tab,
    /// The open select or menu, by key. One at a time.
    pub open: Option<String>,
    pub menu_at: Option<PointerPress>,
    pub toasts: Vec<Toast>,
    toast_seq: u64,
    pub dialog: Option<Dialog>,
    pub confirm: Option<Confirm>,
    pub eula_for: Option<ServerId>,
    /// Shown while servers stop before quitting.
    pub quitting: bool,
    pub update: Option<KnifeRelease>,
    pub renaming: Option<(ServerId, rune::TextEdit)>,

    pub console_ui: ConsoleUi,
    pub settings_ui: Option<settings::SettingsUi>,
    pub players_ui: players::PlayersUi,
    pub content_ui: content::ContentUi,
    pub network_ui: Option<network::NetworkUi>,
    pub worlds_ui: worlds::WorldsUi,
    pub backups_ui: backups::BackupsUi,
    pub files_ui: files::FilesUi,
}

impl State {
    pub fn new(knife: Arc<Knife>, rt: tokio::runtime::Handle) -> Self {
        let mut servers = knife.servers();
        servers.sort_by_key(|s| s.order);
        let runtimes = servers.iter().map(|s| (s.id, knife.runtime(s.id))).collect();
        let root = knife.paths().root.clone();
        let mut s = State {
            info: AppInfo { version: env!("CARGO_PKG_VERSION"), log_dir: root.join("logs"), data_dir: root, total_memory: knife_core::total_memory() },
            settings: knife.settings(),
            kinds: knife.kinds(),
            selected: servers.first().map(|s| s.id),
            tasks: knife.tasks().into_iter().filter(|t| !t.title.is_empty()).collect(),
            knife,
            rt,
            handle: None,
            servers,
            runtimes,
            stats: HashMap::new(),
            console: HashMap::new(),
            task_done: HashMap::new(),
            tab: Tab::Console,
            open: None,
            menu_at: None,
            toasts: Vec::new(),
            toast_seq: 0,
            dialog: None,
            confirm: None,
            eula_for: None,
            quitting: false,
            update: None,
            renaming: None,
            console_ui: ConsoleUi::default(),
            settings_ui: None,
            players_ui: Default::default(),
            content_ui: Default::default(),
            network_ui: None,
            worlds_ui: Default::default(),
            backups_ui: Default::default(),
            files_ui: Default::default(),
        };
        if let Some(id) = s.selected {
            s.select(id);
        }
        s
    }

    /// Whether to draw dark, given the system's preference.
    pub fn dark(&self, system: bool) -> bool {
        match self.settings.theme {
            Theme::System => system,
            Theme::Dark => true,
            Theme::Light => false,
        }
    }

    pub fn kind_info(&self, kind: ServerKind) -> Option<&KindInfo> {
        self.kinds.iter().find(|k| k.kind == kind)
    }

    pub fn server(&self) -> Option<&ServerConfig> {
        self.selected.and_then(|id| self.server_by(id))
    }

    pub fn server_by(&self, id: ServerId) -> Option<&ServerConfig> {
        self.servers.iter().find(|s| s.id == id)
    }

    pub fn status(&self, id: ServerId) -> Status {
        self.runtimes.get(&id).map(|r| r.status).unwrap_or(Status::Stopped)
    }

    /// Stopped or crashed: files and worlds may be changed.
    pub fn stopped(&self, id: ServerId) -> bool {
        !self.status(id).is_active()
    }

    pub fn busy(&self, id: ServerId) -> bool {
        self.tasks.iter().any(|t| t.server_id == Some(id) && t.state == TaskState::Running)
    }

    pub fn toggle_popup(&mut self, key: &str) {
        if self.open.as_deref() == Some(key) {
            self.open = None;
        } else {
            self.open = Some(key.to_string());
        }
    }

    // ---- navigation ---------------------------------------------------------------

    pub fn select(&mut self, id: ServerId) {
        let changed = self.selected != Some(id);
        self.selected = Some(id);
        if !self.console.contains_key(&id) {
            let lines = self.knife.console(id);
            self.console.insert(id, lines);
        }
        if let Some(srv) = self.server_by(id) {
            if !Tab::for_kind(srv.kind).contains(&self.tab) {
                self.tab = Tab::Console;
            }
        }
        if changed {
            self.console_ui.reset();
            self.settings_ui = None;
            self.network_ui = None;
            self.players_ui = Default::default();
            self.content_ui = Default::default();
            self.worlds_ui = Default::default();
            self.backups_ui = Default::default();
            self.files_ui = Default::default();
        }
        self.load_tab();
    }

    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.open = None;
        self.load_tab();
    }

    /// Load what the current tab shows for the selected server.
    pub fn load_tab(&mut self) {
        let Some(id) = self.selected else { return };
        match self.tab {
            Tab::Console => {}
            Tab::Settings => settings::load(self, id),
            Tab::Players => players::load(self, id),
            Tab::Content => content::load(self, id),
            Tab::Network => network::load(self, id),
            Tab::Worlds => worlds::load(self, id),
            Tab::Backups => backups::load(self, id),
            Tab::Files => files::load(self, id, None),
        }
    }

    /// Reload the current tab after something changed underneath it.
    fn refresh_tab(&mut self) {
        match self.tab {
            // Unsaved edits are kept.
            Tab::Settings => {
                if self.settings_ui.as_ref().is_some_and(|f| !f.dirty()) {
                    self.load_tab()
                }
            }
            Tab::Network => {
                if self.network_ui.as_ref().is_some_and(|f| !f.dirty()) {
                    self.load_tab()
                }
            }
            Tab::Files | Tab::Console => {}
            _ => self.load_tab(),
        }
    }

    // ---- events -------------------------------------------------------------------

    /// Apply one event from Knife's bus. Returns whether anything the view reads changed.
    pub fn apply(&mut self, ev: Event) -> bool {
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
                let id = snap.id;
                if !snap.status.is_active() {
                    self.stats.remove(&id);
                }
                let before = self.status(id);
                let after = snap.status;
                self.runtimes.insert(id, snap);
                if Some(id) == self.selected && before != after && matches!(self.tab, Tab::Players | Tab::Worlds | Tab::Backups) {
                    self.refresh_tab();
                }
                true
            }
            Event::Stats { stats } => {
                for st in stats {
                    self.stats.insert(st.id, st);
                }
                true
            }
            Event::Task(task) => self.apply_task(task),
            Event::ServerUpdated(cfg) => {
                let id = cfg.id;
                match self.servers.iter_mut().find(|s| s.id == id) {
                    Some(s) => *s = *cfg,
                    None => {
                        self.runtimes.insert(id, self.knife.runtime(id));
                        self.servers.push(*cfg);
                    }
                }
                self.servers.sort_by_key(|s| s.order);
                if self.selected.is_none() {
                    self.select(id);
                } else if Some(id) == self.selected && self.tab == Tab::Settings {
                    self.refresh_tab();
                }
                true
            }
            Event::ServerRemoved { id } => {
                self.servers.retain(|s| s.id != id);
                self.runtimes.remove(&id);
                self.console.remove(&id);
                if self.selected == Some(id) {
                    self.selected = None;
                    if let Some(first) = self.servers.first().map(|s| s.id) {
                        self.select(first);
                    }
                }
                true
            }
            Event::PlayersChanged { id } => {
                if Some(id) == self.selected && self.tab == Tab::Players {
                    players::load(self, id);
                    true
                } else {
                    false
                }
            }
        }
    }

    fn apply_task(&mut self, task: TaskSnapshot) -> bool {
        let finished = task.state != TaskState::Running;
        let id = task.id;
        let server = task.server_id;
        if !task.title.is_empty() {
            match self.tasks.iter_mut().find(|t| t.id == id) {
                Some(t) => *t = task.clone(),
                None => self.tasks.push(task.clone()),
            }
        }
        if finished {
            for f in self.task_done.remove(&id).unwrap_or_default() {
                f(self, &task);
            }
            if server.is_some() && server == self.selected {
                self.refresh_tab();
            }
        }
        true
    }

    /// Run `f` once the task `id` finishes (or now, if it already has).
    pub fn when_done(&mut self, id: Uuid, f: impl FnOnce(&mut State, &TaskSnapshot) + 'static) {
        let done = self.tasks.iter().find(|t| t.id == id && t.state != TaskState::Running).cloned().or_else(|| {
            // Untitled tasks are not kept in `tasks`; ask Knife.
            self.knife.tasks().into_iter().find(|t| t.id == id && t.state != TaskState::Running)
        });
        match done {
            Some(t) => f(self, &t),
            None => self.task_done.entry(id).or_default().push(Box::new(f)),
        }
    }

    pub fn dismiss_task(&mut self, id: Uuid) {
        self.knife.dismiss_task(id);
        self.tasks.retain(|t| t.id != id);
    }

    /// Re-read everything (after missing events).
    pub fn resync(&mut self) {
        let mut servers = self.knife.servers();
        servers.sort_by_key(|s| s.order);
        self.runtimes = servers.iter().map(|s| (s.id, self.knife.runtime(s.id))).collect();
        self.servers = servers;
        let ids: Vec<ServerId> = self.console.keys().copied().collect();
        for id in ids {
            self.console.insert(id, self.knife.console(id));
        }
        let fresh: Vec<TaskSnapshot> = self.knife.tasks().into_iter().filter(|t| !t.title.is_empty()).collect();
        for t in fresh {
            self.apply_task(t);
        }
        self.load_tab();
    }

    /// Once a second: expire toasts. Returns whether to redraw.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let before = self.toasts.len();
        self.toasts.retain(|t| t.until > now);
        before != self.toasts.len() || self.runtimes.values().any(|r| r.status == Status::Running)
    }

    // ---- feedback -----------------------------------------------------------------

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>, hint: Option<String>) {
        self.toast_seq += 1;
        let secs = if kind == ToastKind::Error { 9 } else { 4 };
        self.toasts.push(Toast { id: self.toast_seq, kind, text: text.into(), hint, until: Instant::now() + Duration::from_secs(secs) });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.toast(ToastKind::Info, text, None)
    }

    pub fn success(&mut self, text: impl Into<String>) {
        self.toast(ToastKind::Success, text, None)
    }

    pub fn fail(&mut self, e: &Error) {
        self.toast(ToastKind::Error, e.to_string(), e.hint())
    }

    pub fn ask(&mut self, c: Confirm) {
        self.open = None;
        self.confirm = Some(c);
    }

    // ---- calling knife-core ---------------------------------------------------------

    /// Run `fut` on Knife's runtime and hand its result to `done` on the UI thread.
    ///
    /// Without an app handle (tests, headless renders), the future runs to completion
    /// here, so tests see the result right away.
    pub fn spawn_with<T: Send + 'static>(
        &mut self,
        fut: impl Future<Output = knife_core::Result<T>> + Send + 'static,
        done: impl FnOnce(&mut State, knife_core::Result<T>) + Send + 'static,
    ) {
        match self.handle.clone() {
            Some(h) => {
                self.rt.spawn(async move {
                    let r = fut.await;
                    h.update(move |s, _| done(s, r));
                });
            }
            None => {
                let r = self.rt.block_on(fut);
                done(self, r);
            }
        }
    }

    /// [`State::spawn_with`], showing errors as a toast.
    pub fn spawn<T: Send + 'static>(
        &mut self,
        fut: impl Future<Output = knife_core::Result<T>> + Send + 'static,
        done: impl FnOnce(&mut State, T) + Send + 'static,
    ) {
        self.spawn_with(fut, move |s, r| match r {
            Ok(v) => done(s, v),
            Err(e) => s.fail(&e),
        })
    }

    /// Run a synchronous knife-core call off the UI thread.
    pub fn call<T: Send + 'static>(
        &mut self,
        f: impl FnOnce(&Arc<Knife>) -> knife_core::Result<T> + Send + 'static,
        done: impl FnOnce(&mut State, T) + Send + 'static,
    ) {
        let k = self.knife.clone();
        self.spawn(blocking(move || f(&k)), done)
    }

    /// [`State::call`] for a call that starts a task. `done` runs when the task finishes.
    pub fn call_task(
        &mut self,
        f: impl FnOnce(&Arc<Knife>) -> knife_core::Result<Uuid> + Send + 'static,
        done: impl FnOnce(&mut State, &TaskSnapshot) + Send + 'static,
    ) {
        let k = self.knife.clone();
        self.spawn(blocking(move || f(&k)), move |s, task| s.when_done(task, done))
    }

    // ---- server actions -------------------------------------------------------------

    pub fn start(&mut self, id: ServerId) {
        let k = self.knife.clone();
        self.spawn_with(async move { k.start(id).await }, move |s, r| {
            if let Err(e) = r {
                if e.code() == "eula_not_accepted" {
                    s.eula_for = Some(id);
                } else {
                    s.fail(&e);
                }
            }
        });
    }

    pub fn restart(&mut self, id: ServerId) {
        let k = self.knife.clone();
        self.spawn_with(async move { k.restart(id).await }, move |s, r| {
            if let Err(e) = r {
                if e.code() == "eula_not_accepted" {
                    s.eula_for = Some(id);
                } else {
                    s.fail(&e);
                }
            }
        });
    }

    pub fn stop(&mut self, id: ServerId) {
        let k = self.knife.clone();
        self.spawn(async move { k.stop(id) }, |_, _| {});
    }

    pub fn kill(&mut self, id: ServerId) {
        let k = self.knife.clone();
        self.spawn(async move { k.kill(id) }, |_, _| {});
    }

    pub fn send_command(&mut self, id: ServerId, cmd: String) {
        let k = self.knife.clone();
        self.spawn(async move { k.send_command(id, cmd.trim_start_matches('/')) }, |_, _| {});
    }

    pub fn remove_server(&mut self, id: ServerId) {
        let Some(name) = self.server_by(id).map(|s| s.name.clone()) else { return };
        self.ask(
            Confirm::new(
                format!("Remove {name}?"),
                "The server is removed from Knife. Its folder stays on disk unless you choose to move it to the trash.",
                "Remove",
                move |s, files| s.call(move |k| k.delete_server(id, files), |_, _| {}),
            )
            .danger()
            .option("Also move the server folder to the trash", false),
        );
    }

    pub fn duplicate(&mut self, id: ServerId) {
        let Some(name) = self.server_by(id).map(|s| format!("{} copy", s.name)) else { return };
        self.call(
            move |k| k.duplicate_server(id, name),
            |s, (new_id, task)| {
                s.when_done(task, move |s, t| {
                    if t.state == TaskState::Completed {
                        s.select(new_id)
                    }
                })
            },
        );
    }

    /// Move a server one place up or down in the list.
    pub fn move_server(&mut self, id: ServerId, by: isize) {
        let Some(i) = self.servers.iter().position(|s| s.id == id) else { return };
        let j = i as isize + by;
        if j < 0 || j as usize >= self.servers.len() {
            return;
        }
        self.servers.swap(i, j as usize);
        for (n, s) in self.servers.iter_mut().enumerate() {
            s.order = n as i64;
        }
        let ids: Vec<ServerId> = self.servers.iter().map(|s| s.id).collect();
        self.call(move |k| k.reorder_servers(&ids), |_, _| {});
    }

    pub fn commit_rename(&mut self) {
        let Some((id, edit)) = self.renaming.take() else { return };
        let name = edit.text.trim().to_string();
        if name.is_empty() || self.server_by(id).is_some_and(|s| s.name == name) {
            return;
        }
        self.call(move |k| k.rename_server(id, &name), |_, _| {});
    }

    pub fn save_settings(&mut self, next: AppSettings) {
        self.settings = next.clone();
        self.call(move |k| k.update_settings(next), |s, saved| s.settings = saved);
    }

    pub fn check_update(&mut self, quiet: bool) {
        let k = self.knife.clone();
        let version = self.info.version;
        self.spawn_with(async move { k.check_knife_release(version).await }, move |s, r| match r {
            Ok(found) => {
                if found.is_none() && !quiet {
                    s.success(format!("Knife {version} is the latest version"));
                }
                s.update = found;
            }
            Err(e) if !quiet => s.fail(&e),
            Err(_) => {}
        });
    }
}

/// Run blocking work on Tokio's blocking pool.
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> knife_core::Result<T> + Send + 'static) -> knife_core::Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Error::other(e.to_string()))?
}
