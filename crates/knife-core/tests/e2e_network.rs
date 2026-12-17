//! End-to-end test for a proxy network: a proxy and a Paper backend that Knife
//! links together, started and stopped as one, with a real (offline) player
//! login going through the proxy to the backend.
//!
//! ```sh
//! KNIFE_E2E=1 cargo test -p knife-core --test e2e_network -- --nocapture
//! ```
//!
//! `KNIFE_E2E_PROXY` selects the proxy (`velocity`, the default, `waterfall` or
//! `bungeecord`), `KNIFE_E2E_PROXY_VERSION` its version and `KNIFE_E2E_VERSION`
//! the backend's Minecraft version (default: latest stable). Waterfall is no
//! longer updated, so pair it with an older backend such as `1.21.1`.

use knife_core::instance::Status;
use knife_core::model::{ForwardingMode, NetworkMember, NetworkSettings};
use knife_core::tasks::TaskState;
use knife_core::{CreateServer, Knife, ServerKind};
use std::io::{Read, Write};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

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

async fn latest(knife: &Knife, kind: ServerKind) -> String {
    let list = knife.game_versions(kind).await.unwrap();
    list.iter().find(|v| v.stable).or(list.first()).expect("a version").id.clone()
}

// -- a minimal Minecraft protocol client ------------------------------------

fn varint(buf: &mut Vec<u8>, v: i32) {
    let mut v = v as u32;
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            buf.push(b);
            return;
        }
        buf.push(b | 0x80);
    }
}

fn string(buf: &mut Vec<u8>, s: &str) {
    varint(buf, s.len() as i32);
    buf.extend_from_slice(s.as_bytes());
}

fn take_varint(data: &[u8], pos: &mut usize) -> i32 {
    let mut out = 0u32;
    for i in 0..5 {
        let b = data[*pos];
        *pos += 1;
        out |= ((b & 0x7f) as u32) << (7 * i);
        if b & 0x80 == 0 {
            break;
        }
    }
    out as i32
}

async fn read_varint(s: &mut TcpStream) -> std::io::Result<i32> {
    let mut out = 0u32;
    for i in 0..5 {
        let b = s.read_u8().await?;
        out |= ((b & 0x7f) as u32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(out as i32);
        }
    }
    Err(std::io::Error::other("varint too long"))
}

struct Conn {
    s: TcpStream,
    threshold: Option<usize>,
}

impl Conn {
    async fn send(&mut self, id: i32, body: &[u8]) {
        let mut data = Vec::new();
        varint(&mut data, id);
        data.extend_from_slice(body);
        let mut frame = Vec::new();
        match self.threshold {
            None => {
                varint(&mut frame, data.len() as i32);
                frame.extend_from_slice(&data);
            }
            Some(t) => {
                let mut inner = Vec::new();
                if data.len() >= t {
                    varint(&mut inner, data.len() as i32);
                    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
                    z.write_all(&data).unwrap();
                    inner.extend_from_slice(&z.finish().unwrap());
                } else {
                    varint(&mut inner, 0);
                    inner.extend_from_slice(&data);
                }
                varint(&mut frame, inner.len() as i32);
                frame.extend_from_slice(&inner);
            }
        }
        self.s.write_all(&frame).await.unwrap();
    }

    /// Returns (packet id, body).
    async fn recv(&mut self) -> std::io::Result<(i32, Vec<u8>)> {
        let len = read_varint(&mut self.s).await? as usize;
        let mut frame = vec![0; len];
        self.s.read_exact(&mut frame).await?;
        let data = match self.threshold {
            None => frame,
            Some(_) => {
                let mut pos = 0;
                let raw = take_varint(&frame, &mut pos) as usize;
                if raw == 0 {
                    frame[pos..].to_vec()
                } else {
                    let mut out = Vec::with_capacity(raw);
                    flate2::read::ZlibDecoder::new(&frame[pos..]).read_to_end(&mut out)?;
                    out
                }
            }
        };
        let mut pos = 0;
        let id = take_varint(&data, &mut pos);
        Ok((id, data[pos..].to_vec()))
    }
}

fn handshake(protocol: i32, port: u16, next: i32) -> Vec<u8> {
    let mut b = Vec::new();
    varint(&mut b, protocol);
    string(&mut b, "127.0.0.1");
    b.extend_from_slice(&port.to_be_bytes());
    varint(&mut b, next);
    b
}

