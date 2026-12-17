//! Telling the user about new Knife versions. Knife does not update itself: it
//! looks up the latest published release on GitHub and links to its page.

use crate::download::Http;
use crate::error::{Error, Result};
use crate::version;
use serde::{Deserialize, Serialize};

/// Latest published (non-draft, non-prerelease) release of Knife.
pub const LATEST_RELEASE_API: &str = "https://api.github.com/repos/Aspenini/Knife/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnifeRelease {
    pub version: String,
    /// The release page, where the downloads are.
    pub url: String,
    pub notes: Option<String>,
    pub published_at: Option<String>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// The release described by a GitHub "latest release" response, if it is
/// newer than `current`.
fn newer_from(json: &str, current: &str) -> Result<Option<KnifeRelease>> {
    let r: GhRelease = serde_json::from_str(json).map_err(|e| Error::other(format!("Unexpected answer from GitHub: {e}")))?;
    if r.draft || r.prerelease {
        return Ok(None);
    }
    let v = r.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    if version::release_parts(&v).is_none() || version::compare(&v, current) != std::cmp::Ordering::Greater {
        return Ok(None);
    }
    Ok(Some(KnifeRelease {
        version: v,
        url: r.html_url,
        notes: r.body.filter(|b| !b.trim().is_empty()),
        published_at: r.published_at,
    }))
}

/// Ask GitHub whether a newer Knife than `current` has been released.
pub async fn check(http: &Http, current: &str) -> Result<Option<KnifeRelease>> {
    let resp = http.client().get(LATEST_RELEASE_API).header("Accept", "application/vnd.github+json").send().await?;
    // No published release yet.
    if resp.status().as_u16() == 404 {
        return Ok(None);
    }
    let text = resp.error_for_status()?.text().await?;
    newer_from(&text, current)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, extra: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","html_url":"https://github.com/Aspenini/Knife/releases/tag/{tag}","body":"Fixes","published_at":"2026-12-20T00:00:00Z"{extra}}}"#)
    }

    #[test]
    fn only_newer_published_releases_count() {
        let r = newer_from(&release("v0.2.0", ""), "0.1.0").unwrap().unwrap();
        assert_eq!(r.version, "0.2.0");
        assert!(r.url.ends_with("/v0.2.0"));
        assert_eq!(r.notes.as_deref(), Some("Fixes"));
        assert_eq!(newer_from(&release("v0.1.0", ""), "0.1.0").unwrap(), None);
        assert_eq!(newer_from(&release("0.0.9", ""), "0.1.0").unwrap(), None);
        assert_eq!(newer_from(&release("v0.1.10", ""), "0.1.9").unwrap().map(|r| r.version), Some("0.1.10".into()));
        assert_eq!(newer_from(&release("v0.3.0", r#","prerelease":true"#), "0.1.0").unwrap(), None);
        assert_eq!(newer_from(&release("nightly", ""), "0.1.0").unwrap(), None);
    }
}
