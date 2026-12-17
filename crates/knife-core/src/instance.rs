//! Supervision of running server processes.

use crate::console::{self, Diagnosis, LineEvent};
use crate::error::{Error, Result};
use crate::events::{ConsoleLine, Event, EventBus};
use crate::model::ServerId;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed,
}

impl Status {
    pub fn is_active(self) -> bool {
        matches!(self, Status::Starting | Status::Running | Status::Stopping)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub at: DateTime<Utc>,
    /// Set when the server exited without being asked to.
    pub diagnosis: Option<Diagnosis>,
    /// Knife had to terminate the process after the stop timeout.
    pub forced: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSnapshot {
    pub id: ServerId,
    pub status: Status,
    pub pid: Option<u32>,
    pub started_at: Option<DateTime<Utc>>,
    pub ready_at: Option<DateTime<Utc>>,
    pub players: Vec<String>,
    pub player_count: Option<u32>,
    pub max_players: Option<u32>,
    pub last_exit: Option<ExitInfo>,
    /// Java used for the current/last run.
    pub java: Option<String>,
}

/// Everything needed to spawn the process.
#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub stop_command: String,
    pub java_label: String,
    pub port: Option<u16>,
    pub max_players: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct ExitOutcome {
    /// Exited without a stop request.
    pub crashed: bool,
    pub restart_requested: bool,
}

enum Control {
    Line(String),
    Kill,
}

struct State {
    status: Status,
    pid: Option<u32>,
    started_at: Option<DateTime<Utc>>,
    ready_at: Option<DateTime<Utc>>,
    players: BTreeSet<String>,
    player_count: Option<u32>,
    max_players: Option<u32>,
    last_exit: Option<ExitInfo>,
    java: Option<String>,
    stop_requested: bool,
    restart_requested: bool,
    forced: bool,
    port: Option<u16>,
    control: Option<mpsc::UnboundedSender<Control>>,
}

pub struct Instance {
    pub id: ServerId,
    state: Mutex<State>,
    console: Mutex<ConsoleBuffer>,
    bus: EventBus,
    status_tx: watch::Sender<Status>,
}

struct ConsoleBuffer {
    lines: VecDeque<ConsoleLine>,
    cap: usize,
    next_seq: u64,
}

impl ConsoleBuffer {
    fn push(&mut self, text: String, system: bool) -> ConsoleLine {
        let line = ConsoleLine { seq: self.next_seq, text, system };
        self.next_seq += 1;
        self.lines.push_back(line.clone());
        while self.lines.len() > self.cap {
            self.lines.pop_front();
        }
        line
    }
}

impl Instance {
    pub fn new(id: ServerId, bus: EventBus, history: usize) -> Arc<Self> {
        let (status_tx, _) = watch::channel(Status::Stopped);
        Arc::new(Instance {
            id,
            state: Mutex::new(State {
                status: Status::Stopped,
                pid: None,
                started_at: None,
                ready_at: None,
                players: BTreeSet::new(),
                player_count: None,
                max_players: None,
                last_exit: None,
                java: None,
                stop_requested: false,
                restart_requested: false,
                forced: false,
                port: None,
                control: None,
            }),
            console: Mutex::new(ConsoleBuffer { lines: VecDeque::new(), cap: history.max(100), next_seq: 0 }),
            bus,
            status_tx,
        })
    }

    pub fn snapshot(&self) -> RuntimeSnapshot {
        let s = self.state.lock().unwrap();
        RuntimeSnapshot {
            id: self.id,
            status: s.status,
            pid: s.pid,
            started_at: s.started_at,
            ready_at: s.ready_at,
            players: s.players.iter().cloned().collect(),
            player_count: s.player_count.or(if s.status == Status::Running { Some(s.players.len() as u32) } else { None }),
            max_players: s.max_players,
            last_exit: s.last_exit.clone(),
            java: s.java.clone(),
        }
    }

    pub fn status(&self) -> Status {
        self.state.lock().unwrap().status
    }

    pub fn pid(&self) -> Option<u32> {
        self.state.lock().unwrap().pid
    }

    pub fn port(&self) -> Option<u16> {
        self.state.lock().unwrap().port
    }

    pub fn subscribe_status(&self) -> watch::Receiver<Status> {
        self.status_tx.subscribe()
    }

    pub fn set_history(&self, cap: usize) {
        self.console.lock().unwrap().cap = cap.max(100);
    }

    pub fn console(&self) -> Vec<ConsoleLine> {
        self.console.lock().unwrap().lines.iter().cloned().collect()
    }

    pub fn clear_console(&self) {
        self.console.lock().unwrap().lines.clear();
        self.bus.emit(Event::ConsoleCleared { id: self.id });
    }

    fn emit_runtime(&self) {
        self.bus.emit(Event::Runtime(self.snapshot()));
    }

    fn set_status(&self, status: Status) {
        self.state.lock().unwrap().status = status;
        let _ = self.status_tx.send(status);
        self.emit_runtime();
    }

    /// Write a Knife status message into the console.
    pub fn system_line(&self, text: impl Into<String>) {
        let line = self.console.lock().unwrap().push(text.into(), true);
        self.bus.emit(Event::Console { id: self.id, lines: vec![line] });
    }

    pub fn update_player_count(&self, online: u32, max: u32, sample: &[String]) {
        let changed = {
            let mut s = self.state.lock().unwrap();
            if s.status != Status::Running {
                return;
            }
            let before = (s.player_count, s.max_players, s.players.len());
            s.player_count = Some(online);
            s.max_players = Some(max);
            if online == 0 {
                s.players.clear();
            }
            for name in sample {
                s.players.insert(name.clone());
            }
            before != (s.player_count, s.max_players, s.players.len())
        };
        if changed {
            self.emit_runtime();
        }
    }

    /// Spawn the server process. The returned receiver resolves when it exits.
    pub fn start(self: &Arc<Self>, plan: LaunchPlan) -> Result<oneshot::Receiver<ExitOutcome>> {
        {
            let s = self.state.lock().unwrap();
            if s.status.is_active() {
                return Err(Error::AlreadyRunning);
            }
        }
        let mut cmd = tokio::process::Command::new(&plan.program);
        cmd.args(&plan.args)
            .current_dir(&plan.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Knife stops servers gracefully before exiting; if the runtime is torn down
            // anyway (a panic, a test harness), do not leave orphaned servers behind.
            .kill_on_drop(true);
        crate::process::hide_window(&mut cmd);
        self.system_line(format!("Starting with {}", plan.java_label));
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = if e.kind() == std::io::ErrorKind::NotFound {
                    format!("Java was not found at {}", plan.program.display())
                } else {
                    format!("Could not start the server: {e}")
                };
                self.system_line(msg.clone());
                return Err(Error::other(msg));
            }
        };
        let (ctl_tx, mut ctl_rx) = mpsc::unbounded_channel::<Control>();
        {
            let mut s = self.state.lock().unwrap();
            s.status = Status::Starting;
            s.pid = child.id();
            s.started_at = Some(Utc::now());
            s.ready_at = None;
            s.players.clear();
            s.player_count = None;
            s.max_players = plan.max_players;
            s.java = Some(plan.java_label.clone());
            s.stop_requested = false;
            s.restart_requested = false;
            s.forced = false;
            s.port = plan.port;
            s.control = Some(ctl_tx);
        }
        let _ = self.status_tx.send(Status::Starting);
        self.emit_runtime();

        let (exit_tx, exit_rx) = oneshot::channel();
        let (line_tx, mut line_rx) = mpsc::channel::<String>(1024);
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        spawn_reader(stdout, line_tx.clone());
        spawn_reader(stderr, line_tx);

        let me = self.clone();
        tokio::spawn(async move {
            let mut pending: Vec<ConsoleLine> = Vec::new();
            let mut tick = tokio::time::interval(Duration::from_millis(50));
            let mut streams_open = true;
            // Set when the server says it failed to start; some loaders leave the
            // JVM running afterwards, so it is stopped if it has not exited by then.
            let mut failed_deadline: Option<tokio::time::Instant> = None;
            let exit_status = loop {
                tokio::select! {
                    line = line_rx.recv(), if streams_open => match line {
                        Some(text) => {
                            if me.handle_line(&text) && failed_deadline.is_none() {
                                failed_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(15));
                            }
                            let l = me.console.lock().unwrap().push(text, false);
                            pending.push(l);
                            if pending.len() >= 500 {
                                me.bus.emit(Event::Console { id: me.id, lines: std::mem::take(&mut pending) });
                            }
                        }
                        None => streams_open = false,
                    },
                    ctl = ctl_rx.recv() => match ctl {
                        Some(Control::Line(cmd)) => {
                            let mut data = cmd.into_bytes();
                            data.push(b'\n');
                            if stdin.write_all(&data).await.is_err() || stdin.flush().await.is_err() {
                                me.system_line("Could not send the command: the server input is closed");
                            }
                        }
                        Some(Control::Kill) => {
                            let _ = child.start_kill();
                        }
                        None => {}
                    },
                    status = child.wait() => break status,
                    _ = async { tokio::time::sleep_until(failed_deadline.unwrap()).await }, if failed_deadline.is_some() => {
                        failed_deadline = None;
                        me.system_line("The server failed to start but did not exit; stopping it");
                        let _ = child.start_kill();
                    }
                    _ = tick.tick() => {
                        if !pending.is_empty() {
                            me.bus.emit(Event::Console { id: me.id, lines: std::mem::take(&mut pending) });
                        }
                    }
                }
            };
            // Drain remaining output.
            while let Ok(Some(text)) = tokio::time::timeout(Duration::from_millis(300), line_rx.recv()).await {
                let l = me.console.lock().unwrap().push(text, false);
                pending.push(l);
            }
            if !pending.is_empty() {
                me.bus.emit(Event::Console { id: me.id, lines: pending });
            }
            let code = exit_status.ok().and_then(|s| s.code());
            let (stop_requested, restart_requested, forced) = {
                let s = me.state.lock().unwrap();
                (s.stop_requested, s.restart_requested, s.forced)
            };
            let crashed = !stop_requested;
            let diagnosis = if crashed {
                let tail: Vec<String> = {
                    let c = me.console.lock().unwrap();
                    c.lines.iter().rev().take(400).filter(|l| !l.system).map(|l| l.text.clone()).collect::<Vec<_>>().into_iter().rev().collect()
                };
                Some(console::diagnose(&tail, code))
            } else {
                None
            };
            {
                let mut s = me.state.lock().unwrap();
                s.status = if crashed { Status::Crashed } else { Status::Stopped };
                s.pid = None;
                s.players.clear();
                s.player_count = None;
                s.control = None;
                s.last_exit = Some(ExitInfo { code, at: Utc::now(), diagnosis: diagnosis.clone(), forced });
            }
            match (&diagnosis, code) {
                (Some(d), _) => me.system_line(format!("Server stopped unexpectedly: {}", d.title)),
                (None, Some(c)) if forced => me.system_line(format!("Server did not stop in time and was terminated (exit code {c})")),
                (None, Some(c)) => me.system_line(format!("Server stopped (exit code {c})")),
                (None, None) => me.system_line("Server stopped"),
            }
            let final_status = if crashed { Status::Crashed } else { Status::Stopped };
            let _ = me.status_tx.send(final_status);
            me.emit_runtime();
            let _ = exit_tx.send(ExitOutcome { crashed, restart_requested });
        });
        Ok(exit_rx)
    }

