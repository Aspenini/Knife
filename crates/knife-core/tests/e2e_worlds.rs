//! End-to-end test for multiple worlds and backups on a real server:
//! a second world with its own generation settings, switching between worlds,
//! per-world game rules, a backup taken while the server runs, restoring it,
//! importing a world from a backup, renaming and deleting.
//!
//! ```sh
//! KNIFE_E2E=1 cargo test -p knife-core --test e2e_worlds -- --nocapture
//! ```
//!
//! `KNIFE_E2E_KIND` (default `paper`) and `KNIFE_E2E_VERSION` (default: latest
//! stable) select the software.

use knife_core::backup_ops::CreateBackup;
use knife_core::backups::{BackupReason, BackupScope};
use knife_core::instance::Status;
use knife_core::tasks::TaskState;
use knife_core::world_ops::CreateWorld;
use knife_core::worlds::Generation;
use knife_core::{CreateServer, Knife, ServerId, ServerKind};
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

async fn wait_status(knife: &Knife, id: ServerId, want: Status) {
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        let rt = knife.runtime(id);
        if rt.status == want {
            return;
        }
        if rt.status == Status::Crashed {
            let tail: Vec<String> = knife.console(id).into_iter().rev().take(30).map(|l| l.text).collect();
            panic!("server crashed: {:?}\n{}", rt.last_exit, tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
        }
        assert!(Instant::now() < deadline, "timed out waiting for {want:?}, status is {:?}", rt.status);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn run_once(knife: &std::sync::Arc<Knife>, id: ServerId) {
    knife.start(id).await.unwrap();
    wait_status(knife, id, Status::Running).await;
    knife.stop(id).unwrap();
    wait_status(knife, id, Status::Stopped).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn worlds_and_backups() {
    if !enabled() {
        eprintln!("skipped: set KNIFE_E2E=1 to run the end-to-end test");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = std::env::var("KNIFE_E2E_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| temp.path().to_path_buf());
    let knife = Knife::open(&root).unwrap();
    knife.start_background();

    let kind: ServerKind = serde_json::from_value(serde_json::Value::String(std::env::var("KNIFE_E2E_KIND").unwrap_or_else(|_| "paper".into()))).unwrap();
    let version = match std::env::var("KNIFE_E2E_VERSION") {
        Ok(v) => v,
        Err(_) => knife.game_versions(kind).await.unwrap().iter().find(|v| v.stable).unwrap().id.clone(),
    };
    let loader = if kind.has_loader_versions() { knife.loader_versions(kind, &version).await.unwrap().first().map(|l| l.id.clone()) } else { None };
    eprintln!("worlds on {kind:?} {version}");
    let (id, task) = knife
        .create_server(CreateServer {
            name: "E2E Worlds".into(),
            kind,
            version: version.clone(),
            loader,
            memory_mb: Some(1536),
            port: Some(knife.next_free_port(25840)),
            accept_eula: true,
            java: None,
            location: None,
        })
        .unwrap();
    wait_task(&knife, task, Duration::from_secs(900)).await;
    let path = knife.server(id).unwrap().path;

    // Before the first start the default world exists only as a name.
    let v = knife.worlds(id).unwrap();
    assert_eq!(v.active, "world");
    assert_eq!(v.worlds.len(), 1);
    assert!(!v.worlds[0].generated && v.worlds[0].active);
    let flat = v.level_types.iter().find(|t| t.value.contains("flat")).expect("a flat world type").value.clone();

    run_once(&knife, id).await;
    let v = knife.worlds(id).unwrap();
    let w = &v.worlds[0];
    assert!(w.generated, "the default world was generated");
    let g = w.generation.as_ref().expect("generation settings read back");
    assert!(!g.seed.is_empty(), "random seed read back");
    eprintln!("default world: seed {} type {} size {} dims {:?}", g.seed, g.level_type, w.size, w.dimensions);
    assert!(w.size > 0 && !w.dimensions.is_empty());
    assert_eq!(w.minecraft_version.as_deref().map(|v| version.starts_with(v) || v.starts_with(&version)), Some(true));

    // A second world with its own generation settings, made active.
    let v = knife
        .create_world(
            id,
            CreateWorld {
                name: "Flatland".into(),
                generation: Generation { seed: "12345".into(), level_type: flat.clone(), structures: false, hardcore: false, generator_settings: String::new() },
                activate: true,
            },
        )
        .unwrap();
    assert_eq!(v.active, "Flatland");
    let fl = v.worlds.iter().find(|w| w.name == "Flatland").unwrap();
    assert!(!fl.generated && fl.active);
    assert!(knife.create_world(id, CreateWorld { name: "flatland".into(), generation: v.defaults.clone(), activate: false }).is_err(), "duplicate names refused");

    // Start: the server generates Flatland with those settings. Back it up while running.
    knife.start(id).await.unwrap();
    wait_status(&knife, id, Status::Running).await;
    let task = knife.create_backup(id, CreateBackup { scope: BackupScope::Worlds { names: vec!["Flatland".into()] }, note: "live".into() }).unwrap();
    wait_task(&knife, task, Duration::from_secs(300)).await;
    let console: Vec<String> = knife.console(id).into_iter().map(|l| l.text).collect();
    assert!(console.iter().any(|l| l.contains("Saved the game") || l.contains("Saved the world")), "the world was flushed before copying");
    assert!(console.iter().any(|l| l.contains("Backup finished")));
    knife.stop(id).unwrap();
    wait_status(&knife, id, Status::Stopped).await;

    let v = knife.worlds(id).unwrap();
    let fl = v.worlds.iter().find(|w| w.name == "Flatland").unwrap();
    assert!(fl.generated);
    let g = fl.generation.as_ref().unwrap();
    eprintln!("Flatland: seed {} type {} structures {}", g.seed, g.level_type, g.structures);
    assert_eq!(g.seed, "12345");
    assert!(g.level_type.contains("flat"), "world type read back as {}", g.level_type);
    assert!(!g.structures);
    assert!(v.worlds.iter().any(|w| w.name == "world" && w.generated && !w.active), "the first world is kept");
    assert!(knife.update_pending_world(id, "Flatland", Generation::default()).is_err(), "generated worlds keep their generation settings");

    // Game rules of a world that is not loaded are edited in its files.
    let rules = knife.world_game_rules(id, Some("world")).unwrap();
    assert!(rules.available && !rules.running);
    let keep = rules.rules.iter().find(|r| r.name.ends_with("keep_inventory") || r.name == "keepInventory").unwrap().name.clone();
    knife.set_world_game_rules(id, Some("world"), HashMap::from([(keep.clone(), "true".to_string())])).unwrap();
    assert_eq!(knife.world_game_rules(id, Some("world")).unwrap().rules.iter().find(|r| r.name == keep).unwrap().value, "true");
    assert_ne!(knife.world_game_rules(id, Some("Flatland")).unwrap().rules.iter().find(|r| r.name == keep).unwrap().value, "true", "other worlds are untouched");

    // Restore the live backup over a changed world; a safety backup is made first.
    std::fs::write(path.join("Flatland").join("knife-marker.txt"), "after backup").unwrap();
    let backups = knife.backups(id).unwrap();
    assert_eq!(backups.backups.len(), 1);
    let b = backups.backups[0].clone();
    assert_eq!(b.note, "live");
    assert!(b.size > 0 && b.files > 0);
    let task = knife.restore_backup(id, &b.id, true).unwrap();
    wait_task(&knife, task, Duration::from_secs(300)).await;
    assert!(!path.join("Flatland").join("knife-marker.txt").exists(), "restore replaced the world");
    assert!(path.join("Flatland").join("level.dat").is_file());
    let backups = knife.backups(id).unwrap();
    assert_eq!(backups.backups.len(), 2);
    assert!(backups.backups.iter().any(|b| b.reason == BackupReason::BeforeRestore));
    run_once(&knife, id).await; // the restored world loads

    // Import a world from the backup zip.
    let task = knife.import_world(id, b.path.clone(), Some("Imported".into())).unwrap();
    wait_task(&knife, task, Duration::from_secs(300)).await;
    let v = knife.worlds(id).unwrap();
    assert_eq!(v.worlds.iter().find(|w| w.name == "Imported").and_then(|w| w.generation.as_ref()).map(|g| g.seed.as_str()), Some("12345"));

    // Rename the active world; level-name follows.
    let v = knife.rename_world(id, "Flatland", "Flat2").unwrap();
    assert_eq!(v.active, "Flat2");
    assert!(path.join("Flat2").join("level.dat").is_file() && !path.join("Flatland").exists());

    // Switch back, and delete a world that was never generated.
    knife.create_world(id, CreateWorld { name: "Later".into(), generation: v.defaults.clone(), activate: false }).unwrap();
    let v = knife.set_active_world(id, "world").unwrap();
    assert_eq!(v.active, "world");
    let v = knife.delete_world(id, "Later").unwrap();
    assert!(v.worlds.iter().all(|w| w.name != "Later"));
    assert!(knife.delete_world(id, "../evil").is_err());
    run_once(&knife, id).await;

    // A full backup of the stopped server, then retention keeps manual ones.
    let task = knife.create_backup(id, CreateBackup { scope: BackupScope::Full, note: String::new() }).unwrap();
    wait_task(&knife, task, Duration::from_secs(300)).await;
    let full = knife.backups(id).unwrap().backups.into_iter().find(|b| b.scope == BackupScope::Full).unwrap();
    assert!(full.entries.contains(&"server.properties".to_string()) && full.entries.contains(&"world".to_string()));
    assert!(!full.entries.contains(&"logs".to_string()));
    eprintln!("full backup: {} files, {} bytes zipped from {}", full.files, full.size, full.original_bytes);
    knife.delete_backup(id, &full.id).unwrap();

    let backups_dir = knife.backups(id).unwrap().dir;
    knife.delete_server(id, false).unwrap();
    let _ = std::fs::remove_dir_all(path);
    let _ = std::fs::remove_dir_all(backups_dir);
}