/// The protocol number a server speaks, from its status response.
async fn protocol_of(port: u16) -> i32 {
    let mut c = Conn { s: TcpStream::connect(("127.0.0.1", port)).await.unwrap(), threshold: None };
    c.send(0x00, &handshake(-1, port, 1)).await;
    c.send(0x00, &[]).await;
    let (_, body) = c.recv().await.unwrap();
    let mut pos = 0;
    let n = take_varint(&body, &mut pos) as usize;
    let json: serde_json::Value = serde_json::from_slice(&body[pos..pos + n]).unwrap();
    json["version"]["protocol"].as_i64().expect("protocol in status") as i32
}

/// Log in through the proxy as an offline player and stay connected through
/// the start of the configuration phase, which the backend drives. Returns an
/// error naming any disconnect reason.
async fn join(port: u16, protocol: i32, name: &str) -> Result<(), String> {
    let mut c = Conn { s: TcpStream::connect(("127.0.0.1", port)).await.map_err(|e| e.to_string())?, threshold: None };
    c.send(0x00, &handshake(protocol, port, 2)).await;
    let mut start = Vec::new();
    string(&mut start, name);
    start.extend_from_slice(&[0u8; 16]); // UUID; offline proxies derive their own
    c.send(0x00, &start).await;
    let text = |body: &[u8]| String::from_utf8_lossy(body).into_owned();

    // Login state.
    loop {
        let (id, body) = c.recv().await.map_err(|e| format!("connection closed during login: {e}"))?;
        match id {
            0x00 => return Err(format!("kicked during login: {}", text(&body))),
            0x01 => return Err("the proxy asked for encryption; it is still in online mode".into()),
            0x02 => break,
            0x03 => {
                let mut pos = 0;
                let t = take_varint(&body, &mut pos);
                c.threshold = (t >= 0).then_some(t as usize);
            }
            _ => {}
        }
    }
    c.send(0x03, &[]).await; // Login Acknowledged

    // Configuration state, relayed from the backend. A disconnect here means
    // the proxy could not get the player onto the backend. Otherwise keep the
    // connection up for a few seconds, answering keep-alives, so both sides log it.
    let configure = async {
        loop {
            let (id, body) = c.recv().await.map_err(|e| format!("connection closed during configuration: {e}"))?;
            match id {
                0x02 => return Err::<(), String>(format!("disconnected during configuration: {}", text(&body))),
                0x04 => c.send(0x04, &body).await, // Keep Alive
                0x05 => c.send(0x05, &body).await, // Ping -> Pong
                _ => {}
            }
        }
    };
    match tokio::time::timeout(Duration::from_secs(5), configure).await {
        Ok(Err(e)) => return Err(e),
        _ => {}
    }
    Ok(())
}

