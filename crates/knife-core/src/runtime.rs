//! Starting and stopping servers, background monitoring and schedules.

use crate::config;
use crate::error::{Error, Result};
use crate::events::{ConsoleLine, Event, ServerStats};
use crate::instance::{LaunchPlan, RuntimeSnapshot, Status};
use crate::java::{self, JavaRuntime};
use crate::manager::Knife;
use crate::model::*;
use crate::ping;
use crate::proxy;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// G1 tuning commonly recommended for Minecraft servers.
const OPTIMIZED_FLAGS: &[&str] = &[
    "-XX:+UseG1GC",
    "-XX:+ParallelRefProcEnabled",
    "-XX:MaxGCPauseMillis=200",
    "-XX:+UnlockExperimentalVMOptions",
    "-XX:+DisableExplicitGC",
    "-XX:+AlwaysPreTouch",
    "-XX:G1NewSizePercent=30",
    "-XX:G1MaxNewSizePercent=40",
    "-XX:G1HeapRegionSize=8M",
    "-XX:G1ReservePercent=20",
    "-XX:G1HeapWastePercent=5",
    "-XX:G1MixedGCCountTarget=4",
    "-XX:InitiatingHeapOccupancyPercent=15",
    "-XX:G1MixedGCLiveThresholdPercent=90",
    "-XX:G1RSetUpdatingPauseTimePercent=5",
    "-XX:SurvivorRatio=32",
    "-XX:+PerfDisableSharedMem",
    "-XX:MaxTenuringThreshold=1",
];

const CRASH_WINDOW: Duration = Duration::from_secs(10 * 60);
const MAX_CRASH_RESTARTS: usize = 3;

/// Build the java command line for a server.
pub fn build_args(cfg: &ServerConfig, java: &JavaRuntime) -> Vec<String> {
    let mut args = vec![format!("-Xms{}M", cfg.jvm.min_memory_mb.min(cfg.jvm.max_memory_mb)), format!("-Xmx{}M", cfg.jvm.max_memory_mb)];
    if cfg.jvm.optimized_flags && !cfg.kind.is_proxy() && java.major >= 11 {
        args.extend(OPTIMIZED_FLAGS.iter().map(|s| s.to_string()));
    } else if cfg.jvm.optimized_flags && cfg.kind.is_proxy() {
        args.extend(["-XX:+UseG1GC", "-XX:G1HeapRegionSize=4M", "-XX:+UnlockExperimentalVMOptions", "-XX:+ParallelRefProcEnabled", "-XX:+AlwaysPreTouch"].map(String::from));
    }
    // Ask the server's console library for colours even though output is piped,
    // and keep text encoding consistent.
    args.push("-Dterminal.ansi=true".into());
    args.push("-Dterminal.jline=false".into());
    args.push("-Dfile.encoding=UTF-8".into());
    if java.major >= 18 {
        args.push("-Dstdout.encoding=UTF-8".into());
        args.push("-Dstderr.encoding=UTF-8".into());
    }
    args.extend(cfg.jvm.extra_args.iter().cloned());
    match &cfg.launch {
        LaunchTarget::Jar { file } => {
            args.push("-jar".into());
            args.push(file.clone());
        }
        LaunchTarget::Native { .. } => return cfg.server_args.clone(),
        LaunchTarget::ArgsFile { file } => {
            // Args files are platform specific; switch if the server folder moved between systems.
            let file = if cfg!(windows) { file.replace("unix_args.txt", "win_args.txt") } else { file.replace("win_args.txt", "unix_args.txt") };
            args.push(format!("@{file}"));
        }
    }
    if !cfg.kind.is_proxy() {
        args.push("nogui".into());
    }
    args.extend(cfg.server_args.iter().cloned());
    args
}

impl Knife {
    /// Resolve the Java runtime a server should run with.
    async fn java_for(&self, cfg: &ServerConfig, task_title: &str) -> Result<JavaRuntime> {
        match &cfg.jvm.java {
            JavaChoice::Custom { path } => java::probe(path).ok_or_else(|| Error::Other(format!("The selected Java ({}) could not be used. Choose another runtime in Settings.", path.display()))),
            JavaChoice::Auto => {
                let req = match cfg.java_major {
                    Some(m) => java::requirement_for(cfg.kind, m),
                    None => self.catalog.java_requirement(cfg.kind, &cfg.version).await,
                };
                if let Some(rt) = java::select(&self.java_runtimes(false).await, req) {
                    if rt.path.is_file() {
                        return Ok(rt);
                    }
                }
                let task = self.tasks.create(task_title, Some(cfg.id));
                let r = self.ensure_java(req, &task).await;
                task.finish(&r);
                if r.is_ok() {
                    self.tasks.dismiss(task.id);
                }
                r
            }
        }
    }

