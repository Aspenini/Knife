//! Native frontend for Knife, built with Rune (a GPU-rendered Rust UI).
//!
//! It talks to `knife-core` directly, in the same process: no IPC, no web view.
//! Knife's event bus is forwarded to the UI thread with `AppHandle::update`.
//!
//! It covers what the Tauri app does: servers (create, modpacks, import, Fork import,
//! rename, duplicate, reorder, remove), the console, players, plugins and mods, proxy
//! networks, worlds, backups, files, per-server and app settings, Java runtimes and tasks.
//!
//! ```sh
//! cargo run -p knife-native
//! # render headless with demo data (no servers needed):
//! cargo run -p knife-native -- --snap target/knife-native.png --scene demo
//! ```
//!
//! Set `KNIFE_DATA_DIR` to use another data folder. By default it uses the Tauri app's, so
//! both show the same servers; don't run the two at the same time.

// No console window behind the app in release builds (debug builds keep it for --snap output).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]
// UI callbacks are boxed closures; naming each type would not make them clearer.
#![allow(clippy::type_complexity)]

mod app;
mod dialogs;
mod shell;
mod ui;
mod views;

use app::State;
use knife_core::events::{ConsoleLine, ServerStats};
use knife_core::instance::{RuntimeSnapshot, Status};
use knife_core::tasks::{TaskSnapshot, TaskState};
use knife_core::{Knife, ServerId};
#[allow(unused_imports)]
use rune::{App, AppSpec, QuitResponse};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

// ---- demo scene (headless snapshots without real servers) ----------------------------