/// Let a player without a Minecraft account in, and turn off compression so the
/// test client stays simple. Neither changes how the proxy reaches backends.
fn prepare_proxy_for_test_client(kind: ServerKind, dir: &std::path::Path) {
    let (file, online, compression) = match kind {
        ServerKind::Velocity => ("velocity.toml", ("online-mode = true", "online-mode = false"), ("compression-threshold = 256", "compression-threshold = -1")),
        _ => ("config.yml", ("online_mode: true", "online_mode: false"), ("network_compression_threshold: 256", "network_compression_threshold: -1")),
    };
    let path = dir.join(file);
    let mut text = std::fs::read_to_string(&path).unwrap();
    for (from, to) in [online, compression] {
        if text.contains(from) {
            text = text.replace(from, to);
        } else if from.starts_with("network_compression") {
            text.push_str(&format!("\n{to}\n"));
        } else {
            panic!("{file} has no {from:?}");
        }
    }
    std::fs::write(&path, text).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn proxy_network_start_join_stop() {
    if !enabled() {
        eprintln!("skipped: set KNIFE_E2E=1 to run the end-to-end test");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = std::env::var("KNIFE_E2E_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| temp.path().to_path_buf());
    let knife = Knife::open(&root).unwrap();
    knife.start_background();

    let proxy_kind: ServerKind =
        serde_json::from_value(serde_json::Value::String(std::env::var("KNIFE_E2E_PROXY").unwrap_or_else(|_| "velocity".into())))
            .expect("valid KNIFE_E2E_PROXY");
    assert!(proxy_kind.is_proxy());
    let proxy_version = match std::env::var("KNIFE_E2E_PROXY_VERSION") {
        Ok(v) => v,
        Err(_) => latest(&knife, proxy_kind).await,
    };
    let backend_version = match std::env::var("KNIFE_E2E_VERSION") {
        Ok(v) => v,
        Err(_) => latest(&knife, ServerKind::Paper).await,
    };
    eprintln!("network: {proxy_kind:?} {proxy_version} -> Paper {backend_version}");

    let backend_port = knife.next_free_port(25750);
    let (backend, task) = knife
        .create_server(CreateServer {
            name: "E2E Lobby".into(),
            kind: ServerKind::Paper,
            version: backend_version,
            loader: None,
            memory_mb: Some(1536),
            port: Some(backend_port),
            accept_eula: true,
            java: None,
            location: None,
        })
        .unwrap();
    wait_task(&knife, task, Duration::from_secs(900)).await;

    let proxy_port = knife.next_free_port(25780);
    let (proxy, task) = knife
        .create_server(CreateServer {
            name: "E2E Proxy".into(),
            kind: proxy_kind,
            version: proxy_version,
            loader: None,
            memory_mb: Some(512),
            port: Some(proxy_port),
            accept_eula: true,
            java: None,
            location: None,
        })
        .unwrap();
    wait_task(&knife, task, Duration::from_secs(900)).await;

    // Link them. Velocity uses modern forwarding; BungeeCord and Waterfall use legacy.
    let forwarding = if proxy_kind == ServerKind::Velocity { ForwardingMode::Modern } else { ForwardingMode::Legacy };
    let warnings = knife
        .set_network(
            proxy,
            NetworkSettings {
                members: vec![NetworkMember { name: "lobby".into(), server_id: Some(backend), address: None }],
                forwarding,
                manage_backends: true,
            },
        )
        .unwrap();
    eprintln!("network warnings: {warnings:?}");
    let view = knife.network(proxy).unwrap();
    assert_eq!(view.members.len(), 1);
    assert_eq!(view.port, Some(proxy_port));
    assert_eq!(view.members[0].address, format!("127.0.0.1:{backend_port}"));
    if forwarding == ForwardingMode::Modern {
        assert!(view.has_secret, "modern forwarding needs a secret");
    }
    let props = knife.properties(backend).unwrap();
    assert_eq!(props.values.get("online-mode").map(String::as_str), Some("false"), "backend must trust the proxy");

    prepare_proxy_for_test_client(proxy_kind, &knife.server(proxy).unwrap().path);
    // Newer servers start with the whitelist on; the test player isn't on it.
    knife.update_properties(backend, std::collections::HashMap::from([("white-list".to_string(), "false".to_string())])).unwrap();

    // Starting the proxy starts the backend first.
    knife.start(proxy).await.unwrap();
    wait_status(&knife, backend, &[Status::Running], Duration::from_secs(600)).await;
    wait_status(&knife, proxy, &[Status::Running], Duration::from_secs(300)).await;
    eprintln!("proxy and backend are running");
    assert!(knife_core::ping::ping("127.0.0.1", proxy_port).await.is_some(), "proxy answers pings");

    // A player gets through the proxy into the backend.
    let protocol = protocol_of(backend_port).await;
    join(proxy_port, protocol, "KnifeE2E").await.unwrap_or_else(|e| {
        let tail = |id| knife.console(id).into_iter().rev().take(15).map(|l| l.text).collect::<Vec<_>>().join("\n");
        panic!("join failed: {e}\n-- proxy --\n{}\n-- backend --\n{}", tail(proxy), tail(backend));
    });
    // The proxy logged in to the backend on the player's behalf, and the backend
    // accepted the forwarded identity.
    let deadline = Instant::now() + Duration::from_secs(15);
    let has = |id, f: &dyn Fn(&str) -> bool| knife.console(id).iter().any(|l| f(&l.text));
    while !(has(proxy, &|t| t.contains("KnifeE2E") && t.contains("lobby") && t.contains("has connected"))
        && has(backend, &|t| t.contains("KnifeE2E") && (t.contains("UUID of player") || t.contains("logged in"))))
    {
        assert!(Instant::now() < deadline, "the proxy never connected the player to the backend");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(!has(backend, &|t| t.contains("KnifeE2E") && (t.contains("lost connection") && !t.contains("Disconnected"))), "the backend dropped the player");
    eprintln!("player reached the backend through the proxy");

    // Stopping the proxy stops the backend after it.
    knife.stop(proxy).unwrap();
    wait_status(&knife, proxy, &[Status::Stopped], Duration::from_secs(120)).await;
    wait_status(&knife, backend, &[Status::Stopped], Duration::from_secs(120)).await;
    for id in [proxy, backend] {
        let exit = knife.runtime(id).last_exit.expect("exit recorded");
        assert!(!exit.forced, "a server had to be killed");
        assert!(exit.diagnosis.is_none(), "clean stop was diagnosed as {:?}", exit.diagnosis);
    }

    // Remove from Knife, then delete the files directly (not via the trash).
    let dir = knife.server(proxy).unwrap().path;
    knife.delete_server(proxy, false).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    // Remove from Knife, then delete the files directly (not via the trash).
    let dir = knife.server(backend).unwrap().path;
    knife.delete_server(backend, false).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
