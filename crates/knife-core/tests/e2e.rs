//! End-to-end test: create, configure, run and shut down a real server.
//!
//! Needs network access, a few hundred MB of disk and a few minutes, so it only
//! runs when `KNIFE_E2E=1` is set:
//!
//! ```sh
//! KNIFE_E2E=1 cargo test -p knife-core --test e2e -- --nocapture
//! ```
//!
//! `KNIFE_E2E_KIND` (default `paper`) and `KNIFE_E2E_VERSION` (default: latest
//! stable) select the software.

use knife_core::instance::Status;
use knife_core::tasks::TaskState;
use knife_core::{CreateServer, Knife, ServerKind};
use std::collections::HashMap;
use std::time::{Duration, Instant};

fn enabled() -> bool {
    std::env::var("KNIFE_E2E").map(|v| v == "1").unwrap_or(false)
}

async fn wait_task(knife: &Knife, id: uuid::Uuid, limit: Duration) {
    let deadline = Instant::now() + limit;
    loop {
        let t = knife.tasks().into_iter().find(|t| t.id == id).expect("task exists");
        match t.state {
            TaskState::Running => {}
            TaskState::Completed => return,
            other => panic!("task {} ended as {other:?}: {:?}", t.title, t.error),
        }
        assert!(Instant::now() < deadline, "task {} timed out at stage {}", t.title, t.stage);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn wait_status(knife: &Knife, id: knife_core::ServerId, want: &[Status], limit: Duration) -> Status {
    let deadline = Instant::now() + limit;
    loop {
        let rt = knife.runtime(id);
        if want.contains(&rt.status) {
            return rt.status;
        }
        if rt.status == Status::Crashed {
            let tail: Vec<String> = knife.console(id).into_iter().rev().take(40).map(|l| l.text).collect();
            panic!("server crashed: {:?}\n{}", rt.last_exit, tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
        }
        assert!(Instant::now() < deadline, "timed out waiting for {want:?}, status is {:?}", rt.status);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn create_configure_run_shutdown() {
    if !enabled() {
        eprintln!("skipped: set KNIFE_E2E=1 to run the end-to-end test");
        return;
    }
    // KNIFE_E2E_DIR keeps the data (and the server) around for inspection.
    let temp = tempfile::tempdir().unwrap();
    let root = std::env::var("KNIFE_E2E_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| temp.path().to_path_buf());
    let knife = Knife::open(&root).unwrap();
    knife.start_background();

    let kind: ServerKind = serde_json::from_value(serde_json::Value::String(
        std::env::var("KNIFE_E2E_KIND").unwrap_or_else(|_| "paper".into()),
    ))
    .expect("valid KNIFE_E2E_KIND");
    let version = match std::env::var("KNIFE_E2E_VERSION") {
        Ok(v) => v,
        Err(_) => {
            let list = knife.game_versions(kind).await.unwrap();
            list.iter().find(|v| v.stable).expect("a stable version").id.clone()
        }
    };
    let loader = if kind.has_loader_versions() {
        let l = knife.loader_versions(kind, &version).await.unwrap();
        Some(l.iter().find(|x| x.recommended).or(l.first()).expect("a loader").id.clone())
    } else {
        None
    };
    eprintln!("creating {kind:?} {version} {loader:?}");

    // Create (without accepting the EULA, to exercise that path).
    let port = knife.next_free_port(25700);
    let (id, task) = knife
        .create_server(CreateServer {
            name: "E2E".into(),
            kind,
            version: version.clone(),
            loader,
            memory_mb: Some(1536),
            port: Some(port),
            accept_eula: false,
            java: None,
            location: None,
        })
        .unwrap();
    wait_task(&knife, task, Duration::from_secs(900)).await;
    let cfg = knife.server(id).unwrap();
    assert!(cfg.path.is_dir());

    // Starting without the EULA is refused.
    let err = knife.start(id).await.unwrap_err();
    assert_eq!(err.code(), "eula_not_accepted");
    knife.accept_eula(id).unwrap();

    // Configure through the graphical editor path; unknown keys must survive.
    let props_path = cfg.path.join("server.properties");
    let mut existing = std::fs::read_to_string(&props_path).unwrap_or_default();
    existing.push_str("\n# manual comment\nknife-e2e-custom=keep-me\n");
    std::fs::write(&props_path, existing).unwrap();
    let mut changes = HashMap::new();
    changes.insert("motd".to_string(), "Knife e2e \u{00e9}".to_string());
    changes.insert("difficulty".to_string(), "hard".to_string());
    changes.insert("view-distance".to_string(), "4".to_string());
    changes.insert("spawn-protection".to_string(), "0".to_string());
    knife.update_properties(id, changes).unwrap();
    let props = knife.properties(id).unwrap();
    assert_eq!(props.values.get("difficulty").map(String::as_str), Some("hard"));
    assert_eq!(props.values.get("motd").map(String::as_str), Some("Knife e2e \u{00e9}"));
    let text = std::fs::read_to_string(&props_path).unwrap();
    assert!(text.contains("knife-e2e-custom=keep-me"), "unknown key was dropped");
    assert!(text.contains("# manual comment"), "comment was dropped");

    // Invalid values are rejected before anything is written.
    let mut bad = HashMap::new();
    bad.insert("max-players".to_string(), "lots".to_string());
    assert!(knife.update_properties(id, bad).is_err());

    // Run.
    knife.start(id).await.unwrap();
    wait_status(&knife, id, &[Status::Running], Duration::from_secs(600)).await;
    eprintln!("server is running");

    // Server List Ping sees it with our MOTD settings applied.
    // The first status request can be slow right after startup on a busy machine.
    let mut ping = None;
    for _ in 0..5 {
        ping = knife_core::ping::ping("127.0.0.1", port).await;
        if ping.is_some() {
            break;
        }
    }
    let ping = ping.expect("server answers pings");
    assert_eq!(ping.online, 0);

    // Commands reach the server and output streams back.
    knife.send_command(id, "difficulty").unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if knife.console(id).iter().any(|l| l.text.to_lowercase().contains("difficulty is")) {
            break;
        }
        assert!(Instant::now() < deadline, "no reply to the difficulty command");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // Game rules are changed through commands while running.
    let rules = knife.game_rules(id).unwrap();
    eprintln!("game rules available: {} ({} rules)", rules.available, rules.rules.len());
    let keep_name = rules
        .rules
        .iter()
        .find(|r| r.name == "keepInventory" || r.name.ends_with("keep_inventory"))
        .map(|r| r.name.clone())
        .unwrap_or_else(|| "keepInventory".into());
    let mut gr = HashMap::new();
    gr.insert(keep_name.clone(), "true".to_string());
    knife.set_game_rules(id, gr).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;

    // Starting again while running is refused, not duplicated.
    assert!(knife.start(id).await.is_err());

    // Graceful shutdown.
    knife.stop(id).unwrap();
    wait_status(&knife, id, &[Status::Stopped], Duration::from_secs(120)).await;
    let rt = knife.runtime(id);
    let exit = rt.last_exit.expect("exit recorded");
    assert!(!exit.forced, "server had to be killed");
    assert!(exit.diagnosis.is_none(), "clean stop was diagnosed as {:?}", exit.diagnosis);

    // The world was saved and level.dat can be read for offline game-rule editing.
    let world = cfg.path.join("world");
    assert!(world.join("level.dat").is_file(), "world was not saved");
    let rules = knife.game_rules(id).unwrap();
    assert!(rules.available, "level.dat game rules could not be read");
    let keep = rules.rules.iter().find(|r| r.name == keep_name);
    eprintln!("keepInventory after restart: {:?}", keep.map(|r| &r.value));
    assert_eq!(keep.map(|r| r.value.as_str()), Some("true"));

    // Offline edit round-trips through NBT.
    let mut gr = HashMap::new();
    gr.insert(keep.unwrap().name.clone(), "false".to_string());
    knife.set_game_rules(id, gr).unwrap();
    let rules = knife.game_rules(id).unwrap();
    assert_eq!(rules.rules.iter().find(|r| r.name == keep.unwrap().name).map(|r| r.value.as_str()), Some("false"));

    // Remove from Knife, then delete the files directly (not via the trash).
    let dir = knife.server(id).unwrap().path;
    knife.delete_server(id, false).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert!(knife.server(id).is_err());
}

/// Install a real Modrinth modpack and boot it:
///
/// ```sh
/// KNIFE_E2E=1 KNIFE_E2E_MRPACK=/path/to/pack.mrpack cargo test -p knife-core --test e2e modpack -- --nocapture
/// ```
///
/// `KNIFE_E2E_EXCLUDE=mods/a.jar,mods/b.jar` excludes files, like unticking them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modpack_install_and_run() {
    let Ok(pack) = std::env::var("KNIFE_E2E_MRPACK") else {
        eprintln!("skipped: set KNIFE_E2E=1 and KNIFE_E2E_MRPACK=<file.mrpack>");
        return;
    };
    if !enabled() {
        eprintln!("skipped: set KNIFE_E2E=1 to run the end-to-end test");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = std::env::var("KNIFE_E2E_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| temp.path().to_path_buf());
    let knife = Knife::open(&root).unwrap();
    knife.start_background();

    let preview = knife.inspect_modpack(pack.clone().into()).await.unwrap();
    let info = &preview.info;
    let included = info.files.iter().filter(|f| f.included).count();
    let client_only: Vec<&str> = info.files.iter().filter(|f| !f.included).map(|f| f.path.as_str()).collect();
    eprintln!(
        "{} {}: {:?} {} loader {:?}, {} files ({} for the server), {} overrides, {} server overrides; warnings {:?}",
        info.name, info.version_id, info.kind, info.minecraft, info.loader, info.files.len(), included,
        info.overrides.files, info.server_overrides.files, info.warnings
    );
    eprintln!("left out: {client_only:?}");

    let port = knife.next_free_port(25800);
    let extra_excluded: Vec<String> =
        std::env::var("KNIFE_E2E_EXCLUDE").unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
    let (id, task) = knife
        .create_from_modpack(knife_core::CreateFromModpack {
            path: pack.into(),
            name: "Modpack E2E".into(),
            memory_mb: Some(4096),
            port: Some(port),
            accept_eula: true,
            java: None,
            location: None,
            // What the review screen leaves unticked by default.
            // plus anything listed in KNIFE_E2E_EXCLUDE (comma separated), as a user would untick.
            excluded: client_only.iter().map(|p| p.to_string()).chain(extra_excluded.iter().cloned()).collect(),
        })
        .unwrap();
    wait_task(&knife, task, Duration::from_secs(1800)).await;
    let cfg = knife.server(id).unwrap();
    for path in &client_only {
        assert!(!cfg.path.join(path).exists(), "excluded file {path} was installed");
    }
    for f in info.files.iter().filter(|f| f.included && !client_only.iter().any(|p| *p == f.path) && !extra_excluded.contains(&f.path)) {
        assert!(cfg.path.join(&f.path).is_file(), "{} is missing", f.path);
    }
    assert!(!cfg.path.join("client-overrides").exists());
    let props = knife.properties(id).unwrap();
    assert_eq!(props.values.get("server-port").map(String::as_str), Some(port.to_string().as_str()));

    knife.start(id).await.unwrap();
    let status = wait_status(&knife, id, &[Status::Running], Duration::from_secs(900)).await;
    eprintln!("modpack server is {status:?}");
    knife.stop(id).unwrap();
    wait_status(&knife, id, &[Status::Stopped], Duration::from_secs(180)).await;
    assert!(!knife.runtime(id).last_exit.unwrap().forced);
    // Remove from Knife, then delete the files directly (not via the trash).
    let dir = knife.server(id).unwrap().path;
    knife.delete_server(id, false).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
