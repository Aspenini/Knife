//! End-to-end test for applying a modpack to an existing server, with real files
//! from Modrinth: a pack pins an older Lithium and adds FerriteCore; the server has
//! a newer Lithium, a mod of its own and its own config. Applying puts the pack's
//! Lithium back, adds FerriteCore and keeps the rest; a second pass with the options
//! on takes the pack's config and removes the extra mod.
//!
//! ```sh
//! KNIFE_E2E=1 cargo test -p knife-core --test e2e_apply_modpack -- --nocapture
//! ```

use knife_core::content::pack::{ApplyAction, ApplyModpack};
use knife_core::model::LaunchTarget;
use knife_core::tasks::TaskState;
use knife_core::{ImportServer, Knife, ServerKind};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const MC: &str = "1.21.4";

fn enabled() -> bool {
    std::env::var("KNIFE_E2E").map(|v| v == "1").unwrap_or(false)
}

async fn wait_task(knife: &Knife, id: uuid::Uuid) {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        let t = knife.tasks().into_iter().find(|t| t.id == id).expect("task exists");
        match t.state {
            TaskState::Running => {}
            TaskState::Completed => return,
            other => panic!("task {} ended as {other:?}: {:?}", t.title, t.error),
        }
        assert!(Instant::now() < deadline, "task {} timed out at stage {}", t.title, t.stage);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Fabric versions of a Modrinth project for [`MC`], newest first.
async fn versions(http: &reqwest::Client, project: &str) -> Vec<Value> {
    let url = format!("https://api.modrinth.com/v2/project/{project}/version?loaders=[\"fabric\"]&game_versions=[\"{MC}\"]");
    http.get(url).send().await.unwrap().error_for_status().unwrap().json().await.unwrap()
}

fn primary(v: &Value) -> &Value {
    let files = v["files"].as_array().unwrap();
    files.iter().find(|f| f["primary"].as_bool() == Some(true)).unwrap_or(&files[0])
}

fn pack_entry(v: &Value) -> Value {
    let f = primary(v);
    json!({
        "path": format!("mods/{}", f["filename"].as_str().unwrap()),
        "hashes": { "sha1": f["hashes"]["sha1"], "sha512": f["hashes"]["sha512"] },
        "env": { "client": "required", "server": "required" },
        "downloads": [f["url"]],
        "fileSize": f["size"],
    })
}

fn write_pack(path: &Path, files: Vec<Value>) {
    let index = json!({
        "formatVersion": 1,
        "game": "minecraft",
        "versionId": "1.0.0",
        "name": "Apply Test Pack",
        "files": files,
        "dependencies": { "minecraft": MC, "fabric-loader": "0.16.10" },
    });
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("modrinth.index.json", opts).unwrap();
    zip.write_all(index.to_string().as_bytes()).unwrap();
    zip.start_file("overrides/config/knife-test.json", opts).unwrap();
    zip.write_all(b"from the pack").unwrap();
    zip.finish().unwrap();
}

/// A jar that declares Fabric mod `id`.
fn write_mod(path: &Path, id: &str) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(json!({ "schemaVersion": 1, "id": id, "version": "1.0.0", "name": "Extra Mod" }).to_string().as_bytes()).unwrap();
    zip.finish().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn apply_modpack_to_existing_server() {
    if !enabled() {
        eprintln!("skipped: set KNIFE_E2E=1 to run the end-to-end test");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let knife = Knife::open(temp.path().join("data")).unwrap();
    knife.start_background();
    let http = reqwest::Client::builder().user_agent("knife-e2e-test").build().unwrap();

    let lithium = versions(&http, "lithium").await;
    assert!(lithium.len() >= 2, "need two Lithium versions for {MC}");
    let (newer, older) = (&lithium[0], &lithium[lithium.len() - 1]);
    let ferrite = versions(&http, "ferrite-core").await;
    let ferrite = ferrite.first().expect("a FerriteCore version");
    let newer_file = primary(newer)["filename"].as_str().unwrap().to_string();
    let older_file = primary(older)["filename"].as_str().unwrap().to_string();
    let ferrite_file = primary(ferrite)["filename"].as_str().unwrap().to_string();
    assert_ne!(newer_file, older_file);

    // The pack: the older Lithium and FerriteCore.
    let pack = temp.path().join("pack.mrpack");
    write_pack(&pack, vec![pack_entry(older), pack_entry(ferrite)]);

    // The server: the newer Lithium, a mod of its own, its own config.
    let dir = temp.path().join("server");
    std::fs::create_dir_all(dir.join("mods")).unwrap();
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(dir.join("server.jar"), b"").unwrap();
    std::fs::write(dir.join("config/knife-test.json"), b"mine").unwrap();
    let jar = http.get(primary(newer)["url"].as_str().unwrap()).send().await.unwrap().bytes().await.unwrap();
    std::fs::write(dir.join("mods").join(&newer_file), &jar).unwrap();
    write_mod(&dir.join("mods/extra-mod.jar"), "knife_extra");
    let (id, _) = knife
        .import_server(ImportServer {
            path: dir.clone(),
            name: "Apply".into(),
            kind: ServerKind::Fabric,
            version: MC.into(),
            build: None,
            launch: Some(LaunchTarget::Jar { file: "server.jar".into() }),
            install_software: false,
            memory_mb: Some(1024),
        })
        .unwrap();

    // Preview.
    let preview = knife.preview_apply_modpack(id, pack.clone()).await.unwrap();
    assert_eq!(preview.blocked, None);
    let lith = preview.items.iter().find(|i| i.path.ends_with(&older_file)).expect("Lithium in the preview");
    assert_eq!(lith.action, ApplyAction::Replace, "{lith:?}");
    assert_eq!(lith.replaces, vec![newer_file.clone()]);
    assert_eq!(lith.pack_version.as_deref(), older["version_number"].as_str());
    let fer = preview.items.iter().find(|i| i.path.ends_with(&ferrite_file)).expect("FerriteCore in the preview");
    assert_eq!(fer.action, ApplyAction::Add);
    assert_eq!(preview.extra.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), vec!["extra-mod.jar"]);
    assert_eq!(preview.config_files, 1);

    // Apply with the defaults.
    let task = knife.apply_modpack(id, ApplyModpack { path: pack.clone(), ..Default::default() }).unwrap();
    wait_task(&knife, task).await;
    let mods = |name: &str| dir.join("mods").join(name).is_file();
    assert!(mods(&older_file), "the pack's Lithium is installed");
    assert!(!mods(&newer_file), "the newer Lithium is gone");
    assert!(mods(&ferrite_file), "FerriteCore was added");
    assert!(mods("extra-mod.jar"), "the server's own mod is kept");
    assert_eq!(std::fs::read_to_string(dir.join("config/knife-test.json")).unwrap(), "mine", "configs untouched by default");
    // Knife now knows where the jars came from.
    let installed = knife.installed_content(id).await.unwrap();
    let src = installed.iter().find(|i| i.key == older_file).and_then(|i| i.source.clone()).expect("source recorded");
    assert_eq!(src.version_id, older["id"].as_str().unwrap());

    // Everything matches now.
    let again = knife.preview_apply_modpack(id, pack.clone()).await.unwrap();
    assert!(again.items.iter().all(|i| i.action == ApplyAction::Unchanged), "{:?}", again.items);

    // With the options: the pack's config, and the extra mod removed.
    let task = knife.apply_modpack(id, ApplyModpack { path: pack.clone(), overrides: true, remove_extra: true, ..Default::default() }).unwrap();
    wait_task(&knife, task).await;
    assert_eq!(std::fs::read_to_string(dir.join("config/knife-test.json")).unwrap(), "from the pack");
    assert!(!mods("extra-mod.jar"), "the extra mod was removed");
    assert!(mods(&older_file) && mods(&ferrite_file));

    // A pack for another Minecraft version is refused.
    let other = temp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("server.jar"), b"").unwrap();
    let (other_id, _) = knife
        .import_server(ImportServer {
            path: other,
            name: "Other".into(),
            kind: ServerKind::Fabric,
            version: "1.20.1".into(),
            build: None,
            launch: Some(LaunchTarget::Jar { file: "server.jar".into() }),
            install_software: false,
            memory_mb: Some(1024),
        })
        .unwrap();
    let blocked = knife.preview_apply_modpack(other_id, pack.clone()).await.unwrap();
    assert!(blocked.blocked.is_some());
    let task = knife.apply_modpack(other_id, ApplyModpack { path: pack, ..Default::default() }).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let t = loop {
        let t = knife.tasks().into_iter().find(|t| t.id == task).unwrap();
        if t.state != TaskState::Running {
            break t;
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(t.state, TaskState::Failed, "applying a pack for another version fails");
    println!("applied: Lithium {} -> {}, added {ferrite_file}", newer["version_number"], older["version_number"]);
}
