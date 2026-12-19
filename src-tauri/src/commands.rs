//! Tauri commands: thin wrappers around `knife-core`.
//! All commands are async so they run on the async runtime and never block the UI thread.

use crate::AppState;
use base64::Engine;
use knife_core::content::{self, InstallPlan, Provider, SearchSort};
use knife_core::files::{self, FileEntry, TextFile};
use knife_core::import::{Detected, ForkEntry};
use knife_core::instance::RuntimeSnapshot;
use knife_core::java::JavaRuntime;
use knife_core::kind::KindInfo;
use knife_core::players::ListKind;
use knife_core::providers::{GameVersion, LoaderVersion};
use knife_core::backup_ops::{BackupsView, CreateBackup};
use knife_core::backups::BackupSettings;
use knife_core::tasks::TaskSnapshot;
use knife_core::world_ops::{CreateWorld, WorldsView};
use knife_core::worlds::Generation;
use knife_core::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use tauri::State;
use uuid::Uuid;

type R<T> = std::result::Result<T, Error>;

fn blocking<T: Send + 'static>(f: impl FnOnce() -> R<T> + Send + 'static) -> impl std::future::Future<Output = R<T>> {
    async move { tokio::task::spawn_blocking(f).await.map_err(|e| Error::other(e.to_string()))? }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: &'static str,
    platform: &'static str,
    data_dir: PathBuf,
    log_dir: PathBuf,
    total_memory: u64,
    /// Running from a portable folder.
    portable: bool,
}

#[tauri::command]
async fn app_info(s: State<'_, AppState>) -> R<AppInfo> {
    let root = s.knife.paths().root.clone();
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
        log_dir: root.join("logs"),
        data_dir: root,
        total_memory: knife_core::total_memory(),
        portable: crate::portable_data_dir().is_some(),
    })
}

#[tauri::command]
async fn get_settings(s: State<'_, AppState>) -> R<AppSettings> {
    Ok(s.knife.settings())
}

#[tauri::command]
async fn update_settings(s: State<'_, AppState>, settings: AppSettings) -> R<AppSettings> {
    s.knife.update_settings(settings)
}

#[tauri::command]
async fn list_kinds(s: State<'_, AppState>) -> R<Vec<KindInfo>> {
    Ok(s.knife.kinds())
}

#[tauri::command]
async fn game_versions(s: State<'_, AppState>, kind: ServerKind) -> R<Vec<GameVersion>> {
    s.knife.game_versions(kind).await
}

#[tauri::command]
async fn loader_versions(s: State<'_, AppState>, kind: ServerKind, game: String) -> R<Vec<LoaderVersion>> {
    s.knife.loader_versions(kind, &game).await
}

#[tauri::command]
async fn java_runtimes(s: State<'_, AppState>, refresh: bool) -> R<Vec<JavaRuntime>> {
    Ok(s.knife.java_runtimes(refresh).await)
}

#[tauri::command]
async fn download_java(s: State<'_, AppState>, major: u32) -> R<Uuid> {
    Ok(s.knife.download_java(major))
}

#[tauri::command]
async fn remove_java(s: State<'_, AppState>, path: PathBuf) -> R<()> {
    s.knife.remove_java(&path).await
}

#[tauri::command]
async fn suggest_port(s: State<'_, AppState>, kind: ServerKind) -> R<u16> {
    Ok(s.knife.next_free_port(kind.default_port()))
}

// -- servers ---------------------------------------------------------------

#[tauri::command]
async fn list_servers(s: State<'_, AppState>) -> R<Vec<ServerConfig>> {
    Ok(s.knife.servers())
}

#[tauri::command]
async fn create_server(s: State<'_, AppState>, request: CreateServer) -> R<(ServerId, Uuid)> {
    s.knife.create_server(request)
}

#[tauri::command]
async fn inspect_modpack(s: State<'_, AppState>, path: PathBuf) -> R<ModpackPreview> {
    s.knife.inspect_modpack(path).await
}

#[tauri::command]
async fn create_from_modpack(s: State<'_, AppState>, request: CreateFromModpack) -> R<(ServerId, Uuid)> {
    let k = s.knife.clone();
    blocking(move || k.create_from_modpack(request)).await
}

#[tauri::command]
async fn detect_directory(s: State<'_, AppState>, path: PathBuf) -> R<Detected> {
    s.knife.detect_directory(path).await
}