fn demo(s: &mut State) {
    use knife_core::model::*;
    use knife_core::ServerConfig;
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

/// A small offline server (no download): a folder with an empty jar and the usual files,
/// imported into Knife. Used by the headless scenes and the UI tests.
fn demo_server(s: &mut State, name: &str, kind: knife_core::ServerKind, version: &str) -> Option<ServerId> {
    let dir = s.knife.paths().root.join("demo-servers").join(name);
    let write = |rel: &str, text: &str| {
        let p = dir.join(rel);
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, text);
    };
    write("server.jar", "");
    write("eula.txt", "eula=true\n");
    if !kind.is_proxy() {
        write("server.properties", "motd=A Knife server\nmax-players=20\ndifficulty=normal\nlevel-name=world\nwhite-list=true\nonline-mode=true\nserver-port=25565\n");
        write("ops.json", r#"[{"uuid":"069a79f4-44e9-4726-a5be-fca90e38aaf5","name":"Notch","level":4,"bypassesPlayerLimit":false}]"#);
        write("whitelist.json", r#"[{"uuid":"069a79f4-44e9-4726-a5be-fca90e38aaf5","name":"Notch"},{"uuid":"853c80ef-3c37-49fd-aa49-938b674adae6","name":"jeb_"}]"#);
        write("banned-players.json", r#"[{"uuid":"61699b2e-d327-4a01-9f1e-0ea8c3f06bc6","name":"Griefer","created":"2026-12-01 10:00:00 +0000","source":"Server","expires":"forever","reason":"Breaking spawn"}]"#);
        write("banned-ips.json", "[]");
        write("usercache.json", r#"[{"name":"Dinnerbone","uuid":"61699b2e-d327-4a01-9f1e-0ea8c3f06bc7","expiresOn":"2027-01-01 00:00:00 +0000"}]"#);
        write("world/region/r.0.0.mca", "");
        write("logs/latest.log", "[12:00:00] [Server thread/INFO]: Done\n");
        write("plugins/README.txt", "Plugins go here.\n");
    } else {
        write("velocity.toml", "bind = \"0.0.0.0:25577\"\nplayer-info-forwarding-mode = \"modern\"\n[servers]\nlobby = \"127.0.0.1:30066\"\ntry = [\"lobby\"]\n");
    }
    let req = knife_core::ImportServer {
        path: dir,
        name: name.into(),
        kind,
        version: version.into(),
        build: None,
        launch: Some(knife_core::model::LaunchTarget::Jar { file: "server.jar".into() }),
        install_software: false,
        memory_mb: Some(2048),
    };
    match s.knife.import_server(req) {
        Ok((id, _)) => {
            if let Ok(srv) = s.knife.server(id) {
                if !s.servers.iter().any(|x| x.id == id) {
                    s.servers.push(srv);
                }
            }
            Some(id)
        }
        Err(e) => {
            s.fail(&e);
            None
        }
    }
}

/// Run `f` with Knife calls answered right away (no event loop), as headless scenes need.
fn now<R>(s: &mut State, f: impl FnOnce(&mut State) -> R) -> R {
    let handle = s.handle.take();
    let r = f(s);
    s.handle = handle;
    r
}

fn tab_scene(s: &mut State, tab: app::Tab) {
    now(s, |s| {
        if let Some(id) = demo_server(s, "Survival", knife_core::ServerKind::Paper, "1.21.4") {
            s.select(id);
            s.set_tab(tab);
        }
    })
}

fn scene_settings(s: &mut State) {
    tab_scene(s, app::Tab::Settings)
}
fn scene_players(s: &mut State) {
    tab_scene(s, app::Tab::Players)
}
fn scene_content(s: &mut State) {
    tab_scene(s, app::Tab::Content)
}
fn scene_worlds(s: &mut State) {
    tab_scene(s, app::Tab::Worlds)
}
fn scene_backups(s: &mut State) {
    tab_scene(s, app::Tab::Backups)
}
fn scene_files(s: &mut State) {
    tab_scene(s, app::Tab::Files)
}
fn scene_network(s: &mut State) {
    now(s, |s| {
        demo_server(s, "Lobby", knife_core::ServerKind::Paper, "1.21.4");
        if let Some(id) = demo_server(s, "Proxy", knife_core::ServerKind::Velocity, "3.4.0") {
            s.select(id);
            s.set_tab(app::Tab::Network);
        }
    })
}
fn scene_create(s: &mut State) {
    now(s, dialogs::open_create)
}
fn scene_import(s: &mut State) {
    now(s, dialogs::open_import)
}
fn scene_app_settings(s: &mut State) {
    now(s, dialogs::open_settings)
}
fn scene_quit(s: &mut State) {
    demo(s);
    s.dialog = Some(dialogs::Dialog::Quit);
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
        min_size: Some((860.0, 520.0)),
        scenes: &[
            ("demo", demo),
            ("settings", scene_settings),
            ("players", scene_players),
            ("content", scene_content),
            ("worlds", scene_worlds),
            ("backups", scene_backups),
            ("files", scene_files),
            ("network", scene_network),
            ("create", scene_create),
            ("import", scene_import),
            ("app-settings", scene_app_settings),
            ("quit", scene_quit),
        ],
        ..AppSpec::new("Knife", (1180.0, 760.0), || unreachable!("state comes from App::init"), shell::view)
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
    // Once a second: uptime and toast expiry.
    {
        let handle = handle.clone();
        rt.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tick.tick().await;
                handle.update_if(|s, _| s.tick());
            }
        });
    }

    let init_handle = handle.clone();
    let (init_knife, init_rt) = (knife.clone(), rt.clone());
    app.init(move || {
        let mut s = State::new(init_knife, init_rt);
        s.handle = Some(init_handle);
        if s.settings.check_for_updates {
            s.check_update(true);
        }
        s
    })
    // Closing the window while servers run asks first, as the Tauri app does.
    .on_quit_request(|s, _| {
        if s.quitting || !s.knife.any_running() {
            QuitResponse::Quit
        } else {
            s.dialog = Some(dialogs::Dialog::Quit);
            QuitResponse::Defer
        }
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
    use app::CONSOLE_KEEP;
    use knife_core::Event;
    use std::sync::Arc;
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
        let mut rt = Runtime::new(state, shell::view, (1000.0, 640.0), Env { system_dark: true, scale: 1.0 });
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

    /// Opens every tab and dialog on an offline server and checks each one loads its data
    /// and lays out without an error.
    #[test]
    fn every_tab_and_dialog() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::new(knife_in(dir.path(), &runtime), runtime.handle().clone());
        let id = demo_server(&mut state, "Survival", knife_core::ServerKind::Paper, "1.21.4").expect("import");
        let proxy = demo_server(&mut state, "Proxy", knife_core::ServerKind::Velocity, "3.4.0").expect("import proxy");
        state.select(id);
        let mut rt = Runtime::new(state, shell::view, (1180.0, 760.0), Env { system_dark: true, scale: 1.0 });
        rt.frame(0.0);
        let errors = |s: &State| s.toasts.iter().filter(|t| t.kind == app::ToastKind::Error).map(|t| format!("{} {:?}", t.text, t.hint)).collect::<Vec<_>>();
        for tab in app::Tab::for_kind(knife_core::ServerKind::Paper) {
            rt.update(move |s, _| s.set_tab(tab));
            rt.frame(1.0 / 60.0);
            assert!(errors(&rt.state).is_empty(), "{tab:?}: {:?}", errors(&rt.state));
        }
        let s = &rt.state;
        let f = s.settings_ui.as_ref().expect("settings form");
        assert!(f.props.is_some(), "server.properties loaded");
        let p = s.players_ui.data.as_ref().expect("players loaded");
        assert_eq!((p.ops.len(), p.whitelist.len(), p.banned.len()), (1, 2, 1));
        assert!(s.worlds_ui.view.as_ref().is_some_and(|w| w.worlds.iter().any(|w| w.name == "world")), "the world is listed");
        assert!(s.backups_ui.view.is_some(), "backups loaded");
        assert!(s.files_ui.entries.iter().any(|e| e.name == "server.properties"), "files listed");

        // Players: op someone through the form.
        rt.update(|s, _| {
            s.set_tab(app::Tab::Players);
            s.players_ui.tab = views::players::PTab::Ops;
            s.players_ui.name = rune::TextEdit::new("Dinnerbone");
        });
        rt.frame(1.0 / 60.0);
        press(&mut rt, "player-add");
        assert!(errors(&rt.state).is_empty(), "{:?}", errors(&rt.state));
        assert_eq!(rt.state.players_ui.data.as_ref().map(|p| p.ops.len()), Some(2), "Dinnerbone is an operator");

        // Files: open server.properties in the editor.
        rt.update(|s, _| s.set_tab(app::Tab::Files));
        rt.frame(1.0 / 60.0);
        rt.update(move |s, _| views::files::open_file(s, id, "server.properties".into()));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.files_ui.editor.as_ref().is_some_and(|e| e.draft.text.contains("motd")), "the editor shows the file");

        // Backups: take one and wait for it.
        rt.update(|s, _| s.set_tab(app::Tab::Backups));
        rt.frame(1.0 / 60.0);
        let _g = runtime.enter();
        let task = rt.state.knife.create_backup(id, knife_core::backup_ops::CreateBackup { scope: knife_core::backups::BackupScope::Full, note: "test".into() }).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        while rt.state.knife.tasks().iter().any(|t| t.id == task && t.state == TaskState::Running) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(50));
        }
        rt.update(|s, _| s.load_tab());
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.backups_ui.view.as_ref().map(|v| v.backups.len()), Some(1));

        // The proxy's network tab.
        rt.update(move |s, _| {
            s.select(proxy);
            s.set_tab(app::Tab::Network)
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.network_ui.is_some(), "network loaded");
        assert!(errors(&rt.state).is_empty(), "{:?}", errors(&rt.state));

        // Dialogs that need no network.
        for open in [dialogs::open_import as fn(&mut State), dialogs::open_settings] {
            rt.update(move |s, _| open(s));
            rt.frame(1.0 / 60.0);
            assert!(rt.state.dialog.is_some());
            rt.update(|s, _| s.dialog = None);
        }
        rt.update(|s, _| s.dialog = Some(dialogs::Dialog::Quit));
        rt.frame(1.0 / 60.0);
        press(&mut rt, "quit-cancel");
        assert!(rt.state.dialog.is_none());

        // Removing asks first.
        rt.update(move |s, _| s.remove_server(proxy));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.confirm.is_some());
        press(&mut rt, "confirm-ok");
        assert!(rt.state.knife.server(proxy).is_err(), "the proxy is gone");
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
        let mut rt = Runtime::new(state, shell::view, (1000.0, 640.0), Env { system_dark: true, scale: 1.0 });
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
                assert!(!rt.state.toasts.iter().any(|t| t.kind == app::ToastKind::Error), "error shown: {:?}", rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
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

        rt.update(|s, _| s.console_ui.command = rune::TextEdit::new("say hello-from-native"));
        rt.frame(1.0 / 60.0);
        press(&mut rt, "send");
        assert!(rt.state.console_ui.command.text.is_empty(), "the input clears after sending");
        pump(&mut rt, "the command's output", &|s| s.console[&id].iter().any(|l| !l.system && l.text.contains("hello-from-native")));

        press(&mut rt, "stop");
        pump(&mut rt, "stopped", &|s| s.status(id) == Status::Stopped);
        assert!(rt.find("start").is_some());

        let path = knife.server(id).unwrap().path;
        knife.delete_server(id, false).unwrap();
        let _ = std::fs::remove_dir_all(path);
    }
}
