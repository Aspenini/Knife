//! HTTP client, verified downloads and archive extraction.

use crate::error::{Error, Result};
use crate::tasks::TaskHandle;
use futures_util::StreamExt;
use md5::Md5;
use serde::de::DeserializeOwned;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub const USER_AGENT: &str = concat!("Knife/", env!("CARGO_PKG_VERSION"), " (Minecraft server manager)");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checksum {
    Sha1(String),
    Sha256(String),
    Sha512(String),
    Md5(String),
}

impl Checksum {
    fn expected(&self) -> &str {
        match self {
            Checksum::Sha1(s) | Checksum::Sha256(s) | Checksum::Sha512(s) | Checksum::Md5(s) => s,
        }
    }
}

enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
    Sha512(Sha512),
    Md5(Md5),
}

impl Hasher {
    fn for_checksum(c: &Checksum) -> Self {
        match c {
            Checksum::Sha1(_) => Hasher::Sha1(Sha1::new()),
            Checksum::Sha256(_) => Hasher::Sha256(Sha256::new()),
            Checksum::Sha512(_) => Hasher::Sha512(Sha512::new()),
            Checksum::Md5(_) => Hasher::Md5(Md5::new()),
        }
    }
    fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Sha1(h) => h.update(data),
            Hasher::Sha256(h) => h.update(data),
            Hasher::Sha512(h) => h.update(data),
            Hasher::Md5(h) => h.update(data),
        }
    }
    fn finish(self) -> String {
        match self {
            Hasher::Sha1(h) => hex::encode(h.finalize()),
            Hasher::Sha256(h) => hex::encode(h.finalize()),
            Hasher::Sha512(h) => hex::encode(h.finalize()),
            Hasher::Md5(h) => hex::encode(h.finalize()),
        }
    }
}

pub fn sha1_file(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

impl Http {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()
            .expect("HTTP client");
        Http { client }
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub async fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        let resp = self.client.get(url).send().await?.error_for_status()?;
        let bytes = resp.bytes().await?;
        serde_json::from_slice(&bytes).map_err(|e| {
            Error::other(format!("Unexpected response from {}: {e}", host_of(url)))
        })
    }

    pub async fn get_text(&self, url: &str) -> Result<String> {
        Ok(self.client.get(url).send().await?.error_for_status()?.text().await?)
    }

    /// Download `url` to `dest`. The file is written to a temporary path and only
    /// moved into place after it has been fully received and its checksum verified.
    pub async fn download(
        &self,
        url: &str,
        dest: &Path,
        checksum: Option<&Checksum>,
        task: &TaskHandle,
    ) -> Result<()> {
        task.check()?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let part = part_path(dest);
        let result = self.download_inner(url, &part, checksum, task).await;
        match result {
            Ok(()) => {
                if tokio::fs::metadata(dest).await.is_ok() {
                    tokio::fs::remove_file(dest).await?;
                }
                tokio::fs::rename(&part, dest).await?;
                Ok(())
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                Err(e)
            }
        }
    }

    async fn download_inner(
        &self,
        url: &str,
        part: &Path,
        checksum: Option<&Checksum>,
        task: &TaskHandle,
    ) -> Result<()> {
        let resp = tokio::select! {
            r = self.client.get(url).send() => r?,
            _ = task.token().cancelled() => return Err(Error::Cancelled),
        };
        let resp = resp.error_for_status()?;
        let total = resp.content_length();
        let mut file = tokio::fs::File::create(part).await?;
        let mut hasher = checksum.map(Hasher::for_checksum);
        let mut stream = resp.bytes_stream();
        let mut done: u64 = 0;
        task.bytes(0, total);
        loop {
            let chunk = tokio::select! {
                c = stream.next() => c,
                _ = task.token().cancelled() => return Err(Error::Cancelled),
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk?;
            if let Some(h) = hasher.as_mut() {
                h.update(&chunk);
            }
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            task.bytes(done, total);
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        if let (Some(h), Some(expected)) = (hasher, checksum) {
            let actual = h.finish();
            if !actual.eq_ignore_ascii_case(expected.expected().trim()) {
                return Err(Error::ChecksumMismatch {
                    file: url.rsplit('/').next().unwrap_or(url).to_string(),
                    expected: expected.expected().to_string(),
                    actual,
                });
            }
        }
        Ok(())
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".part");
    dest.with_file_name(name)
}

pub fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| url.into())
}

/// Extract a `.zip` or `.tar.gz` archive into `dest`, rejecting entries that escape it.
pub fn extract_archive(archive: &Path, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    let name = archive.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_ascii_lowercase();
    if name.ends_with(".zip") {
        let file = std::fs::File::open(archive)?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| Error::other(format!("Invalid archive: {e}")))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| Error::other(format!("Invalid archive: {e}")))?;
            let Some(rel) = entry.enclosed_name() else { return Err(Error::PathOutsideRoot) };
            let out = dest.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)?;
            } else {
                if let Some(p) = out.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let mut f = std::fs::File::create(&out)?;
                std::io::copy(&mut entry, &mut f)?;
                #[cfg(unix)]
                if let Some(mode) = entry.unix_mode() {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode))?;
                }
            }
        }
        Ok(())
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let file = std::fs::File::open(archive)?;
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        tar.set_preserve_permissions(true);
        for entry in tar.entries()? {
            let mut entry = entry?;
            // `unpack_in` refuses paths that escape `dest`.
            if !entry.unpack_in(dest)? {
                return Err(Error::PathOutsideRoot);
            }
        }
        Ok(())
    } else {
        Err(Error::Unsupported(format!("Unsupported archive format: {name}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashers_match_known_vectors() {
        let mut h = Hasher::for_checksum(&Checksum::Sha1(String::new()));
        h.update(b"abc");
        assert_eq!(h.finish(), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let mut h = Hasher::for_checksum(&Checksum::Sha256(String::new()));
        h.update(b"abc");
        assert_eq!(h.finish(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let mut h = Hasher::for_checksum(&Checksum::Md5(String::new()));
        h.update(b"abc");
        assert_eq!(h.finish(), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn zip_slip_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("evil.zip");
        {
            let f = std::fs::File::create(&archive).unwrap();
            let mut w = zip::ZipWriter::new(f);
            w.start_file::<_, ()>("../escape.txt", Default::default()).unwrap();
            std::io::Write::write_all(&mut w, b"x").unwrap();
            w.finish().unwrap();
        }
        let out = dir.path().join("out");
        assert!(extract_archive(&archive, &out).is_err());
        assert!(!dir.path().join("escape.txt").exists());
    }
}