    /// Start a server. For proxies that manage their backends, the backends start first.
    pub fn start(self: &Arc<Self>, id: ServerId) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
        let me = self.clone();
        Box::pin(async move { me.start_inner(id).await })
    }

    async fn start_inner(self: Arc<Self>, id: ServerId) -> Result<()> {
        let cfg = self.server(id)?;
        if self.busy.lock().unwrap().contains(&id) {
            return Err(Error::Other("Knife is still installing files for this server. Wait until it has finished.".into()));
        }
        let inst = self.instance(id);
        if inst.status().is_active() {
            return Err(Error::AlreadyRunning);
        }
        if !cfg.path.is_dir() {
            return Err(Error::Other(format!("The server folder {} no longer exists.", cfg.path.display())));
        }
        if cfg.kind.needs_eula() && !config::eula_accepted(&cfg.path) {
            return Err(Error::EulaNotAccepted);
        }
        let launch_file = cfg.path.join(cfg.launch.file());
        if !launch_file.is_file() && !matches!(cfg.launch, LaunchTarget::ArgsFile { .. }) {
            return Err(Error::Other(format!("The server software ({}) is missing. Reinstall it from Settings, then Software.", launch_file.file_name().unwrap_or_default().to_string_lossy())));
        }
        // A world created in Knife gets its generation settings on first load.
        self.apply_pending_generation(&cfg)?;

        if let Some(net) = cfg.network.as_ref().filter(|n| n.manage_backends) {
            for m in &net.members {
                if let Some(sid) = m.server_id {
                    if !self.instance(sid).status().is_active() {
                        self.start(sid).await.map_err(|e| Error::Other(format!("Could not start backend {}: {e}", m.name)))?;
                    }
                }
            }
        }

        let port = self.server_port(&cfg);
        if let Some(p) = port {
            let clash = self.servers().into_iter().find(|s| {
                s.id != id && self.instances.lock().unwrap().get(&s.id).map(|i| i.status().is_active()).unwrap_or(false) && self.server_port(s) == Some(p)
            });
            if let Some(other) = clash {
                return Err(Error::Other(format!("Port {p} is used by {}, which is running. Change the port in Settings, then Network.", other.name)));
            }
            if std::net::TcpListener::bind(("0.0.0.0", p)).is_err() {
                return Err(Error::Other(format!("Port {p} is already in use by another program. Close it or change the port in Settings, then Network.")));
            }
        }

        let max_players = if cfg.kind.is_proxy() {
            None
        } else if cfg.kind == crate::ServerKind::Pumpkin {
            config::pumpkin::max_players(&cfg.path)
        } else {
            config::read_properties(&cfg.path).ok().and_then(|p| p.get("max-players").and_then(|v| v.parse().ok()))
        };
        let plan = if let LaunchTarget::Native { .. } = &cfg.launch {
            LaunchPlan {
                program: launch_file.clone(),
                args: cfg.server_args.clone(),
                cwd: cfg.path.clone(),
                stop_command: cfg.kind.stop_command().into(),
                java_label: format!("{} {} (native)", cfg.kind.name(), cfg.version),
                port,
                max_players,
            }
        } else {
            let java = self.java_for(&cfg, &format!("Java for {}", cfg.name)).await?;
            LaunchPlan {
                program: java.path.clone(),
                args: build_args(&cfg, &java),
                cwd: cfg.path.clone(),
                stop_command: cfg.kind.stop_command().into(),
                java_label: format!("Java {} ({})", java.version, java.path.display()),
                port,
                max_players,
            }
        };
        let exit = inst.start(plan)?;
        let me = self.clone();
        tokio::spawn(async move {
            let Ok(outcome) = exit.await else { return };
            if outcome.restart_requested {
                if let Err(e) = me.start(id).await {
                    me.instance(id).system_line(format!("Restart failed: {e}"));
                }
                return;
            }
            if outcome.crashed {
                let Ok(cfg) = me.server(id) else { return };
                if !cfg.restart_on_crash {
                    return;
                }
                let attempts = {
                    let mut map = me.crashes.lock().unwrap();
                    let list = map.entry(id).or_default();
                    list.retain(|t| t.elapsed() < CRASH_WINDOW);
                    list.push(Instant::now());
                    list.len()
                };
                let inst = me.instance(id);
                let startup_failure = inst.snapshot().last_exit.and_then(|e| e.diagnosis).map(|d| ["eula", "java_version", "port_in_use", "missing_jar", "memory_reserve", "client_mod", "mod_conflict"].contains(&d.code.as_str())).unwrap_or(false);
                if startup_failure {
                    inst.system_line("Not restarting automatically: fix the problem above first.");
                    return;
                }
                if attempts > MAX_CRASH_RESTARTS {
                    inst.system_line(format!("The server crashed {MAX_CRASH_RESTARTS} times in 10 minutes; automatic restarts are paused."));
                    return;
                }
                inst.system_line("Restarting automatically in 5 seconds...");
                tokio::time::sleep(Duration::from_secs(5)).await;
                if !inst.status().is_active() {
                    if let Err(e) = me.start(id).await {
                        inst.system_line(format!("Automatic restart failed: {e}"));
                    }
                }
            }
        });
        Ok(())
    }

    fn stop_timeout(&self) -> Duration {
        Duration::from_secs(self.settings().stop_timeout_secs)
    }

    pub fn stop(&self, id: ServerId) -> Result<()> {
        let cfg = self.server(id)?;
        self.instance(id).stop(cfg.kind.stop_command(), self.stop_timeout(), false)?;
        if let Some(net) = cfg.network.as_ref().filter(|n| n.manage_backends) {
            for m in &net.members {
                if let Some(sid) = m.server_id {
                    if let Ok(b) = self.server(sid) {
                        let _ = self.instance(sid).stop(b.kind.stop_command(), self.stop_timeout(), false);
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn restart(self: &Arc<Self>, id: ServerId) -> Result<()> {
        let cfg = self.server(id)?;
        let inst = self.instance(id);
        if !inst.status().is_active() {
            return self.start(id).await;
        }
        inst.stop(cfg.kind.stop_command(), self.stop_timeout(), true)
    }

    pub fn kill(&self, id: ServerId) -> Result<()> {
        let inst = self.instance(id);
        if !inst.status().is_active() {
            return Err(Error::NotRunning);
        }
        inst.system_line("Terminating the process");
        inst.kill();
        Ok(())
    }

    pub fn send_command(&self, id: ServerId, command: &str) -> Result<()> {
        let command = command.trim();
        if command.is_empty() {
            return Ok(());
        }
        self.server(id)?;
        let inst = self.instance(id);
        let command = command.strip_prefix('/').unwrap_or(command);
        inst.send(command)?;
        inst.system_line(format!("> {command}"));
        Ok(())
    }

    pub fn console(&self, id: ServerId) -> Vec<ConsoleLine> {
        self.instance(id).console()
    }

    pub fn clear_console(&self, id: ServerId) {
        self.instance(id).clear_console()
    }

    pub fn runtime(&self, id: ServerId) -> RuntimeSnapshot {
        self.instance(id).snapshot()
    }

    pub fn runtimes(&self) -> Vec<RuntimeSnapshot> {
        self.servers().iter().map(|s| self.instance(s.id).snapshot()).collect()
    }

    pub fn any_running(&self) -> bool {
        self.instances.lock().unwrap().values().any(|i| i.status().is_active())
    }

    /// Stop every running server gracefully and wait for them to exit.
    pub async fn stop_all(&self) {
        let active: Vec<_> = self.instances.lock().unwrap().values().filter(|i| i.status().is_active()).cloned().collect();
        // Proxies first so players are not bounced between backends during shutdown.
        let mut ordered = active.clone();
        ordered.sort_by_key(|i| !self.server(i.id).map(|c| c.kind.is_proxy()).unwrap_or(false));
        for inst in &ordered {
            let cmd = self.server(inst.id).map(|c| c.kind.stop_command()).unwrap_or("stop");
            let _ = inst.stop(cmd, self.stop_timeout(), false);
        }
        let waits = active.iter().map(|i| i.wait_stopped());
        let total = self.stop_timeout() + Duration::from_secs(10);
        let _ = tokio::time::timeout(total, futures_util::future::join_all(waits)).await;
    }

    /// Start background monitoring, schedules and auto-start servers.
    pub fn start_background(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move { me.stats_loop().await });
        let me = self.clone();
        tokio::spawn(async move { me.ping_loop().await });
        let me = self.clone();
        tokio::spawn(async move { me.schedule_loop().await });
        let me = self.clone();
        tokio::spawn(async move {
            for cfg in me.servers().into_iter().filter(|s| s.auto_start) {
                if let Err(e) = me.start(cfg.id).await {
                    me.instance(cfg.id).system_line(format!("Automatic start failed: {e}"));
                }
            }
        });
    }

    async fn stats_loop(self: Arc<Self>) {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let mut sys = System::new();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f32;
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tick.tick().await;
            let active: Vec<(ServerId, u32)> = self.instances.lock().unwrap().values().filter_map(|i| i.pid().map(|p| (i.id, p))).collect();
            if active.is_empty() {
                continue;
            }
            let pids: Vec<Pid> = active.iter().map(|(_, p)| Pid::from_u32(*p)).collect();
            sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, ProcessRefreshKind::nothing().with_cpu().with_memory());
            let stats = active
                .iter()
                .filter_map(|(id, pid)| {
                    let p = sys.process(Pid::from_u32(*pid))?;
                    Some(ServerStats { id: *id, cpu: (p.cpu_usage() / cores).clamp(0.0, 100.0), memory_bytes: p.memory() })
                })
                .collect();
            self.bus.emit(Event::Stats { stats });
        }
    }

    async fn ping_loop(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(8));
        loop {
            tick.tick().await;
            let running: Vec<_> = self.instances.lock().unwrap().values().filter(|i| i.status() == Status::Running).cloned().collect();
            for inst in running {
                let Some(port) = inst.port() else { continue };
                if let Some(r) = ping::ping("127.0.0.1", port).await {
                    inst.update_player_count(r.online, r.max, &r.sample);
                }
            }
        }
    }

    async fn schedule_loop(self: Arc<Self>) {
        use chrono::{Datelike, Timelike};
        let mut last_minute: Option<(u32, u32, u32)> = None;
        let mut tick = tokio::time::interval(Duration::from_secs(10));
        loop {
            tick.tick().await;
            let now = chrono::Local::now();
            let key = (now.ordinal(), now.hour(), now.minute());
            if last_minute == Some(key) {
                continue;
            }
            last_minute = Some(key);
            for cfg in self.servers() {
                for e in cfg.schedule.iter().filter(|e| e.enabled && e.hour as u32 == now.hour() && e.minute as u32 == now.minute()) {
                    let me = self.clone();
                    let (id, action) = (cfg.id, e.action);
                    tokio::spawn(async move { me.run_scheduled(id, action).await });
                }
            }
        }
    }

    async fn run_scheduled(self: Arc<Self>, id: ServerId, action: ScheduledAction) {
        let inst = self.instance(id);
        let active = inst.status().is_active();
        let r = match action {
            ScheduledAction::Start if !active => {
                inst.system_line("Scheduled start");
                self.start(id).await
            }
            ScheduledAction::Stop if active => {
                inst.system_line("Scheduled stop");
                if inst.status() == Status::Running && !self.server(id).map(|c| c.kind.is_proxy()).unwrap_or(true) {
                    let _ = inst.send("say The server will stop in 10 seconds.");
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
                self.stop(id)
            }
            ScheduledAction::Backup => {
                inst.system_line("Scheduled backup");
                self.scheduled_backup(id).map(|_| ())
            }
            ScheduledAction::Restart if active => {
                inst.system_line("Scheduled restart");
                if inst.status() == Status::Running && !self.server(id).map(|c| c.kind.is_proxy()).unwrap_or(true) {
                    let _ = inst.send("say The server will restart in 10 seconds.");
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
                self.restart(id).await
            }
            _ => Ok(()),
        };
        if let Err(e) = r {
            inst.system_line(format!("Scheduled action failed: {e}"));
        }
    }

    /// The forwarding secret of a proxy (shown on request only).
    pub fn forwarding_secret(&self, id: ServerId) -> Result<Option<String>> {
        Ok(proxy::read_secret(&self.server(id)?.path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_args() {
        let cfg = ServerConfig {
            id: uuid::Uuid::new_v4(),
            name: "t".into(),
            path: "/srv".into(),
            kind: crate::ServerKind::Forge,
            version: "1.20.1".into(),
            build: None,
            launch: LaunchTarget::ArgsFile { file: "libraries/net/minecraftforge/forge/1.20.1-47.2.0/unix_args.txt".into() },
            jvm: JvmSettings { min_memory_mb: 1024, max_memory_mb: 4096, extra_args: vec!["-Dfoo=bar".into()], optimized_flags: false, java: JavaChoice::Auto },
            server_args: vec![],
            auto_start: false,
            restart_on_crash: false,
            schedule: vec![],
            network: None,
            java_major: Some(17),
            created_at: chrono::Utc::now(),
            imported: false,
            order: 0,
            pending_worlds: Vec::new(),
            backup: Default::default(),
        };
        let rt = JavaRuntime { path: "/java".into(), major: 17, version: "17".into(), vendor: None, managed: false };
        let args = build_args(&cfg, &rt);
        assert_eq!(args[0], "-Xms1024M");
        assert_eq!(args[1], "-Xmx4096M");
        assert!(args.contains(&"-Dfoo=bar".to_string()));
        let at = args.iter().find(|a| a.starts_with('@')).unwrap();
        if cfg!(windows) {
            assert!(at.ends_with("win_args.txt"));
        } else {
            assert!(at.ends_with("unix_args.txt"));
        }
        assert_eq!(args.last().unwrap(), "nogui");
    }
}
