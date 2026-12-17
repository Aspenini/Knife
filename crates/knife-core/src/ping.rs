//! Minecraft Server List Ping, used to read live player counts.

use serde::Serialize;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PingResult {
    pub online: u32,
    pub max: u32,
    pub sample: Vec<String>,
}

fn write_varint(buf: &mut Vec<u8>, mut v: i32) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v = ((v as u32) >> 7) as i32;
        if v != 0 {
            b |= 0x80;
        }
        buf.push(b);
        if v == 0 {
            break;
        }
    }
}

async fn read_varint(s: &mut TcpStream) -> std::io::Result<i32> {
    let mut result = 0i32;
    for i in 0..5 {
        let b = s.read_u8().await?;
        result |= ((b & 0x7f) as i32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(result);
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "varint too long"))
}

pub async fn ping(host: &str, port: u16) -> Option<PingResult> {
    tokio::time::timeout(Duration::from_secs(3), ping_inner(host, port)).await.ok().flatten()
}

async fn ping_inner(host: &str, port: u16) -> Option<PingResult> {
    let mut s = TcpStream::connect((host, port)).await.ok()?;
    let mut hs = Vec::new();
    write_varint(&mut hs, 0x00);
    write_varint(&mut hs, -1); // protocol version: any
    write_varint(&mut hs, host.len() as i32);
    hs.extend_from_slice(host.as_bytes());
    hs.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut hs, 1); // next state: status
    let mut packet = Vec::new();
    write_varint(&mut packet, hs.len() as i32);
    packet.extend(hs);
    packet.extend_from_slice(&[1, 0x00]); // status request
    s.write_all(&packet).await.ok()?;
    let _len = read_varint(&mut s).await.ok()?;
    let id = read_varint(&mut s).await.ok()?;
    if id != 0 {
        return None;
    }
    let str_len = read_varint(&mut s).await.ok()? as usize;
    if str_len > 1 << 21 {
        return None;
    }
    let mut buf = vec![0u8; str_len];
    s.read_exact(&mut buf).await.ok()?;
    let json: serde_json::Value = serde_json::from_slice(&buf).ok()?;
    let players = &json["players"];
    Some(PingResult {
        online: players["online"].as_u64().unwrap_or(0) as u32,
        max: players["max"].as_u64().unwrap_or(0) as u32,
        sample: players["sample"]
            .as_array()
            .map(|a| a.iter().filter_map(|p| p["name"].as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints() {
        let mut b = Vec::new();
        write_varint(&mut b, 300);
        assert_eq!(b, vec![0xac, 0x02]);
        let mut b = Vec::new();
        write_varint(&mut b, -1);
        assert_eq!(b, vec![0xff, 0xff, 0xff, 0xff, 0x0f]);
    }
}