#[tauri::command]
async fn import_server(s: State<'_, AppState>, request: ImportServer) -> R<(ServerId, Option<Uuid>)> {
    s.knife.import_server(request)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForkInstallation {
    data_dir: Option<PathBuf>,
    entries: Vec<ForkEntry>,
    fork2_detected: bool,
}

#[tauri::command]
async fn fork_installation(s: State<'_, AppState>) -> R<ForkInstallation> {
    let found = s.knife.fork_installation()?;
    Ok(ForkInstallation {
        data_dir: found.as_ref().map(|f| f.0.clone()),
        entries: found.map(|f| f.1).unwrap_or_default(),
        fork2_detected: knife_core::import::fork2_database().is_some(),
    })
}

#[tauri::command]
async fn import_fork(s: State<'_, AppState>, names: Vec<String>) -> R<Vec<ServerId>> {
    s.knife.import_fork(&names)
}

#[tauri::command]
async fn rename_server(s: State<'_, AppState>, id: ServerId, name: String) -> R<ServerConfig> {
    s.knife.rename_server(id, &name)
}

#[tauri::command]
async fn update_server(s: State<'_, AppState>, id: ServerId, patch: ServerPatch) -> R<ServerConfig> {
    s.knife.update_server(id, patch)
}

#[tauri::command]
async fn duplicate_server(s: State<'_, AppState>, id: ServerId, name: String) -> R<(ServerId, Uuid)> {
    s.knife.duplicate_server(id, name)
}

#[tauri::command]
async fn delete_server(s: State<'_, AppState>, id: ServerId, delete_files: bool) -> R<()> {
    let k = s.knife.clone();
    blocking(move || k.delete_server(id, delete_files)).await
}

#[tauri::command]
async fn reorder_servers(s: State<'_, AppState>, ids: Vec<ServerId>) -> R<()> {
    s.knife.reorder_servers(&ids)
}

#[tauri::command]
async fn change_software(s: State<'_, AppState>, id: ServerId, version: String, loader: Option<String>) -> R<Uuid> {
    s.knife.change_software(id, version, loader)
}

#[tauri::command]
async fn server_overview(s: State<'_, AppState>, id: ServerId) -> R<Overview> {
    s.knife.overview(id).await
}

#[tauri::command]
async fn public_ip(s: State<'_, AppState>, refresh: bool) -> R<String> {
    s.knife.public_ip(refresh).await
}

#[tauri::command]
async fn check_port_forward(s: State<'_, AppState>, id: ServerId) -> R<knife_core::netaddr::PortCheck> {
    s.knife.check_port_forward(id).await
}

// -- runtime ---------------------------------------------------------------

#[tauri::command]
async fn start_server(s: State<'_, AppState>, id: ServerId) -> R<()> {
    s.knife.start(id).await
}

#[tauri::command]
async fn stop_server(s: State<'_, AppState>, id: ServerId) -> R<()> {
    s.knife.stop(id)
}

#[tauri::command]
async fn restart_server(s: State<'_, AppState>, id: ServerId) -> R<()> {
    s.knife.restart(id).await
}

#[tauri::command]
async fn kill_server(s: State<'_, AppState>, id: ServerId) -> R<()> {
    s.knife.kill(id)
}

#[tauri::command]
async fn send_command(s: State<'_, AppState>, id: ServerId, command: String) -> R<()> {
    s.knife.send_command(id, &command)
}

#[tauri::command]
async fn get_console(s: State<'_, AppState>, id: ServerId) -> R<Vec<knife_core::events::ConsoleLine>> {
    Ok(s.knife.console(id))
}

#[tauri::command]
async fn clear_console(s: State<'_, AppState>, id: ServerId) -> R<()> {
    s.knife.clear_console(id);
    Ok(())
}

#[tauri::command]
async fn runtimes(s: State<'_, AppState>) -> R<Vec<RuntimeSnapshot>> {
    Ok(s.knife.runtimes())
}

#[tauri::command]
async fn accept_eula(s: State<'_, AppState>, id: ServerId) -> R<()> {
    s.knife.accept_eula(id)
}

#[tauri::command]
async fn quit_app(app: tauri::AppHandle, s: State<'_, AppState>) -> R<()> {
    s.knife.stop_all().await;
    app.exit(0);
    Ok(())
}

/// A newer Knife release on GitHub, if there is one. Knife only links to it;
/// it never downloads or installs anything itself.
#[tauri::command]
async fn check_for_update(s: State<'_, AppState>) -> R<Option<knife_core::release::KnifeRelease>> {
    s.knife.check_knife_release(env!("CARGO_PKG_VERSION")).await
}

// -- configuration ---------------------------------------------------------

#[tauri::command]
async fn get_properties(s: State<'_, AppState>, id: ServerId) -> R<PropertiesView> {
    s.knife.properties(id)
}

#[tauri::command]
async fn update_properties(s: State<'_, AppState>, id: ServerId, changes: HashMap<String, String>) -> R<BTreeMap<String, String>> {
    s.knife.update_properties(id, changes)
}

// -- worlds ----------------------------------------------------------------

#[tauri::command]
async fn get_worlds(s: State<'_, AppState>, id: ServerId) -> R<WorldsView> {
    let k = s.knife.clone();
    blocking(move || k.worlds(id)).await
}

#[tauri::command]
async fn create_world(s: State<'_, AppState>, id: ServerId, request: CreateWorld) -> R<WorldsView> {
    let k = s.knife.clone();
    blocking(move || k.create_world(id, request)).await
}

#[tauri::command]
async fn update_pending_world(s: State<'_, AppState>, id: ServerId, name: String, generation: Generation) -> R<WorldsView> {
    let k = s.knife.clone();
    blocking(move || k.update_pending_world(id, &name, generation)).await
}

#[tauri::command]
async fn set_active_world(s: State<'_, AppState>, id: ServerId, name: String) -> R<WorldsView> {
    let k = s.knife.clone();
    blocking(move || k.set_active_world(id, &name)).await
}

#[tauri::command]
async fn rename_world(s: State<'_, AppState>, id: ServerId, name: String, new_name: String) -> R<WorldsView> {
    let k = s.knife.clone();
    blocking(move || k.rename_world(id, &name, &new_name)).await
}

#[tauri::command]
async fn delete_world(s: State<'_, AppState>, id: ServerId, name: String) -> R<WorldsView> {
    let k = s.knife.clone();
    blocking(move || k.delete_world(id, &name)).await
}

#[tauri::command]
async fn import_world(s: State<'_, AppState>, id: ServerId, source: PathBuf, name: Option<String>) -> R<Uuid> {
    s.knife.import_world(id, source, name)
}

#[tauri::command]
async fn get_world_game_rules(s: State<'_, AppState>, id: ServerId, world: Option<String>) -> R<GameRulesView> {
    let k = s.knife.clone();
    blocking(move || k.world_game_rules(id, world.as_deref())).await
}

#[tauri::command]
async fn set_world_game_rules(s: State<'_, AppState>, id: ServerId, world: Option<String>, changes: HashMap<String, String>) -> R<()> {
    let k = s.knife.clone();
    blocking(move || k.set_world_game_rules(id, world.as_deref(), changes)).await
}

// -- backups ---------------------------------------------------------------

#[tauri::command]
async fn get_backups(s: State<'_, AppState>, id: ServerId) -> R<BackupsView> {
    let k = s.knife.clone();
    blocking(move || k.backups(id)).await
}

#[tauri::command]
async fn create_backup(s: State<'_, AppState>, id: ServerId, request: CreateBackup) -> R<Uuid> {
    s.knife.create_backup(id, request)
}

#[tauri::command]
async fn restore_backup(s: State<'_, AppState>, id: ServerId, backup_id: String, safety_backup: bool) -> R<Uuid> {
    s.knife.restore_backup(id, &backup_id, safety_backup)
}

#[tauri::command]
async fn delete_backup(s: State<'_, AppState>, id: ServerId, backup_id: String) -> R<BackupsView> {
    let k = s.knife.clone();
    blocking(move || k.delete_backup(id, &backup_id)).await
}

#[tauri::command]
async fn set_backup_settings(s: State<'_, AppState>, id: ServerId, settings: BackupSettings) -> R<BackupsView> {
    let k = s.knife.clone();
    blocking(move || k.set_backup_settings(id, settings)).await
}

#[tauri::command]
async fn get_game_rules(s: State<'_, AppState>, id: ServerId) -> R<GameRulesView> {
    let k = s.knife.clone();
    blocking(move || k.game_rules(id)).await
}

#[tauri::command]
async fn set_game_rules(s: State<'_, AppState>, id: ServerId, changes: HashMap<String, String>) -> R<()> {
    let k = s.knife.clone();
    blocking(move || k.set_game_rules(id, changes)).await
}

#[tauri::command]
async fn get_icon(s: State<'_, AppState>, id: ServerId) -> R<Option<String>> {
    Ok(s.knife.server_icon(id)?.map(|b| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b))))
}

