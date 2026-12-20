//! The `Knife` facade: server registry, creation, import and configuration.

use crate::config::{self, gamerules, schema};
use crate::content::{self, ContentStore, InstallPlan, Provider, SearchSort};
use crate::download::{sha1_file, Http};
use crate::error::{Error, Result};
use crate::events::{Event, EventBus};
use crate::files;
use crate::import::{self, Detected, ForkEntry};
use crate::instance::{Instance, Status};
use crate::java::{self, JavaRequirement, JavaRuntime};
use crate::kind::{KindInfo, ServerKind};
use crate::model::*;
use crate::modpack::{self, ModpackInfo};
use crate::players::{self, ListKind};
use crate::providers::{Catalog, GameVersion, InstallRequest, LoaderVersion};
use crate::proxy;
use crate::store::{self, Paths};
use crate::tasks::{TaskHandle, TaskManager, TaskSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;
use uuid::Uuid;

pub struct Knife {
    pub(crate) paths: Paths,
    pub(crate) http: Http,
    pub(crate) catalog: Catalog,
    pub(crate) bus: EventBus,
    pub(crate) tasks: TaskManager,
    pub(crate) content: ContentStore,
    pub(crate) settings: RwLock<AppSettings>,
    pub(crate) servers: RwLock<Vec<ServerConfig>>,
    pub(crate) instances: Mutex<HashMap<ServerId, Arc<Instance>>>,
    pub(crate) java_cache: Mutex<Option<Vec<JavaRuntime>>>,
    pub(crate) plans: Mutex<HashMap<Uuid, InstallPlan>>,
    pub(crate) crashes: Mutex<HashMap<ServerId, Vec<Instant>>>,
    /// Servers being installed, duplicated or otherwise busy.
    pub(crate) busy: Mutex<HashSet<ServerId>>,
    /// Serialises Java downloads so concurrent starts do not download twice.
    pub(crate) java_lock: tokio::sync::Mutex<()>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateServer {
    pub name: String,
    pub kind: ServerKind,
    pub version: String,
    pub loader: Option<String>,
    pub memory_mb: Option<u32>,
    pub port: Option<u16>,
    /// The user accepted the Minecraft EULA in the creation dialog.
    #[serde(default)]
    pub accept_eula: bool,
    /// Java to use; automatic when omitted.
    #[serde(default)]
    pub java: Option<JavaChoice>,
    /// Folder to create the server in; the servers folder when omitted.
    #[serde(default)]
    pub location: Option<PathBuf>,
}

/// Create a server from a Modrinth modpack (`.mrpack`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateFromModpack {
    pub path: PathBuf,
    pub name: String,
    pub memory_mb: Option<u32>,
    pub port: Option<u16>,
    #[serde(default)]
    pub accept_eula: bool,
    #[serde(default)]
    pub java: Option<JavaChoice>,
    #[serde(default)]
    pub location: Option<PathBuf>,
    /// Manifest paths the user chose not to install.
    #[serde(default)]
    pub excluded: Vec<String>,
}

/// A modpack as shown before installing it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackPreview {
    #[serde(flatten)]
    pub info: ModpackInfo,
    pub java_requirement: JavaRequirement,
}