    /// Track readiness and players from a console line. Returns `true` when the
    /// server reports a startup failure.
    fn handle_line(&self, raw: &str) -> bool {
        let plain = console::strip_ansi(raw);
        let Some(ev) = console::parse_line(&plain) else { return false };
        if ev == LineEvent::StartupFailed {
            return self.status() == Status::Starting;
        }
        let changed = {
            let mut s = self.state.lock().unwrap();
            match ev {
                LineEvent::Started if s.status == Status::Starting => {
                    s.status = Status::Running;
                    s.ready_at = Some(Utc::now());
                    true
                }
                LineEvent::Joined(name) => {
                    let new = s.players.insert(name);
                    let n = s.players.len() as u32;
                    if let Some(c) = s.player_count.as_mut() {
                        *c = n.max(*c);
                    }
                    new
                }
                LineEvent::Left(name) => {
                    let removed = s.players.remove(&name);
                    if removed {
                        if let Some(c) = s.player_count.as_mut() {
                            *c = c.saturating_sub(1);
                        }
                    }
                    removed
                }
                _ => false,
            }
        };
        if changed {
            if self.status() == Status::Running {
                let _ = self.status_tx.send(Status::Running);
            }
            self.emit_runtime();
        }
        false
    }

    /// Send a console command to the server.
    pub fn send(&self, command: &str) -> Result<()> {
        let command = command.trim_end_matches(['\r', '\n']);
        if command.contains(['\r', '\n']) {
            return Err(Error::validation("command", "must be a single line"));
        }
        let s = self.state.lock().unwrap();
        let ctl = s.control.as_ref().ok_or(Error::NotRunning)?;
        ctl.send(Control::Line(command.to_string())).map_err(|_| Error::NotRunning)
    }