#[tauri::command]
async fn set_icon(s: State<'_, AppState>, id: ServerId, path: PathBuf) -> R<()> {
    let k = s.knife.clone();
    blocking(move || k.set_server_icon(id, &path)).await
}

#[tauri::command]
async fn remove_icon(s: State<'_, AppState>, id: ServerId) -> R<()> {
    s.knife.remove_server_icon(id)
}

#[tauri::command]
async fn resource_pack_sha1(s: State<'_, AppState>, url: String) -> R<String> {
    s.knife.resource_pack_sha1(&url).await
}

// -- players ---------------------------------------------------------------

#[tauri::command]
async fn get_players(s: State<'_, AppState>, id: ServerId) -> R<PlayersView> {
    s.knife.players(id)
}

#[tauri::command]
async fn change_player_list(s: State<'_, AppState>, id: ServerId, list: ListKind, add: bool, key: String, reason: Option<String>) -> R<()> {
    s.knife.change_player_list(id, list, add, key, reason).await
}

#[tauri::command]
async fn player_action(s: State<'_, AppState>, id: ServerId, player: String, action: PlayerAction) -> R<()> {
    s.knife.player_action(id, &player, action)
}

// -- content ---------------------------------------------------------------

#[tauri::command]
async fn content_providers(s: State<'_, AppState>, id: ServerId) -> R<Vec<Provider>> {
    s.knife.content_providers(id)
}