#[derive(Debug, Clone)]
struct ModpackJob {
    path: PathBuf,
    excluded: HashSet<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportServer {
    pub path: PathBuf,
    pub name: String,
    pub kind: ServerKind,
    pub version: String,
    pub build: Option<String>,
    /// Jar or args file to launch; detected when omitted.
    pub launch: Option<LaunchTarget>,
    /// Download server software when no launchable jar exists.
    #[serde(default)]
    pub install_software: bool,
    pub memory_mb: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPatch {
    pub jvm: Option<JvmSettings>,
    pub server_args: Option<Vec<String>>,
    pub auto_start: Option<bool>,
    pub restart_on_crash: Option<bool>,
    pub schedule: Option<Vec<ScheduleEntry>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertiesView {
    pub exists: bool,
    pub values: BTreeMap<String, String>,
    pub fields: Vec<schema::Field>,
    pub secret_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRulesView {
    /// The world exists and its rules could be read.
    pub available: bool,
    pub running: bool,
    pub world: String,
    pub rules: Vec<GameRuleItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRuleItem {
    pub name: String,
    pub label: String,
    pub value: String,
    pub boolean: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayersView {
    pub online: Vec<String>,
    pub ops: Vec<players::ListEntry>,
    pub whitelist: Vec<players::ListEntry>,
    pub banned: Vec<players::ListEntry>,
    pub banned_ips: Vec<players::ListEntry>,
    pub known: Vec<players::CachedUser>,
    pub online_mode: bool,
    pub whitelist_enabled: bool,
    pub running: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PlayerAction {
    Kick { reason: Option<String> },
    Gamemode { mode: String },
    Message { text: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkMemberView {
    pub name: String,
    pub server_id: Option<ServerId>,
    pub address: String,
    pub server_name: Option<String>,
    pub kind: Option<ServerKind>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkView {
    pub settings: NetworkSettings,
    pub members: Vec<NetworkMemberView>,
    /// Entries in the proxy configuration that Knife does not manage.
    pub external: Vec<proxy::BackendEntry>,
    pub port: Option<u16>,
    pub has_secret: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub id: ServerId,
    pub port: Option<u16>,
    pub address: String,
    /// This computer's address on the local network, if the server listens there.
    pub lan_address: Option<String>,
    pub disk_bytes: u64,
    pub eula_accepted: bool,
    pub java: Option<JavaRuntime>,
    pub java_requirement: Option<JavaRequirement>,
    pub has_icon: bool,
}

pub(crate) fn sanitize_folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '-' })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    if cleaned.is_empty() {
        "server".into()
    } else {
        cleaned
    }
}

fn unique_dir(base: &Path, name: &str) -> PathBuf {
    let folder = sanitize_folder_name(name);
    let mut candidate = base.join(&folder);
    let mut n = 2;
    while candidate.exists() {
        candidate = base.join(format!("{folder}-{n}"));
        n += 1;
    }
    candidate
}

fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::validation("Name", "cannot be empty"));
    }
    if name.chars().count() > 64 {
        return Err(Error::validation("Name", "must be at most 64 characters"));
    }
    Ok(name.to_string())
}

fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("0.0.0.0", port)).is_ok()
}

impl Knife {
    /// Open (or initialise) Knife's data directory.
    pub fn open(root: impl Into<PathBuf>) -> Result<Arc<Knife>> {
        let paths = Paths::new(root);
        std::fs::create_dir_all(&paths.root)?;
        let _ = std::fs::remove_dir_all(paths.temp_dir());
        std::fs::create_dir_all(paths.temp_dir())?;
        let settings = store::load_settings(&paths)?;
        let servers = store::load_servers(&paths)?;
        let bus = EventBus::new();
        let http = Http::new();
        Ok(Arc::new(Knife {
            catalog: Catalog::new(http.clone()),
            content: ContentStore::new(paths.content_meta_dir()),
            tasks: TaskManager::new(bus.clone()),
            http,
            bus,
            settings: RwLock::new(settings),
            servers: RwLock::new(servers),
            instances: Default::default(),
            java_cache: Default::default(),
            plans: Default::default(),
            crashes: Default::default(),
            busy: Default::default(),
            java_lock: Default::default(),
            paths,
        }))
    }

    pub fn events(&self) -> &EventBus {
        &self.bus
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    // -- settings ----------------------------------------------------------

    pub fn settings(&self) -> AppSettings {
        self.settings.read().unwrap().clone()
    }

    pub fn update_settings(&self, mut s: AppSettings) -> Result<AppSettings> {
        if s.servers_dir.as_os_str().is_empty() {
            s.servers_dir = self.paths.default_servers_dir();
        }
        s.console_history = s.console_history.clamp(500, 100_000);
        s.stop_timeout_secs = s.stop_timeout_secs.clamp(10, 900);
        s.default_memory_mb = s.default_memory_mb.clamp(512, 1024 * 1024);
        store::save_settings(&self.paths, &s)?;
        for inst in self.instances.lock().unwrap().values() {
            inst.set_history(s.console_history);
        }
        *self.settings.write().unwrap() = s.clone();
        Ok(s)
    }

    // -- registry ----------------------------------------------------------

    pub fn servers(&self) -> Vec<ServerConfig> {
        let mut list = self.servers.read().unwrap().clone();
        list.sort_by_key(|s| (s.order, s.created_at));
        list
    }

    pub fn server(&self, id: ServerId) -> Result<ServerConfig> {
        self.servers.read().unwrap().iter().find(|s| s.id == id).cloned().ok_or(Error::ServerNotFound)
    }

    fn save_servers(&self) -> Result<()> {
        let list = self.servers.read().unwrap().clone();
        store::save_servers(&self.paths, &list)
    }

    pub(crate) fn put_server(&self, cfg: ServerConfig) -> Result<()> {
        {
            let mut list = self.servers.write().unwrap();
            match list.iter_mut().find(|s| s.id == cfg.id) {
                Some(s) => *s = cfg.clone(),
                None => list.push(cfg.clone()),
            }
        }
        self.save_servers()?;
        self.bus.emit(Event::ServerUpdated(Box::new(cfg)));
        Ok(())
    }

    pub(crate) fn modify(&self, id: ServerId, f: impl FnOnce(&mut ServerConfig) -> Result<()>) -> Result<ServerConfig> {
        let mut cfg = self.server(id)?;
        f(&mut cfg)?;
        self.put_server(cfg.clone())?;
        Ok(cfg)
    }

    pub(crate) fn instance(&self, id: ServerId) -> Arc<Instance> {
        let history = self.settings.read().unwrap().console_history;
        self.instances.lock().unwrap().entry(id).or_insert_with(|| Instance::new(id, self.bus.clone(), history)).clone()
    }

    pub(crate) fn ensure_stopped(&self, id: ServerId) -> Result<()> {
        if self.instances.lock().unwrap().get(&id).map(|i| i.status().is_active()).unwrap_or(false) {
            return Err(Error::Other("Stop the server first.".into()));
        }
        if self.busy.lock().unwrap().contains(&id) {
            return Err(Error::Other("The server is busy with another operation.".into()));
        }
        Ok(())
    }

    pub fn kinds(&self) -> Vec<KindInfo> {
        ServerKind::ALL.iter().map(|k| k.info()).collect()
    }

    pub async fn game_versions(&self, kind: ServerKind) -> Result<Vec<GameVersion>> {
        self.catalog.game_versions(kind).await
    }

    pub async fn loader_versions(&self, kind: ServerKind, game: &str) -> Result<Vec<LoaderVersion>> {
        self.catalog.loader_versions(kind, game).await
    }

    // -- ports -------------------------------------------------------------

    /// Port a server listens on, from its configuration files.
    pub fn server_port(&self, cfg: &ServerConfig) -> Option<u16> {
        if cfg.kind.is_proxy() {
            proxy::proxy_port(cfg.kind, &cfg.path)
        } else if cfg.kind == ServerKind::Pumpkin {
            Some(config::pumpkin::port(&cfg.path))
        } else {
            config::read_properties(&cfg.path).ok()?.get("server-port")?.trim().parse().ok().or(Some(25565))
        }
    }

    /// A port not used by any registered server and free on this machine.
    pub fn next_free_port(&self, start: u16) -> u16 {
        let used: HashSet<u16> = self.servers().iter().filter_map(|s| self.server_port(s)).collect();
        let mut p = start;
        loop {
            if !used.contains(&p) && port_free(p) {
                return p;
            }
            p = p.checked_add(1).unwrap_or(30000);
        }
    }

    // -- Java --------------------------------------------------------------

    pub async fn java_runtimes(&self, refresh: bool) -> Vec<JavaRuntime> {
        if !refresh {
            if let Some(c) = self.java_cache.lock().unwrap().clone() {
                return c;
            }
        }
        let paths = self.paths.clone();
        let list = tokio::task::spawn_blocking(move || java::detect(&paths)).await.unwrap_or_default();
        *self.java_cache.lock().unwrap() = Some(list.clone());
        list
    }

    /// Download a Java runtime in the background.
    pub fn download_java(self: &Arc<Self>, major: u32) -> Uuid {
        let task = self.tasks.create(format!("Java {major}"), None);
        let id = task.id;
        let me = self.clone();
        tokio::spawn(async move {
            let r = java::download(&me.http, &me.paths, JavaRequirement { min: major, max: Some(major.max(17)) }, &task).await;
            me.java_runtimes(true).await;
            task.finish(&r);
        });
        id
    }

    pub async fn remove_java(&self, path: &Path) -> Result<()> {
        let list = self.java_runtimes(false).await;
        let rt = list.into_iter().find(|r| r.path == path && r.managed).ok_or_else(|| Error::other("Only Java runtimes downloaded by Knife can be removed"))?;
        let in_use = self.servers().iter().any(|s| matches!(&s.jvm.java, JavaChoice::Custom { path } if path == &rt.path));
        if in_use {
            return Err(Error::other("This Java runtime is selected by a server. Change that server's Java setting first."));
        }
        java::remove_managed(&self.paths, &rt)?;
        self.java_runtimes(true).await;
        Ok(())
    }

    /// Find or download a runtime meeting the requirement.
    pub(crate) async fn ensure_java(&self, req: JavaRequirement, task: &TaskHandle) -> Result<JavaRuntime> {
        let _guard = self.java_lock.lock().await;
        if let Some(rt) = java::select(&self.java_runtimes(false).await, req) {
            if rt.path.is_file() {
                return Ok(rt);
            }
        }
        if let Some(rt) = java::select(&self.java_runtimes(true).await, req) {
            return Ok(rt);
        }
        if !self.settings().auto_download_java {
            return Err(Error::JavaNotFound { required: req.min });
        }
        let rt = java::download(&self.http, &self.paths, req, task).await?;
        self.java_runtimes(true).await;
        Ok(rt)
    }

    // -- creation ----------------------------------------------------------

    /// Create a new server. Installation runs as a background task; the server is
    /// registered once its software is installed.
    pub fn create_server(self: &Arc<Self>, req: CreateServer) -> Result<(ServerId, Uuid)> {
        self.spawn_create(req, None)
    }

    /// Read a modpack and report what it contains and needs. Nothing is written.
    pub async fn inspect_modpack(&self, path: PathBuf) -> Result<ModpackPreview> {
        if !path.is_file() {
            return Err(Error::validation("Modpack", "file does not exist"));
        }
        let mut info = tokio::task::spawn_blocking(move || modpack::inspect(&path)).await.map_err(|e| Error::other(e.to_string()))??;
        modpack::check_with_modrinth(&self.http, &mut info).await;
        let java_requirement = self.catalog.java_requirement(info.kind, &info.minecraft).await;
        Ok(ModpackPreview { info, java_requirement })
    }

    /// Create a dedicated server from a Modrinth modpack: install the server
    /// software the pack needs, download its server-side files and apply its
    /// overrides. Runs as a background task like [`Knife::create_server`].
    pub fn create_from_modpack(self: &Arc<Self>, req: CreateFromModpack) -> Result<(ServerId, Uuid)> {
        let info = modpack::inspect(&req.path)?;
        let create = CreateServer {
            name: req.name,
            kind: info.kind,
            version: info.minecraft.clone(),
            loader: info.loader.clone(),
            memory_mb: req.memory_mb,
            port: req.port,
            accept_eula: req.accept_eula,
            java: req.java,
            location: req.location,
        };
        let job = ModpackJob { path: req.path, excluded: req.excluded.into_iter().collect() };
        self.spawn_create(create, Some(job))
    }

    fn spawn_create(self: &Arc<Self>, req: CreateServer, modpack: Option<ModpackJob>) -> Result<(ServerId, Uuid)> {
        let name = validate_name(&req.name)?;
        if req.version.trim().is_empty() {
            return Err(Error::validation("Version", "must be selected"));
        }
        let id = Uuid::new_v4();
        let settings = self.settings();
        let parent = req.location.clone().unwrap_or_else(|| settings.servers_dir.clone());
        if req.location.is_some() && !parent.is_dir() {
            return Err(Error::validation("Location", "folder does not exist"));
        }
        std::fs::create_dir_all(&parent)?;
        let dir = unique_dir(&parent, &name);
        let port = match req.port {
            Some(p) => p,
            None => self.next_free_port(req.kind.default_port()),
        };
        let task = self.tasks.create(format!("Creating {name}"), Some(id));
        let task_id = task.id;
        self.busy.lock().unwrap().insert(id);
        let me = self.clone();
        tokio::spawn(async move {
            let result = me.do_create(id, &name, &dir, port, &req, modpack.as_ref(), &task).await;
            if result.is_err() {
                // Only remove what Knife itself created.
                let _ = tokio::fs::remove_dir_all(&dir).await;
            }
            me.busy.lock().unwrap().remove(&id);
            task.finish(&result);
        });
        Ok((id, task_id))
    }

    #[allow(clippy::too_many_arguments)]
    async fn do_create(
        &self,
        id: ServerId,
        name: &str,
        dir: &Path,
        port: u16,
        req: &CreateServer,
        modpack: Option<&ModpackJob>,
        task: &TaskHandle,
    ) -> Result<()> {
        tokio::fs::create_dir_all(dir).await?;
        // Native servers (Pumpkin) need no Java at all.
        let jreq = if req.kind.uses_java() {
            task.stage("Checking Java");
            Some(self.catalog.java_requirement(req.kind, &req.version).await)
        } else {
            None
        };
        let java = match (&req.java, jreq) {
            (_, None) => None,
            (Some(JavaChoice::Custom { path }), Some(jreq)) => {
                let p = path.clone();
                let rt = tokio::task::spawn_blocking(move || java::probe(&p))
                    .await
                    .map_err(|e| Error::other(e.to_string()))?
                    .ok_or_else(|| Error::validation("Java", format!("{} is not a working Java installation", path.display())))?;
                if !jreq.accepts(rt.major) {
                    return Err(Error::validation("Java", format!("Java {} cannot run Minecraft {}; it needs Java {}", rt.major, req.version, jreq.min)));
                }
                Some(rt)
            }
            (_, Some(jreq)) => Some(self.ensure_java(jreq, task).await?),
        };
        let java_path = java.as_ref().map(|j| j.path.clone()).unwrap_or_default();
        task.check()?;
        // Modpacks name the bare Forge version; Knife's Forge installer wants "<mc>-<forge>".
        let mut loader = req.loader.clone();
        if req.kind == ServerKind::Forge {
            if let Some(l) = loader.as_deref().filter(|l| !l.starts_with(&format!("{}-", req.version))) {
                let found = self
                    .catalog
                    .loader_versions(ServerKind::Forge, &req.version)
                    .await
                    .ok()
                    .and_then(|list| {
                        list.into_iter()
                            .map(|v| v.id)
                            .find(|id| id.strip_prefix(&format!("{}-", req.version)).map(|t| t == l || t.starts_with(&format!("{l}-"))).unwrap_or(false))
                    });
                loader = Some(found.unwrap_or_else(|| format!("{}-{l}", req.version)));
            }
        }
        let work = self.paths.cache_dir();
        tokio::fs::create_dir_all(&work).await?;
        let outcome = self
            .catalog
            .install(
                InstallRequest { kind: req.kind, version: &req.version, loader: loader.as_deref(), dir, java: &java_path, work_dir: &work },
                task,
            )
            .await?;
        if let Some(job) = modpack {
            task.check()?;
            modpack::install(&self.http, &job.path, dir, &job.excluded, task).await?;
        }
        task.stage("Writing configuration");
        task.set_cancellable(false);
        if req.kind.is_proxy() {
            proxy::initialize(req.kind, dir, port)?;
        } else if req.kind == ServerKind::Pumpkin {
            config::pumpkin::initialize(dir, port, name)?;
        } else {
            let mut props = config::read_properties(dir)?;
            props.set("server-port", &port.to_string());
            props.set("query.port", &port.to_string());
            if props.get("motd").is_none() {
                props.set("motd", name);
            }
            config::write_properties(dir, &props)?;
            if req.accept_eula {
                config::accept_eula(dir)?;
            }
        }
        let settings = self.settings();
        let memory = req.memory_mb.unwrap_or(settings.default_memory_mb).max(512);
        let order = self.servers().iter().map(|s| s.order).max().unwrap_or(0) + 1;
        let cfg = ServerConfig {
            id,
            name: name.to_string(),
            path: dir.to_path_buf(),
            kind: req.kind,
            version: req.version.clone(),
            build: outcome.build,
            launch: outcome.launch,
            jvm: JvmSettings {
                java: req.java.clone().unwrap_or(JavaChoice::Auto),
                min_memory_mb: memory.min(1024),
                max_memory_mb: memory,
                ..JvmSettings::default()
            },
            server_args: Vec::new(),
            auto_start: false,
            restart_on_crash: true,
            schedule: Vec::new(),
            network: req.kind.is_proxy().then(NetworkSettings::default),
            java_major: jreq.map(|j| j.min),
            created_at: chrono::Utc::now(),
            imported: false,
            order,
            pending_worlds: Vec::new(),
            backup: Default::default(),
        };
        self.put_server(cfg)
    }

    /// Reinstall or change the server software version (world data is kept).
    pub fn change_software(self: &Arc<Self>, id: ServerId, version: String, loader: Option<String>) -> Result<Uuid> {
        self.ensure_stopped(id)?;
        let cfg = self.server(id)?;
        let task = self.tasks.create(format!("Updating {}", cfg.name), Some(id));
        let task_id = task.id;
        self.busy.lock().unwrap().insert(id);
        let me = self.clone();
        tokio::spawn(async move {
            let r = async {
                let jreq = if cfg.kind.uses_java() { Some(me.catalog.java_requirement(cfg.kind, &version).await) } else { None };
                let java_path = match jreq {
                    Some(jreq) => me.ensure_java(jreq, &task).await?.path,
                    None => PathBuf::new(),
                };
                let work = me.paths.cache_dir();
                tokio::fs::create_dir_all(&work).await?;
                let outcome = me
                    .catalog
                    .install(InstallRequest { kind: cfg.kind, version: &version, loader: loader.as_deref(), dir: &cfg.path, java: &java_path, work_dir: &work }, &task)
                    .await?;
                me.modify(id, |c| {
                    c.version = version.clone();
                    c.build = outcome.build.clone();
                    c.launch = outcome.launch.clone();
                    c.java_major = jreq.map(|j| j.min);
                    Ok(())
                })?;
                Ok(())
            }
            .await;
            me.busy.lock().unwrap().remove(&id);
            task.finish(&r);
        });
        Ok(task_id)
    }

    // -- import ------------------------------------------------------------

    pub async fn detect_directory(&self, path: PathBuf) -> Result<Detected> {
        if !path.is_dir() {
            return Err(Error::validation("Folder", "does not exist"));
        }
        if self.servers().iter().any(|s| s.path == path) {
            return Err(Error::Other("This folder is already registered in Knife.".into()));
        }
        tokio::task::spawn_blocking(move || import::detect(&path)).await.map_err(|e| Error::other(e.to_string()))
    }

    /// Register an existing server folder in place. Its files are not modified unless
    /// `install_software` is set and no server jar exists.
    pub fn import_server(self: &Arc<Self>, req: ImportServer) -> Result<(ServerId, Option<Uuid>)> {
        let name = validate_name(&req.name)?;
        if !req.path.is_dir() {
            return Err(Error::validation("Folder", "does not exist"));
        }
        if self.servers().iter().any(|s| s.path == req.path) {
            return Err(Error::Other("This folder is already registered in Knife.".into()));
        }
        let launch = req.launch.clone().or_else(|| import::detect(&req.path).launch);
        let launch_exists = launch
            .as_ref()
            .map(|l| req.path.join(l.file()).is_file())
            .unwrap_or(false);
        if !launch_exists && !req.install_software {
            return Err(Error::Other("No server software was found in this folder. Enable \"Download server software\" to install it.".into()));
        }
        let id = Uuid::new_v4();
        let order = self.servers().iter().map(|s| s.order).max().unwrap_or(0) + 1;
        let memory = req.memory_mb.unwrap_or(self.settings().default_memory_mb);
        let cfg = ServerConfig {
            id,
            name,
            path: req.path.clone(),
            kind: req.kind,
            version: req.version.clone(),
            build: req.build.clone(),
            launch: launch.unwrap_or_default(),
            jvm: JvmSettings { min_memory_mb: memory.min(1024), max_memory_mb: memory, ..JvmSettings::default() },
            server_args: Vec::new(),
            auto_start: false,
            restart_on_crash: false,
            schedule: Vec::new(),
            network: req.kind.is_proxy().then(NetworkSettings::default),
            java_major: None,
            created_at: chrono::Utc::now(),
            imported: true,
            order,
            pending_worlds: Vec::new(),
            backup: Default::default(),
        };
        self.put_server(cfg)?;
        let task = if !launch_exists {
            Some(self.change_software(id, req.version, req.build)?)
        } else {
            None
        };
        Ok((id, task))
    }

    pub fn fork_installation(&self) -> Result<Option<(PathBuf, Vec<ForkEntry>)>> {
        let Some(dir) = import::fork_data_dir() else { return Ok(None) };
        let mut list = import::read_fork(&dir)?;
        let registered: HashSet<PathBuf> = self.servers().into_iter().map(|s| s.path).collect();
        list.retain(|e| !registered.contains(&e.path));
        Ok(Some((dir, list)))
    }

    /// Import the selected servers from a Fork installation (in place).
    pub fn import_fork(&self, names: &[String]) -> Result<Vec<ServerId>> {
        let Some((_, list)) = self.fork_installation()? else { return Err(Error::other("No Fork installation was found")) };
        let mut ids = Vec::new();
        for entry in list.into_iter().filter(|e| names.contains(&e.name) && e.exists) {
            let detected = import::detect(&entry.path);
            let kind = entry.kind.or(detected.kind).ok_or_else(|| Error::other(format!("Could not tell what software {} uses", entry.name)))?;
            let mut jvm = JvmSettings::default();
            if let Some(ram) = entry.max_ram_mb {
                jvm.max_memory_mb = ram.max(512);
                jvm.min_memory_mb = ram.min(1024);
            }
            if let Some(p) = &entry.java_path {
                if Path::new(p).is_file() {
                    jvm.java = JavaChoice::Custom { path: PathBuf::from(p) };
                }
            }
            if let Some(params) = &entry.startup_parameters {
                jvm.extra_args = params.split_whitespace().map(str::to_string).collect();
                jvm.optimized_flags = false;
            }
            let id = Uuid::new_v4();
            let order = self.servers().iter().map(|s| s.order).max().unwrap_or(0) + 1;
            let cfg = ServerConfig {
                id,
                name: entry.name.clone(),
                path: entry.path.clone(),
                kind,
                version: entry.version.clone().or(detected.version).unwrap_or_else(|| "unknown".into()),
                build: detected.build,
                launch: detected.launch.unwrap_or_default(),
                jvm,
                server_args: Vec::new(),
                auto_start: entry.start_with_fork,
                restart_on_crash: false,
                schedule: entry.schedule.clone(),
                network: kind.is_proxy().then(NetworkSettings::default),
                java_major: None,
                created_at: chrono::Utc::now(),
                imported: true,
                order,
                pending_worlds: Vec::new(),
                backup: Default::default(),
            };
            self.put_server(cfg)?;
            ids.push(id);
        }
        Ok(ids)
    }

    // -- management --------------------------------------------------------

    pub fn rename_server(&self, id: ServerId, name: &str) -> Result<ServerConfig> {
        let name = validate_name(name)?;
        self.modify(id, |c| {
            c.name = name;
            Ok(())
        })
    }

    pub fn reorder_servers(&self, ids: &[ServerId]) -> Result<()> {
        {
            let mut list = self.servers.write().unwrap();
            for s in list.iter_mut() {
                if let Some(pos) = ids.iter().position(|i| *i == s.id) {
                    s.order = pos as i64;
                }
            }
        }
        self.save_servers()
    }

    pub fn update_server(&self, id: ServerId, patch: ServerPatch) -> Result<ServerConfig> {
        self.modify(id, |c| {
            if let Some(mut jvm) = patch.jvm {
                if jvm.max_memory_mb < 256 {
                    return Err(Error::validation("Maximum memory", "must be at least 256 MB"));
                }
                jvm.min_memory_mb = jvm.min_memory_mb.clamp(128, jvm.max_memory_mb);
                jvm.extra_args.retain(|a| !a.trim().is_empty());
                for a in &jvm.extra_args {
                    let l = a.to_ascii_lowercase();
                    if l.starts_with("-xmx") || l.starts_with("-xms") {
                        return Err(Error::validation("JVM arguments", "set memory with the memory controls instead of -Xmx/-Xms"));
                    }
                }
                if let JavaChoice::Custom { path } = &jvm.java {
                    if !path.is_file() {
                        return Err(Error::validation("Java", "the selected executable does not exist"));
                    }
                }
                c.jvm = jvm;
            }
            if let Some(a) = patch.server_args {
                c.server_args = a.into_iter().filter(|a| !a.trim().is_empty()).collect();
            }
            if let Some(v) = patch.auto_start {
                c.auto_start = v;
            }
            if let Some(v) = patch.restart_on_crash {
                c.restart_on_crash = v;
            }
            if let Some(mut s) = patch.schedule {
                for e in &mut s {
                    e.hour = e.hour.min(23);
                    e.minute = e.minute.min(59);
                }
                c.schedule = s;
            }
            Ok(())
        })
    }

    /// Copy a server to a new folder under a new name.
    pub fn duplicate_server(self: &Arc<Self>, id: ServerId, name: String) -> Result<(ServerId, Uuid)> {
        self.ensure_stopped(id)?;
        let name = validate_name(&name)?;
        let src = self.server(id)?;
        let dest = unique_dir(&self.settings().servers_dir, &name);
        let new_id = Uuid::new_v4();
        let task = self.tasks.create(format!("Duplicating {}", src.name), Some(new_id));
        let task_id = task.id;
        self.busy.lock().unwrap().insert(id);
        let me = self.clone();
        tokio::spawn(async move {
            task.stage("Copying files");
            let (s, d) = (src.path.clone(), dest.clone());
            let r: Result<()> = async {
                tokio::task::spawn_blocking(move || files::copy_recursive(&s, &d, &["session.lock", "logs", "crash-reports"]))
                    .await
                    .map_err(|e| Error::other(e.to_string()))??;
                let mut cfg = src.clone();
                cfg.id = new_id;
                cfg.name = name.clone();
                cfg.path = dest.clone();
                cfg.created_at = chrono::Utc::now();
                cfg.auto_start = false;
                cfg.order = me.servers().iter().map(|s| s.order).max().unwrap_or(0) + 1;
                // Give the copy its own port so both can run at once.
                let port = me.next_free_port(me.server_port(&src).unwrap_or(src.kind.default_port()) + 1);
                if cfg.kind.is_proxy() {
                    proxy::set_proxy_port(cfg.kind, &dest, port)?;
                } else if cfg.kind == ServerKind::Pumpkin {
                    config::pumpkin::set_port(&dest, port)?;
                } else {
                    let mut props = config::read_properties(&dest)?;
                    props.set("server-port", &port.to_string());
                    props.set("query.port", &port.to_string());
                    config::write_properties(&dest, &props)?;
                }
                me.content.copy_meta(&src, &cfg);
                me.put_server(cfg)
            }
            .await;
            if r.is_err() {
                let _ = tokio::fs::remove_dir_all(&dest).await;
            }
            me.busy.lock().unwrap().remove(&id);
            task.finish(&r);
        });
        Ok((new_id, task_id))
    }

    /// Remove a server from Knife. With `delete_files`, its folder is moved to the trash.
    pub fn delete_server(&self, id: ServerId, delete_files: bool) -> Result<()> {
        self.ensure_stopped(id)?;
        let cfg = self.server(id)?;
        // Detach from any networks.
        for mut proxy_cfg in self.servers().into_iter().filter(|s| s.network.is_some()) {
            if let Some(net) = proxy_cfg.network.as_mut() {
                let before = net.members.len();
                net.members.retain(|m| m.server_id != Some(id));
                if net.members.len() != before {
                    self.put_server(proxy_cfg)?;
                }
            }
        }
        if delete_files && cfg.path.exists() {
            trash::delete(&cfg.path).map_err(|e| Error::other(format!("Could not move the server folder to the trash: {e}")))?;
        }
        self.servers.write().unwrap().retain(|s| s.id != id);
        self.save_servers()?;
        self.content.remove_meta(&cfg);
        self.instances.lock().unwrap().remove(&id);
        self.bus.emit(Event::ServerRemoved { id });
        Ok(())
    }

    /// The public IPv4 address of this internet connection, for players outside the
    /// local network (with the port forwarded). Asks a public IP service, so only
    /// when the user has turned on `public_address`.
    pub async fn public_ip(&self, refresh: bool) -> Result<String> {
        if !self.settings().public_address {
            return Err(Error::Other("Turn on \"Show your public address\" in Settings first.".into()));
        }
        Ok(crate::netaddr::public_ipv4(&self.http, refresh).await?.to_string())
    }

    /// Test from the internet whether players outside the local network can reach a
    /// running server (port forwarding). Asks ifconfig.co, so only when clicked.
    pub async fn check_port_forward(&self, id: ServerId) -> Result<crate::netaddr::PortCheck> {
        let cfg = self.server(id)?;
        if self.instance(id).status() != crate::instance::Status::Running {
            return Err(Error::Other("Start the server first: the check needs it listening on its port.".into()));
        }
        crate::netaddr::check_port(self.server_port(&cfg).unwrap_or(25565)).await
    }

    pub async fn overview(&self, id: ServerId) -> Result<Overview> {
        let cfg = self.server(id)?;
        let port = self.server_port(&cfg);
        let ip = if cfg.kind == ServerKind::Pumpkin {
            config::pumpkin::bind_ip(&cfg.path)
        } else {
            config::read_properties(&cfg.path).ok().and_then(|p| p.get("server-ip").map(str::to_string)).filter(|s| !s.is_empty())
        };
        let path = cfg.path.clone();
        let disk_bytes = tokio::task::spawn_blocking(move || files::dir_size(&path)).await.unwrap_or(0);
        let (java, java_requirement) = match &cfg.jvm.java {
            _ if !cfg.kind.uses_java() => (None, None),
            JavaChoice::Custom { path } => (java::probe(path), None),
            JavaChoice::Auto => {
                let req = match cfg.java_major {
                    Some(m) => java::requirement_for(cfg.kind, m),
                    None => self.catalog.java_requirement(cfg.kind, &cfg.version).await,
                };
                (java::select(&self.java_runtimes(false).await, req), Some(req))
            }
        };
        Ok(Overview {
            id,
            port,
            lan_address: crate::netaddr::lan_ipv4()
                .filter(|lan| crate::netaddr::reachable_on(ip.as_deref(), *lan))
                .map(|lan| format!("{lan}:{}", port.unwrap_or(25565))),
            address: format!("{}:{}", ip.unwrap_or_else(|| "localhost".into()), port.unwrap_or(25565)),
            disk_bytes,
            eula_accepted: !cfg.kind.needs_eula() || config::eula_accepted(&cfg.path),
            java,
            java_requirement,
            has_icon: cfg.path.join("server-icon.png").is_file(),
        })
    }

    // -- configuration -----------------------------------------------------

    pub fn accept_eula(&self, id: ServerId) -> Result<()> {
        config::accept_eula(&self.server(id)?.path)
    }

    pub fn properties(&self, id: ServerId) -> Result<PropertiesView> {
        let cfg = self.server(id)?;
        if cfg.kind.is_proxy() {
            return Err(Error::Unsupported("Proxies do not use server.properties".into()));
        }
        if cfg.kind == ServerKind::Pumpkin {
            let (exists, values) = config::pumpkin::values(&cfg.path)?;
            return Ok(PropertiesView { exists, values, fields: config::pumpkin::fields(), secret_keys: Vec::new() });
        }
        let props = config::read_properties(&cfg.path)?;
        let values = props.entries();
        let secret_keys = values.keys().filter(|k| schema::is_secret_key(k)).cloned().collect();
        Ok(PropertiesView { exists: cfg.path.join(config::SERVER_PROPERTIES).exists(), values, fields: schema::server_properties(&cfg.version), secret_keys })
    }

    pub fn update_properties(&self, id: ServerId, changes: HashMap<String, String>) -> Result<BTreeMap<String, String>> {
        let cfg = self.server(id)?;
        if let Some(port) = changes.get("server-port").and_then(|p| p.parse::<u16>().ok()) {
            let clash = self.servers().into_iter().find(|s| s.id != id && self.server_port(s) == Some(port));
            if let Some(other) = clash {
                return Err(Error::validation("Port", format!("{port} is already used by {}", other.name)));
            }
        }
        if cfg.kind == ServerKind::Pumpkin {
            return config::pumpkin::update(&cfg.path, &changes);
        }
        config::update_properties(&cfg.path, &cfg.version, &changes)
    }

    fn world_dir(&self, cfg: &ServerConfig) -> (String, PathBuf) {
        if cfg.kind == ServerKind::Pumpkin {
            let name = config::pumpkin::level_name(&cfg.path);
            return (name.clone(), cfg.path.join(name));
        }
        let name = config::read_properties(&cfg.path).ok().and_then(|p| p.get("level-name").map(str::to_string)).unwrap_or_else(|| "world".into());
        (name.clone(), cfg.path.join(name))
    }

    pub fn game_rules(&self, id: ServerId) -> Result<GameRulesView> {
        let cfg = self.server(id)?;
        let (world, dir) = self.world_dir(&cfg);
        let running = self.instance(id).status() == Status::Running;
        let rules = gamerules::read(&dir)?;
        Ok(GameRulesView {
            available: rules.as_ref().map(|r| !r.is_empty()).unwrap_or(false),
            running,
            world,
            rules: rules
                .unwrap_or_default()
                .into_iter()
                .map(|r| GameRuleItem { label: gamerules::label(&r.name), name: r.name, value: r.value, boolean: r.boolean })
                .collect(),
        })
    }

    /// Change game rules: through commands while running (so the server does not
    /// overwrite them on save), or directly in level.dat while stopped.
    pub fn set_game_rules(&self, id: ServerId, changes: HashMap<String, String>) -> Result<()> {
        let cfg = self.server(id)?;
        for (k, v) in &changes {
            if !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':' || c == '.') {
                return Err(Error::validation(k, "is not a valid game rule"));
            }
            if v.contains(char::is_whitespace) || v.is_empty() {
                return Err(Error::validation(k, "has an invalid value"));
            }
        }
        let inst = self.instance(id);
        match inst.status() {
            Status::Running => {
                // Paper keeps rules per dimension; the console only reaches the
                // overworld unless the command runs in each dimension.
                let per_world = cfg.kind.is_bukkit() && crate::version::at_least(&cfg.version, "1.13");
                for (k, v) in &changes {
                    let name = gamerules::command_name(k);
                    if per_world {
                        for dim in ["overworld", "the_nether", "the_end"] {
                            inst.send(&format!("execute in minecraft:{dim} run gamerule {name} {v}"))?;
                        }
                    } else {
                        inst.send(&format!("gamerule {name} {v}"))?;
                    }
                }
                Ok(())
            }
            s if s.is_active() => Err(Error::Other("Wait until the server has finished starting.".into())),
            _ => {
                let (_, dir) = self.world_dir(&cfg);
                gamerules::write(&dir, &changes)
            }
        }
    }

    pub fn server_icon(&self, id: ServerId) -> Result<Option<Vec<u8>>> {
        Ok(config::server_icon(&self.server(id)?.path))
    }

    pub fn set_server_icon(&self, id: ServerId, source: &Path) -> Result<()> {
        let bytes = std::fs::read(source)?;
        let cfg = self.server(id)?;
        config::set_server_icon(&cfg.path, &bytes)?;
        if cfg.kind == ServerKind::Pumpkin {
            config::pumpkin::set_favicon(&cfg.path, Some("server-icon.png"))?;
        }
        Ok(())
    }

    pub fn remove_server_icon(&self, id: ServerId) -> Result<()> {
        let cfg = self.server(id)?;
        let p = cfg.path.join("server-icon.png");
        if p.exists() {
            std::fs::remove_file(p)?;
        }
        if cfg.kind == ServerKind::Pumpkin {
            config::pumpkin::set_favicon(&cfg.path, None)?;
        }
        Ok(())
    }

    /// Download a resource pack and compute its SHA-1 for `resource-pack-sha1`.
    pub async fn resource_pack_sha1(&self, url: &str) -> Result<String> {
        let parsed = url::Url::parse(url).map_err(|_| Error::validation("Resource pack URL", "is not a valid URL"))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(Error::validation("Resource pack URL", "must start with http:// or https://"));
        }
        let task = self.tasks.create("Resource pack checksum", None);
        let tmp = self.paths.temp_dir().join(format!("pack-{}.zip", Uuid::new_v4()));
        let r = self.http.download(url, &tmp, None, &task).await;
        let r = match r {
            Ok(()) => {
                let t = tmp.clone();
                tokio::task::spawn_blocking(move || sha1_file(&t)).await.map_err(|e| Error::other(e.to_string())).and_then(|r| r)
            }
            Err(e) => Err(e),
        };
        let _ = tokio::fs::remove_file(&tmp).await;
        task.finish(&r);
        self.tasks.dismiss(task.id);
        r
    }

    // -- players -----------------------------------------------------------

    pub fn players(&self, id: ServerId) -> Result<PlayersView> {
        let cfg = self.server(id)?;
        let inst = self.instance(id);
        let dir = &Self::players_dir(&cfg);
        let lists = !cfg.kind.is_proxy();
        let read = |k| if lists { players::read_list(dir, k).unwrap_or_default() } else { Vec::new() };
        Ok(PlayersView {
            online: inst.players(),
            ops: read(ListKind::Ops),
            whitelist: read(ListKind::Whitelist),
            banned: read(ListKind::BannedPlayers),
            banned_ips: read(ListKind::BannedIps),
            known: if lists { players::known_players(dir) } else { Vec::new() },
            online_mode: Self::online_mode(&cfg),
            whitelist_enabled: if cfg.kind == ServerKind::Pumpkin {
                config::pumpkin::whitelist_enabled(&cfg.path)
            } else {
                config::read_properties(&cfg.path)?.get("white-list").map(|v| v == "true").unwrap_or(false)
            },
            running: inst.status() == Status::Running,
        })
    }

    /// Folder holding `ops.json`, `whitelist.json` and the ban lists.
    fn players_dir(cfg: &ServerConfig) -> PathBuf {
        if cfg.kind == ServerKind::Pumpkin {
            cfg.path.join(config::pumpkin::DATA_DIR)
        } else {
            cfg.path.clone()
        }
    }

    fn online_mode(cfg: &ServerConfig) -> bool {
        if cfg.kind == ServerKind::Pumpkin {
            config::pumpkin::online_mode(&cfg.path)
        } else {
            config::read_properties(&cfg.path).ok().and_then(|p| p.get("online-mode").map(|v| v != "false")).unwrap_or(true)
        }
    }

    /// Add or remove a player (or IP) from a list.
    pub async fn change_player_list(&self, id: ServerId, kind: ListKind, add: bool, key: String, reason: Option<String>) -> Result<()> {
        let cfg = self.server(id)?;
        if cfg.kind.is_proxy() {
            return Err(Error::Unsupported("Player lists are managed on the backend servers".into()));
        }
        let key = key.trim().to_string();
        let reason = reason.map(|r| r.replace(['\n', '\r'], " ")).filter(|r| !r.trim().is_empty());
        if kind != ListKind::BannedIps && add && !players::valid_name(&key) {
            return Err(Error::validation("Player name", "must be 1-16 letters, numbers or underscores"));
        }
        if key.contains(char::is_whitespace) || key.is_empty() {
            return Err(Error::validation("Player", "is not valid"));
        }
        let inst = self.instance(id);
        if inst.status() == Status::Running {
            inst.send(&players::command_for(kind, add, &key, reason.as_deref()))?;
            let bus = self.bus.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(700)).await;
                bus.emit(Event::PlayersChanged { id });
            });
            return Ok(());
        }
        if inst.status().is_active() {
            return Err(Error::Other("Wait until the server has finished starting or stopping.".into()));
        }
        let dir = Self::players_dir(&cfg);
        if add {
            std::fs::create_dir_all(&dir)?;
            if kind == ListKind::BannedIps {
                players::add(&dir, kind, None, Some(&key), reason.as_deref())?;
            } else {
                let online_mode = Self::online_mode(&cfg);
                let known = players::known_players(&dir).into_iter().find(|u| u.name.eq_ignore_ascii_case(&key));
                let profile = match known {
                    Some(u) => players::Profile { uuid: u.uuid, name: u.name },
                    None => players::resolve(&self.http, &key, online_mode).await?,
                };
                players::add(&dir, kind, Some(&profile), None, reason.as_deref())?;
            }
        } else {
            players::remove(&dir, kind, &key)?;
        }
        self.bus.emit(Event::PlayersChanged { id });
        Ok(())
    }

    pub fn player_action(&self, id: ServerId, player: &str, action: PlayerAction) -> Result<()> {
        if !players::valid_name(player) {
            return Err(Error::validation("Player", "is not valid"));
        }
        let cfg = self.server(id)?;
        let inst = self.instance(id);
        if inst.status() != Status::Running {
            return Err(Error::NotRunning);
        }
        let clean = |s: &str| s.replace(['\n', '\r'], " ");
        let cmd = match action {
            PlayerAction::Kick { reason } => match reason.filter(|r| !r.trim().is_empty()) {
                Some(r) => format!("kick {player} {}", clean(&r)),
                None => format!("kick {player}"),
            },
            PlayerAction::Gamemode { mode } => {
                if !["survival", "creative", "adventure", "spectator"].contains(&mode.as_str()) {
                    return Err(Error::validation("Game mode", "is not valid"));
                }
                if cfg.kind.is_proxy() {
                    return Err(Error::Unsupported("Game modes are set on backend servers".into()));
                }
                format!("gamemode {mode} {player}")
            }
            PlayerAction::Message { text } => {
                if cfg.kind.is_proxy() {
                    return Err(Error::Unsupported("Send messages from a backend server".into()));
                }
                format!("tell {player} {}", clean(&text))
            }
        };
        inst.send(&cmd)
    }

    // -- content -----------------------------------------------------------

    pub fn content_providers(&self, id: ServerId) -> Result<Vec<Provider>> {
        Ok(content::Target::providers(self.server(id)?.kind))
    }

    pub async fn installed_content(&self, id: ServerId) -> Result<Vec<content::InstalledItem>> {
        let cfg = self.server(id)?;
        let store = ContentStore::new(self.paths.content_meta_dir());
        tokio::task::spawn_blocking(move || store.installed(&cfg)).await.map_err(|e| Error::other(e.to_string()))?
    }

    pub async fn search_content(&self, id: ServerId, provider: Provider, query: &str, sort: SearchSort, offset: u32) -> Result<content::SearchPage> {
        content::search(&self.http, &self.server(id)?, provider, query, sort, offset).await
    }

    pub async fn content_versions(&self, id: ServerId, provider: Provider, project: &str) -> Result<Vec<content::ContentVersion>> {
        content::compatible_versions(&self.http, &self.server(id)?, provider, project).await
    }

    pub async fn plan_content_install(&self, id: ServerId, version: content::ContentVersion, title: String, icon_url: Option<String>) -> Result<InstallPlan> {
        let cfg = self.server(id)?;
        // Re-validate the chosen version against the server before planning.
        let compatible = content::compatible_versions(&self.http, &cfg, version.provider, &version.project_id).await?;
        let version = compatible
            .into_iter()
            .find(|v| v.id == version.id)
            .ok_or_else(|| Error::Incompatible(format!("This version of {title} is not compatible with {} {}", cfg.kind.name(), cfg.version)))?;
        let plan = content::plan_install(&self.http, &self.content, &cfg, version, title, icon_url).await?;
        self.plans.lock().unwrap().insert(plan.id, plan.clone());
        Ok(plan)
    }

    pub fn execute_content_plan(self: &Arc<Self>, plan_id: Uuid) -> Result<Uuid> {
        let plan = self.plans.lock().unwrap().remove(&plan_id).ok_or_else(|| Error::other("This install plan has expired. Try again."))?;
        let cfg = self.server(plan.server_id)?;
        let first = plan.items.first().map(|i| i.title.clone()).unwrap_or_default();
        let task = self.tasks.create(format!("Installing {first}"), Some(cfg.id));
        let id = task.id;
        let me = self.clone();
        tokio::spawn(async move {
            let r = content::execute_plan(&me.http, &me.content, &cfg, &plan, &me.paths.temp_dir(), &task).await;
            task.finish(&r);
        });
        Ok(id)
    }

    pub async fn check_content_updates(&self, id: ServerId) -> Result<Vec<content::UpdateInfo>> {
        content::check_updates(&self.http, &self.content, &self.server(id)?).await
    }

    /// Plan an update of an installed item to a newer version.
    pub async fn plan_content_update(&self, id: ServerId, update: content::UpdateInfo) -> Result<InstallPlan> {
        let cfg = self.server(id)?;
        let mut plan = content::plan_install(&self.http, &self.content, &cfg, update.latest, update.title, update.icon_url).await?;
        if let Some(first) = plan.items.first_mut() {
            first.replaces = Some(update.key);
        }
        self.plans.lock().unwrap().insert(plan.id, plan.clone());
        Ok(plan)
    }

    pub fn set_content_enabled(&self, id: ServerId, key: &str, enabled: bool) -> Result<()> {
        self.content.set_enabled(&self.server(id)?, key, enabled)
    }

    pub fn remove_content(&self, id: ServerId, key: &str) -> Result<()> {
        self.content.remove(&self.server(id)?, key)
    }

    /// Compare a Modrinth modpack with a server's mods: what applying it would
    /// add, replace or leave as is. Nothing is written.
    pub async fn preview_apply_modpack(&self, id: ServerId, path: PathBuf) -> Result<content::pack::ApplyPreview> {
        content::pack::preview(&self.http, &self.content, &self.server(id)?, &path).await
    }

    /// Make a stopped server's mods match a modpack, as a background task: add the
    /// pack's missing files and put the pack's version of those that differ.
    pub fn apply_modpack(self: &Arc<Self>, id: ServerId, req: content::pack::ApplyModpack) -> Result<Uuid> {
        let cfg = self.server(id)?;
        self.ensure_stopped(id)?;
        // Kept from starting while its files are swapped.
        if !self.busy.lock().unwrap().insert(id) {
            return Err(Error::Other("Knife is already installing files for this server.".into()));
        }
        let name = req.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "modpack".into());
        let task = self.tasks.create(format!("Applying {name} to {}", cfg.name), Some(cfg.id));
        let tid = task.id;
        let me = self.clone();
        tokio::spawn(async move {
            let r = content::pack::apply(&me.http, &me.content, &cfg, &req, &me.paths.temp_dir(), &task).await;
            me.busy.lock().unwrap().remove(&cfg.id);
            task.finish(&r);
        });
        Ok(tid)
    }

    pub fn add_local_content(&self, id: ServerId, files: &[PathBuf]) -> Result<Vec<String>> {
        let cfg = self.server(id)?;
        files.iter().map(|f| self.content.add_local(&cfg, f)).collect()
    }

    // -- networks ----------------------------------------------------------

    pub fn network(&self, proxy_id: ServerId) -> Result<NetworkView> {
        let cfg = self.server(proxy_id)?;
        if !cfg.kind.is_proxy() {
            return Err(Error::Unsupported("Only proxies have networks".into()));
        }
        let settings = cfg.network.clone().unwrap_or_default();
        let entries = proxy::read_backends(cfg.kind, &cfg.path)?;
        let servers = self.servers();
        let members: Vec<NetworkMemberView> = settings
            .members
            .iter()
            .map(|m| {
                let s = m.server_id.and_then(|id| servers.iter().find(|s| s.id == id));
                NetworkMemberView {
                    name: m.name.clone(),
                    server_id: m.server_id,
                    address: s
                        .map(|s| format!("127.0.0.1:{}", self.server_port(s).unwrap_or(25565)))
                        .or(m.address.clone())
                        .unwrap_or_default(),
                    server_name: s.map(|s| s.name.clone()),
                    kind: s.map(|s| s.kind),
                }
            })
            .collect();
        let external = entries.into_iter().filter(|e| !members.iter().any(|m| m.name == e.name)).collect();
        Ok(NetworkView { settings, members, external, port: proxy::proxy_port(cfg.kind, &cfg.path), has_secret: proxy::read_secret(&cfg.path).is_some() })
    }

    /// Save network membership, write the proxy configuration and configure backends.
    /// Returns warnings for the user.
    pub fn set_network(&self, proxy_id: ServerId, settings: NetworkSettings) -> Result<Vec<String>> {
        let cfg = self.server(proxy_id)?;
        if !cfg.kind.is_proxy() {
            return Err(Error::Unsupported("Only proxies have networks".into()));
        }
        let mut names = HashSet::new();
        for m in &settings.members {
            if m.name.trim().is_empty() || !m.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err(Error::validation("Server name", format!("{:?} may only contain letters, numbers, - and _", m.name)));
            }
            if !names.insert(m.name.to_ascii_lowercase()) {
                return Err(Error::validation("Server name", format!("{} is used twice", m.name)));
            }
            if m.server_id == Some(proxy_id) {
                return Err(Error::validation("Server", "a proxy cannot be its own backend"));
            }
            if m.server_id.is_none() && m.address.as_deref().map(|a| a.trim().is_empty()).unwrap_or(true) {
                return Err(Error::validation("Address", format!("{} needs an address", m.name)));
            }
        }
        let servers = self.servers();
        let previous: HashSet<ServerId> = cfg.network.as_ref().map(|n| n.members.iter().filter_map(|m| m.server_id).collect()).unwrap_or_default();
        let current: HashSet<ServerId> = settings.members.iter().filter_map(|m| m.server_id).collect();
        let mut warnings = Vec::new();
        let mut resolved = Vec::new();
        for m in &settings.members {
            match m.server_id {
                Some(sid) => {
                    let s = servers.iter().find(|s| s.id == sid).ok_or(Error::ServerNotFound)?;
                    if s.kind.is_proxy() {
                        return Err(Error::validation("Server", format!("{} is a proxy and cannot be a backend", s.name)));
                    }
                    let port = self.server_port(s).unwrap_or(25565);
                    resolved.push(proxy::ResolvedBackend { name: m.name.clone(), address: format!("127.0.0.1:{port}"), server: Some(s) });
                }
                None => resolved.push(proxy::ResolvedBackend { name: m.name.clone(), address: m.address.clone().unwrap_or_default(), server: None }),
            }
        }
        // Detect port clashes between backends and the proxy.
        let proxy_port = proxy::proxy_port(cfg.kind, &cfg.path);
        let mut ports = HashSet::new();
        for b in resolved.iter().filter(|b| b.server.is_some()) {
            let port = b.address.rsplit(':').next().and_then(|p| p.parse::<u16>().ok());
            if let Some(p) = port {
                if port == proxy_port || !ports.insert(port) {
                    return Err(Error::validation("Port", format!("{} uses port {p} which is already taken in this network", b.name)));
                }
            }
        }
        proxy::write_proxy_config(cfg.kind, &cfg.path, &resolved, settings.forwarding)?;
        for b in &resolved {
            if let Some(s) = b.server {
                warnings.extend(proxy::configure_backend(s, &cfg.path, settings.forwarding)?);
                if self.instances.lock().unwrap().get(&s.id).map(|i| i.status().is_active()).unwrap_or(false) {
                    warnings.push(format!("Restart {} to apply the network settings.", s.name));
                }
            }
        }
        for gone in previous.difference(&current) {
            if let Some(s) = servers.iter().find(|s| s.id == *gone) {
                proxy::release_backend(s)?;
            }
        }
        self.modify(proxy_id, |c| {
            c.network = Some(settings.clone());
            Ok(())
        })?;
        Ok(warnings)
    }

    pub fn set_proxy_port(&self, proxy_id: ServerId, port: u16) -> Result<()> {
        let cfg = self.server(proxy_id)?;
        let clash = self.servers().into_iter().find(|s| s.id != proxy_id && self.server_port(s) == Some(port));
        if let Some(other) = clash {
            return Err(Error::validation("Port", format!("{port} is already used by {}", other.name)));
        }
        proxy::set_proxy_port(cfg.kind, &cfg.path, port)
    }

    // -- files -------------------------------------------------------------

    pub fn root_of(&self, id: ServerId) -> Result<PathBuf> {
        Ok(self.server(id)?.path)
    }

    // -- tasks -------------------------------------------------------------

    pub fn tasks(&self) -> Vec<TaskSnapshot> {
        self.tasks.list()
    }

    pub fn cancel_task(&self, id: Uuid) -> bool {
        self.tasks.cancel(id)
    }

    pub fn dismiss_task(&self, id: Uuid) {
        self.tasks.dismiss(id)
    }

    // -- Knife releases ------------------------------------------------------

    /// A Knife release newer than `current`, if one has been published.
    pub async fn check_knife_release(&self, current: &str) -> Result<Option<crate::release::KnifeRelease>> {
        crate::release::check(&self.http, current).await
    }
}
