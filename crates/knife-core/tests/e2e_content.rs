//! End-to-end test for plugin installs from Hangar: search, plan, install,
//! verify, then boot Paper and check that it loads the plugin.
//!
//! ```sh
//! KNIFE_E2E=1 cargo test -p knife-core --test e2e_content -- --nocapture
//! ```
//!
//! `KNIFE_E2E_HANGAR_QUERY` narrows the search (default: most downloaded); `KNIFE_E2E_VERSION`
//! the Paper version (default: latest stable).

use knife_core::content::{Provider, SearchSort};
use knife_core::instance::Status;
use knife_core::tasks::TaskState;
use knife_core::{CreateServer, Knife, ServerKind};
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hangar_plugin_install_and_load() {
    if !enabled() {
        eprintln!("skipped: set KNIFE_E2E=1 to run the end-to-end test");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = std::env::var("KNIFE_E2E_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| temp.path().to_path_buf());
    let knife = Knife::open(&root).unwrap();
    knife.start_background();

    let version = match std::env::var("KNIFE_E2E_VERSION") {
        Ok(v) => v,
        Err(_) => knife.game_versions(ServerKind::Paper).await.unwrap().iter().find(|v| v.stable).expect("a version").id.clone(),
    };
    let port = knife.next_free_port(25820);
    let (id, task) = knife
        .create_server(CreateServer {
            name: "E2E Plugins".into(),
            kind: ServerKind::Paper,
            version: version.clone(),
            loader: None,
            memory_mb: Some(1536),
            port: Some(port),
            accept_eula: true,
            java: None,
            location: None,
        })
        .unwrap();
    wait_task(&knife, task, Duration::from_secs(900)).await;
    assert!(knife.content_providers(id).unwrap().contains(&Provider::Hangar), "Paper offers Hangar");

    // Pick a plugin: the named one, or the most downloaded one that installs
    // straight from Hangar (some only link to an external download, which Knife
    // reports instead of installing).
    let query = std::env::var("KNIFE_E2E_HANGAR_QUERY").unwrap_or_default();
    let page = knife.search_content(id, Provider::Hangar, &query, SearchSort::Downloads, 0).await.unwrap();
    eprintln!("hangar search {query:?}: {} results compatible with Paper {version}", page.total);
    let mut picked = None;
    for hit in page.hits.iter().take(15) {
        let Some(v) = knife.content_versions(id, Provider::Hangar, &hit.id).await.unwrap().into_iter().next() else { continue };
        let plan = knife.plan_content_install(id, v.clone(), hit.title.clone(), hit.icon_url.clone()).await.unwrap();
        if plan.problems.is_empty() {
            picked = Some((hit.clone(), v, plan));
            break;
        }
        eprintln!("skipping {}: {:?}", hit.title, plan.problems);
    }
    let (hit, chosen, plan) = picked.expect("a plugin that installs from Hangar");
    eprintln!("picked {} {} by {} for {:?}", hit.title, chosen.version_number, hit.author, chosen.game_versions.last());
    eprintln!("plan: {} item(s), notes {:?}", plan.items.len(), plan.notes);
    let task = knife.execute_content_plan(plan.id).unwrap();
    wait_task(&knife, task, Duration::from_secs(300)).await;

    let installed = knife.installed_content(id).await.unwrap();
    let item = installed
        .iter()
        .find(|i| i.source.as_ref().map(|s| s.provider == Provider::Hangar && s.project_id == hit.id).unwrap_or(false))
        .expect("installed plugin is recorded with its Hangar source");
    let cfg = knife.server(id).unwrap();
    assert!(cfg.path.join(&item.path).is_file(), "{} is on disk", item.path);
    let plugin_name = item.meta.name.clone().unwrap_or(hit.title.clone());
    eprintln!("installed {} as {plugin_name}", item.path);

    // Paper loads it.
    knife.start(id).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        let rt = knife.runtime(id);
        if rt.status == Status::Running {
            break;
        }
        assert!(rt.status != Status::Crashed, "server crashed: {:?}", rt.last_exit);
        assert!(Instant::now() < deadline, "server did not start");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let console: Vec<String> = knife.console(id).into_iter().map(|l| l.text).collect();
    let loaded = console.iter().any(|l| l.contains(&format!("Enabling {plugin_name}")));
    let failed = console.iter().filter(|l| l.contains(&plugin_name) && (l.contains("Error") || l.contains("Could not load"))).cloned().collect::<Vec<_>>();
    assert!(failed.is_empty(), "plugin errors: {failed:?}");
    assert!(loaded, "Paper never enabled {plugin_name}");
    eprintln!("Paper enabled {plugin_name}");

    // Disabling moves it out of the way; Knife keeps track of it.
    knife.stop(id).unwrap();
    while knife.runtime(id).status != Status::Stopped {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    knife.set_content_enabled(id, &item.key, false).unwrap();
    assert!(!cfg.path.join(&item.path).exists() || !knife.installed_content(id).await.unwrap().iter().find(|i| i.key == item.key).unwrap().enabled);
    knife.remove_content(id, &item.key).unwrap();
    assert!(knife.installed_content(id).await.unwrap().iter().all(|i| i.key != item.key));

    // Remove from Knife, then delete the files directly (not via the trash).
    let dir = knife.server(id).unwrap().path;
    knife.delete_server(id, false).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