#[tauri::command]
async fn installed_content(s: State<'_, AppState>, id: ServerId) -> R<Vec<content::InstalledItem>> {
    s.knife.installed_content(id).await
}

#[tauri::command]
async fn search_content(s: State<'_, AppState>, id: ServerId, provider: Provider, query: String, sort: SearchSort, offset: u32) -> R<content::SearchPage> {
    s.knife.search_content(id, provider, &query, sort, offset).await
}

#[tauri::command]
async fn content_versions(s: State<'_, AppState>, id: ServerId, provider: Provider, project: String) -> R<Vec<content::ContentVersion>> {
    s.knife.content_versions(id, provider, &project).await
}

#[tauri::command]
async fn plan_content_install(s: State<'_, AppState>, id: ServerId, version: content::ContentVersion, title: String, icon_url: Option<String>) -> R<InstallPlan> {
    s.knife.plan_content_install(id, version, title, icon_url).await
}

#[tauri::command]
async fn execute_content_plan(s: State<'_, AppState>, plan_id: Uuid) -> R<Uuid> {
    s.knife.execute_content_plan(plan_id)
}

#[tauri::command]
async fn check_content_updates(s: State<'_, AppState>, id: ServerId) -> R<Vec<content::UpdateInfo>> {
    s.knife.check_content_updates(id).await
}

#[tauri::command]
async fn plan_content_update(s: State<'_, AppState>, id: ServerId, update: content::UpdateInfo) -> R<InstallPlan> {
    s.knife.plan_content_update(id, update).await
}

#[tauri::command]
async fn set_content_enabled(s: State<'_, AppState>, id: ServerId, key: String, enabled: bool) -> R<()> {
    s.knife.set_content_enabled(id, &key, enabled)
}

#[tauri::command]
async fn remove_content(s: State<'_, AppState>, id: ServerId, key: String) -> R<()> {
    let k = s.knife.clone();
    blocking(move || k.remove_content(id, &key)).await
}

#[tauri::command]
async fn add_local_content(s: State<'_, AppState>, id: ServerId, paths: Vec<PathBuf>) -> R<Vec<String>> {
    let k = s.knife.clone();
    blocking(move || k.add_local_content(id, &paths)).await
}

#[tauri::command]
async fn preview_apply_modpack(s: State<'_, AppState>, id: ServerId, path: PathBuf) -> R<content::pack::ApplyPreview> {
    s.knife.preview_apply_modpack(id, path).await
}

#[tauri::command]
async fn apply_modpack(s: State<'_, AppState>, id: ServerId, request: content::pack::ApplyModpack) -> R<Uuid> {
    s.knife.apply_modpack(id, request)
}

// -- networks --------------------------------------------------------------

#[tauri::command]
async fn get_network(s: State<'_, AppState>, id: ServerId) -> R<NetworkView> {
    s.knife.network(id)
}

#[tauri::command]
async fn set_network(s: State<'_, AppState>, id: ServerId, settings: NetworkSettings) -> R<Vec<String>> {
    s.knife.set_network(id, settings)
}

#[tauri::command]
async fn set_proxy_port(s: State<'_, AppState>, id: ServerId, port: u16) -> R<()> {
    s.knife.set_proxy_port(id, port)
}

#[tauri::command]
async fn forwarding_secret(s: State<'_, AppState>, id: ServerId) -> R<Option<String>> {
    s.knife.forwarding_secret(id)
}

// -- files -----------------------------------------------------------------

#[tauri::command]
async fn list_files(s: State<'_, AppState>, id: ServerId, path: String) -> R<Vec<FileEntry>> {
    let root = s.knife.root_of(id)?;
    blocking(move || files::list(&root, &path)).await
}