    /// Ask the server to stop gracefully; terminate it if it has not exited after `timeout`.
    pub fn stop(self: &Arc<Self>, stop_command: &str, timeout: Duration, restart: bool) -> Result<()> {
        {
            let mut s = self.state.lock().unwrap();
            if !s.status.is_active() {
                return Err(Error::NotRunning);
            }
            if s.stop_requested {
                s.restart_requested |= restart;
                return Ok(());
            }
            s.stop_requested = true;
            s.restart_requested = restart;
        }
        self.set_status(Status::Stopping);
        self.system_line(if restart { "Restarting..." } else { "Stopping..." });
        if self.send(stop_command).is_err() {
            self.kill();
            return Ok(());
        }
        let me = self.clone();
        let mut rx = self.subscribe_status();
        tokio::spawn(async move {
            let wait = async {
                loop {
                    if !rx.borrow().is_active() {
                        break;
                    }
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            };
            if tokio::time::timeout(timeout, wait).await.is_err() {
                me.system_line(format!("The server did not stop within {} seconds; terminating it", timeout.as_secs()));
                me.state.lock().unwrap().forced = true;
                me.kill();
            }
        });
        Ok(())
    }

    /// Terminate the process immediately.
    pub fn kill(&self) {
        let mut s = self.state.lock().unwrap();
        s.stop_requested = true;
        if let Some(ctl) = &s.control {
            let _ = ctl.send(Control::Kill);
        }
    }

    /// Wait until the server is no longer active.
    pub async fn wait_stopped(&self) {
        let mut rx = self.subscribe_status();
        loop {
            if !rx.borrow_and_update().is_active() {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn players(&self) -> Vec<String> {
        self.state.lock().unwrap().players.iter().cloned().collect()
    }
}

fn spawn_reader<R: tokio::io::AsyncRead + Unpin + Send + 'static>(r: R, tx: mpsc::Sender<String>) {
    tokio::spawn(async move {
        let mut reader = BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    while matches!(buf.last(), Some(b'\n' | b'\r')) {
                        buf.pop();
                    }
                    // Strip JLine's carriage-return prompt redraws.
                    let text = String::from_utf8_lossy(&buf);
                    let text = text.rsplit('\r').next().unwrap_or(&text).replace(">\u{8}", "");
                    let text = text.trim_start_matches('>').trim_start_matches('\u{8}').to_string();
                    if tx.send(text).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
}
