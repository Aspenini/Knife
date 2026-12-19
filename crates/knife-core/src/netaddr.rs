//! Addresses players use to reach a server: this computer's address on the local
//! network, and the public address of the internet connection (for port forwarding).
//!
//! The local address comes from the routing table: a UDP socket is "connected" to a
//! documentation-only address, which sends nothing. The public address is asked of
//! a public IP service, only when the user has turned that on. The port-forward
//! check asks ifconfig.co, when the user clicks it, to connect back to this
//! connection's own address.

use crate::download::{Http, USER_AGENT};
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Services that answer with the caller's IPv4 address as plain text, tried in order.
const SERVICES: &[&str] = &["https://api.ipify.org", "https://ipv4.icanhazip.com", "https://checkip.amazonaws.com"];
const TIMEOUT: Duration = Duration::from_secs(6);
const CACHE_FOR: Duration = Duration::from_secs(10 * 60);

static CACHE: Mutex<Option<(Instant, Ipv4Addr)>> = Mutex::new(None);

/// This computer's IPv4 address on the network its default route uses.
pub fn lan_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // TEST-NET-1 (RFC 5737): never routed on the internet, and connecting a UDP
    // socket only picks the interface; no packet is sent.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() => Some(ip),
        _ => None,
    }
}

/// The public IPv4 address of this internet connection. Cached for ten minutes
/// unless `refresh` is set.
pub async fn public_ipv4(http: &Http, refresh: bool) -> Result<Ipv4Addr> {
    if !refresh {
        if let Some((at, ip)) = *CACHE.lock().unwrap() {
            if at.elapsed() < CACHE_FOR {
                return Ok(ip);
            }
        }
    }
    let mut errors = Vec::new();
    for url in SERVICES {
        match fetch(http, url).await {
            Ok(ip) => {
                *CACHE.lock().unwrap() = Some((Instant::now(), ip));
                return Ok(ip);
            }
            Err(e) => errors.push(format!("{url}: {e}")),
        }
    }
    Err(Error::Other(format!("Could not find your public address. Check your internet connection. ({})", errors.join("; "))))
}

async fn fetch(http: &Http, url: &str) -> Result<Ipv4Addr> {
    let text = http.client().get(url).timeout(TIMEOUT).send().await?.error_for_status()?.text().await?;
    parse(&text).ok_or_else(|| Error::other(format!("unexpected answer {:?}", text.trim().chars().take(40).collect::<String>())))
}

/// A public IPv4 address from a service's plain-text answer.
fn parse(text: &str) -> Option<Ipv4Addr> {
    let ip: Ipv4Addr = text.trim().parse().ok()?;
    (!ip.is_private() && !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local()).then_some(ip)
}

/// The result of testing a port from the internet.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortCheck {
    /// The public address that was tested.
    pub ip: String,
    pub port: u16,
    /// A TCP connection from outside reached the port.
    pub reachable: bool,
}

/// Ask ifconfig.co to open a TCP connection to `port` on this connection's public
/// IPv4 address. It only ever tests the address the request comes from. Something
/// must be listening on the port for it to count as reachable.
pub async fn check_port(port: u16) -> Result<PortCheck> {
    // Over IPv4, because that's the address a router forwards.
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
        .timeout(Duration::from_secs(20))
        .build()?;
    let resp = client.get(format!("https://ifconfig.co/port/{port}")).header("Accept", "application/json").send().await?;
    if resp.status().as_u16() == 429 {
        return Err(Error::Other("The port checker is busy. Try again in a minute.".into()));
    }
    let check: PortCheck = resp.error_for_status()?.json().await?;
    if check.port != port {
        return Err(Error::other(format!("The port checker tested port {} instead of {port}.", check.port)));
    }
    Ok(check)
}

/// Whether a server bound to `bind` (its `server-ip`, if any) accepts connections on `ip`.
pub fn reachable_on(bind: Option<&str>, ip: Ipv4Addr) -> bool {
    match bind.map(str::trim).filter(|b| !b.is_empty()) {
        None => true,
        Some(b) => b == "0.0.0.0" || b == "::" || b.parse::<Ipv4Addr>().is_ok_and(|b| b == ip),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_service_answers() {
        assert_eq!(parse("203.0.113.7\n"), Some(Ipv4Addr::new(203, 0, 113, 7)));
        assert_eq!(parse(" 198.51.100.2 "), Some(Ipv4Addr::new(198, 51, 100, 2)));
        assert_eq!(parse("192.168.1.5"), None, "private addresses aren't public");
        assert_eq!(parse("<html>blocked</html>"), None);
        assert_eq!(parse("2001:db8::1"), None);
    }

    #[test]
    fn bind_addresses() {
        let lan = Ipv4Addr::new(192, 168, 1, 20);
        assert!(reachable_on(None, lan));
        assert!(reachable_on(Some(""), lan));
        assert!(reachable_on(Some("0.0.0.0"), lan));
        assert!(reachable_on(Some("192.168.1.20"), lan));
        assert!(!reachable_on(Some("127.0.0.1"), lan));
        assert!(!reachable_on(Some("10.0.0.3"), lan));
    }

    #[test]
    fn port_check_answer() {
        let c: PortCheck = serde_json::from_str(r#"{"ip":"203.0.113.7","port":25565,"reachable":false}"#).unwrap();
        assert_eq!(c, PortCheck { ip: "203.0.113.7".into(), port: 25565, reachable: false });
    }

    /// Asks the real services: `KNIFE_E2E=1 cargo test -p knife-core netaddr`.
    #[tokio::test]
    async fn looks_up_public_address() {
        if std::env::var("KNIFE_E2E").as_deref() != Ok("1") {
            return;
        }
        let http = Http::new();
        for url in SERVICES {
            let ip = fetch(&http, url).await.unwrap_or_else(|e| panic!("{url}: {e}"));
            assert!(!ip.is_private());
        }
        let first = public_ipv4(&http, true).await.unwrap();
        assert_eq!(public_ipv4(&http, false).await.unwrap(), first, "cached");

        // Nothing listens on this port, so it can't be reachable.
        let port = {
            let l = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
            l.local_addr().unwrap().port()
        };
        let check = check_port(port).await.unwrap();
        assert!(!check.reachable);
        assert_eq!(check.ip, first.to_string(), "tests the same address ipify reports");
    }

    #[test]
    fn lan_address_is_not_loopback() {
        // Machines without a network have none; with one it's a real interface.
        if let Some(ip) = lan_ipv4() {
            assert!(!ip.is_loopback() && !ip.is_unspecified());
        }
    }
}