#[tauri::command]
async fn read_file(s: State<'_, AppState>, id: ServerId, path: String) -> R<TextFile> {
    let root = s.knife.root_of(id)?;
    blocking(move || files::read_text(&root, &path)).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SaveResult {
    saved: bool,
    syntax_error: Option<String>,
    modified: Option<String>,
}

#[tauri::command]
async fn write_file(
    s: State<'_, AppState>,
    id: ServerId,
    path: String,
    content: String,
    expected_modified: Option<chrono::DateTime<chrono::Utc>>,
    force: bool,
) -> R<SaveResult> {
    let root = s.knife.root_of(id)?;
    if !force {
        if let Some(err) = knife_core::config::check_syntax(&path, &content) {
            return Ok(SaveResult { saved: false, syntax_error: Some(err), modified: None });
        }
    }
    let saved = blocking(move || files::write_text(&root, &path, &content, expected_modified)).await?;
    Ok(SaveResult { saved: true, syntax_error: None, modified: saved.modified.map(|m| m.to_rfc3339()) })
}

#[tauri::command]
async fn create_file(s: State<'_, AppState>, id: ServerId, parent: String, name: String, dir: bool) -> R<String> {
    let root = s.knife.root_of(id)?;
    blocking(move || files::create(&root, &parent, &name, dir)).await
}

#[tauri::command]
async fn rename_file(s: State<'_, AppState>, id: ServerId, path: String, name: String) -> R<String> {
    let root = s.knife.root_of(id)?;
    blocking(move || files::rename(&root, &path, &name)).await
}

#[tauri::command]
async fn delete_files(s: State<'_, AppState>, id: ServerId, paths: Vec<String>) -> R<()> {
    let root = s.knife.root_of(id)?;
    blocking(move || files::delete(&root, &paths)).await
}

#[tauri::command]
async fn import_files(s: State<'_, AppState>, id: ServerId, parent: String, sources: Vec<PathBuf>) -> R<Vec<String>> {
    let root = s.knife.root_of(id)?;
    blocking(move || files::import(&root, &parent, &sources)).await
}

#[tauri::command]
async fn absolute_path(s: State<'_, AppState>, id: ServerId, path: String) -> R<PathBuf> {
    let root = s.knife.root_of(id)?;
    files::resolve(&root, &path)
}

// -- tasks -----------------------------------------------------------------

#[tauri::command]
async fn list_tasks(s: State<'_, AppState>) -> R<Vec<TaskSnapshot>> {
    Ok(s.knife.tasks())
}

#[tauri::command]
async fn cancel_task(s: State<'_, AppState>, id: Uuid) -> R<bool> {
    Ok(s.knife.cancel_task(id))
}

#[tauri::command]
async fn dismiss_task(s: State<'_, AppState>, id: Uuid) -> R<()> {
    s.knife.dismiss_task(id);
    Ok(())
}

pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        app_info,
        get_settings,
        update_settings,
        list_kinds,
        game_versions,
        loader_versions,
        java_runtimes,
        download_java,
        remove_java,
        suggest_port,
        list_servers,
        create_server,
        inspect_modpack,
        create_from_modpack,
        detect_directory,
        import_server,
        fork_installation,
        import_fork,
        rename_server,
        update_server,
        duplicate_server,
        delete_server,
        reorder_servers,
        change_software,
        server_overview,
        public_ip,
        check_port_forward,
        start_server,
        stop_server,
        restart_server,
        kill_server,
        send_command,
        get_console,
        clear_console,
        runtimes,
        accept_eula,
        quit_app,
        check_for_update,
        get_properties,
        update_properties,
        get_game_rules,
        set_game_rules,
        get_worlds,
        create_world,
        update_pending_world,
        set_active_world,
        rename_world,
        delete_world,
        import_world,
        get_world_game_rules,
        set_world_game_rules,
        get_backups,
        create_backup,
        restore_backup,
        delete_backup,
        set_backup_settings,
        get_icon,
        set_icon,
        remove_icon,
        resource_pack_sha1,
        get_players,
        change_player_list,
        player_action,
        content_providers,
        installed_content,
        search_content,
        content_versions,
        plan_content_install,
        execute_content_plan,
        check_content_updates,
        plan_content_update,
        set_content_enabled,
        remove_content,
        add_local_content,
        preview_apply_modpack,
        apply_modpack,
        get_network,
        set_network,
        set_proxy_port,
        forwarding_secret,
        list_files,
        read_file,
        write_file,
        create_file,
        rename_file,
        delete_files,
        import_files,
        absolute_path,
        list_tasks,
        cancel_task,
        dismiss_task,
    ]
}
