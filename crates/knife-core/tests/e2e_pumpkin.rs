//! End-to-end test for Pumpkin, the native (Rust) server: download the release
//! for this computer from GitHub, configure it through `pumpkin.toml`, boot it,
//! talk to its console and stop it.
//!
//! Needs network access (GitHub, and Mojang for a player lookup) and about
//! 200 MB of disk, so it only runs when `KNIFE_E2E=1` is set:
//!
//! ```sh
//! KNIFE_E2E=1 cargo test -p knife-core --test e2e_pumpkin -- --nocapture
//! ```
//!
//! `KNIFE_E2E_VERSION` picks a release tag (default: the newest one).

use knife_core::instance::Status;
use knife_core::players::ListKind;
use knife_core::tasks::TaskState;
use knife_core::{CreateServer, Knife, LaunchTarget, ServerKind};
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

async fn wait_status(knife: &Knife, id: knife_core::ServerId, want: &[Status], limit: Duration) {
    let deadline = Instant::now() + limit;
    loop {
        let rt = knife.runtime(id);
        if want.contains(&rt.status) {
            return;
        }
        if rt.status == Status::Crashed {
            let tail: Vec<String> = knife.console(id).into_iter().rev().take(40).map(|l| l.text).collect();
            panic!("server crashed: {:?}\n{}", rt.last_exit, tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
        }
        assert!(Instant::now() < deadline, "timed out waiting for {want:?}, status is {:?}", rt.status);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn wait_console(knife: &Knife, id: knife_core::ServerId, from: u64, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if knife.console(id).iter().any(|l| l.seq >= from && !l.system && l.text.contains(needle)) {
            return;
        }
        assert!(Instant::now() < deadline, "the console never showed {needle:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn next_seq(knife: &Knife, id: knife_core::ServerId) -> u64 {
    knife.console(id).last().map(|l| l.seq + 1).unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pumpkin_install_configure_run() {
    if !enabled() {
        eprintln!("skipped: set KNIFE_E2E=1 to run the Pumpkin end-to-end test");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = std::env::var("KNIFE_E2E_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| temp.path().to_path_buf());
    let knife = Knife::open(&root).unwrap();
    knife.start_background();

    let versions = knife.game_versions(ServerKind::Pumpkin).await.unwrap();
    assert!(!versions.is_empty());
    assert!(versions.iter().all(|v| v.id != "nightly" && v.id != "canary"), "rolling builds must not be offered: {versions:?}");
    let version = std::env::var("KNIFE_E2E_VERSION").unwrap_or_else(|_| versions[0].id.clone());
    eprintln!("installing Pumpkin {version}");

    // No EULA and no Java: creation must not download a Java runtime either.
    let port = knife.next_free_port(25750);
    let (id, task) = knife
        .create_server(CreateServer {
            name: "Pumpkin E2E".into(),
            kind: ServerKind::Pumpkin,
            version: version.clone(),
            loader: None,
            memory_mb: None,
            port: Some(port),
            accept_eula: false,
            java: None,
            location: None,
        })
        .unwrap();
    wait_task(&knife, task, Duration::from_secs(900)).await;
    let cfg = knife.server(id).unwrap();
    let binary = knife_core::providers::pumpkin::binary_name();
    assert_eq!(cfg.launch, LaunchTarget::Native { file: binary.into() });
    assert!(cfg.path.join(binary).is_file());
    assert_eq!(cfg.java_major, None);
    assert!(knife.java_runtimes(false).await.iter().all(|r| !r.managed), "a Java runtime was downloaded for Pumpkin");
    assert_eq!(knife.server_port(&cfg), Some(port));

    // Settings come from pumpkin.toml, in the same view as server.properties.
    let view = knife.properties(id).unwrap();
    assert!(view.exists);
    assert_eq!(view.values.get("server-port").map(String::as_str), Some(port.to_string().as_str()));
    assert_eq!(view.values.get("networking.bedrock.enabled").map(String::as_str), Some("false"));
    assert_eq!(view.values.get("telemetry.enabled").map(String::as_str), Some("false"));
    let changes = HashMap::from([
        ("networking.java.max_players".to_string(), "7".to_string()),
        ("networking.java.motd".to_string(), "Knife e2e \u{00e9}".to_string()),
        ("default_difficulty".to_string(), "Hard".to_string()),
    ]);
    knife.update_properties(id, changes).unwrap();
    assert!(knife.update_properties(id, HashMap::from([("default_difficulty".to_string(), "insane".to_string())])).is_err());
    assert!(!cfg.path.join("server.properties").exists(), "Pumpkin servers must not get a server.properties");
    let overview = knife.overview(id).await.unwrap();
    assert!(overview.eula_accepted && overview.java.is_none() && overview.java_requirement.is_none());

    // Starts without accepting the EULA.
    knife.start(id).await.unwrap();
    wait_status(&knife, id, &[Status::Running], Duration::from_secs(120)).await;
    let rt = knife.runtime(id);
    eprintln!("running: {:?}", rt.java);
    assert!(rt.java.as_deref().unwrap_or("").contains("native"));

    let mut ping = None;
    for _ in 0..10 {
        ping = knife_core::ping::ping("127.0.0.1", port).await;
        if ping.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let ping = ping.expect("Pumpkin answers server list pings");
    assert_eq!((ping.online, ping.max), (0, 7));

    // The console takes commands over stdin.
    let from = next_seq(&knife, id);
    knife.send_command(id, "list").unwrap();
    wait_console(&knife, id, from, "max of 7 players").await;
    // Backups save the world with this command and wait for this reply.
    let from = next_seq(&knife, id);
    knife.send_command(id, "save-all flush").unwrap();
    wait_console(&knife, id, from, "Saved the game").await;

    assert!(knife.start(id).await.is_err(), "a second start must be refused");

    // Graceful stop.
    knife.stop(id).unwrap();
    wait_status(&knife, id, &[Status::Stopped], Duration::from_secs(120)).await;
    let exit = knife.runtime(id).last_exit.expect("exit recorded");
    assert!(!exit.forced, "Pumpkin had to be killed");
    assert!(exit.diagnosis.is_none(), "clean stop was diagnosed as {:?}", exit.diagnosis);
    assert!(cfg.path.join("world").join("level.dat").is_file(), "world was not saved");

    // Player lists live in data/; editing them offline resolves the profile with Mojang.
    knife.change_player_list(id, ListKind::Whitelist, true, "Notch".into(), None).await.unwrap();
    let players = knife.players(id).unwrap();
    assert!(players.whitelist.iter().any(|e| e.name.as_deref() == Some("Notch")), "{:?}", players.whitelist);
    assert!(std::fs::read_to_string(cfg.path.join("data").join("whitelist.json")).unwrap().contains("Notch"));
    assert!(players.online_mode && !players.whitelist_enabled);

    // Pumpkin kept Knife's settings when it filled in the rest of the file.
    let view = knife.properties(id).unwrap();
    assert_eq!(view.values.get("networking.java.max_players").map(String::as_str), Some("7"));
    assert_eq!(view.values.get("default_difficulty").map(String::as_str), Some("Hard"));
    assert!(view.values.contains_key("seed"), "Pumpkin did not write its full configuration");

    let dir = cfg.path.clone();
    knife.delete_server(id, false).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
