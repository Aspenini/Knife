use super::{ContentVersion, Dependency, DependencyKind, FileRef, Provider, ProjectHit, SearchPage, SearchSort, Target};
use crate::download::{Checksum, Http};
use crate::error::{Error, Result};

const API: &str = "https://hangar.papermc.io/api/v1";

fn platform(target: &Target) -> Result<&'static str> {
    target.hangar_platform.ok_or_else(|| Error::Unsupported("Hangar does not host content for this server type".into()))
}

pub async fn search(http: &Http, target: &Target, query: &str, sort: SearchSort, offset: u32, limit: u32) -> Result<SearchPage> {
    let sort = match sort {
        SearchSort::Relevance => "",
        SearchSort::Downloads => "-downloads",
        SearchSort::Updated => "-updated",
    };
    let mut q: Vec<(&str, String)> = vec![
        ("platform", platform(target)?.to_string()),
        ("limit", limit.to_string()),
        ("offset", offset.to_string()),
    ];
    if !query.is_empty() {
        q.push(("query", query.to_string()));
    }
    if !sort.is_empty() {
        q.push(("sort", sort.to_string()));
    }
    if let (Some(gv), "PAPER") = (&target.game_version, platform(target)?) {
        q.push(("version", gv.clone()));
    }
    let v: serde_json::Value = http.client().get(format!("{API}/projects")).query(&q).send().await?.error_for_status()?.json().await?;
    let hits = v["result"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let owner = p["namespace"]["owner"].as_str()?;
                    let slug = p["namespace"]["slug"].as_str()?;
                    Some(ProjectHit {
                        provider: Provider::Hangar,
                        id: slug.to_string(),
                        slug: slug.to_string(),
                        title: p["name"].as_str().unwrap_or(slug).to_string(),
                        description: p["description"].as_str().unwrap_or_default().to_string(),
                        author: owner.to_string(),
                        icon_url: p["avatarUrl"].as_str().map(str::to_string),
                        downloads: p["stats"]["downloads"].as_u64().unwrap_or(0),
                        updated: p["lastUpdated"].as_str().map(str::to_string),
                        url: format!("https://hangar.papermc.io/{owner}/{slug}"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(SearchPage { hits, total: v["pagination"]["count"].as_u64().unwrap_or(0) })
}

fn convert(project: &str, plat: &str, v: &serde_json::Value) -> Option<ContentVersion> {
    let dl = &v["downloads"][plat];
    if dl.is_null() {
        return None;
    }
    let name = v["name"].as_str()?.to_string();
    let file_name = dl["fileInfo"]["name"].as_str().map(str::to_string);
    let url = dl["downloadUrl"].as_str().map(str::to_string);
    let external = dl["externalUrl"].as_str().map(str::to_string);
    let file = match (url, file_name) {
        (Some(url), Some(filename)) => FileRef {
            url,
            filename,
            size: dl["fileInfo"]["sizeBytes"].as_u64().unwrap_or(0),
            checksum: dl["fileInfo"]["sha256Hash"].as_str().map(|h| Checksum::Sha256(h.into()).into()),
        },
        _ => FileRef { url: external.unwrap_or_default(), filename: String::new(), size: 0, checksum: None },
    };
    let deps = v["pluginDependencies"][plat]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|d| Dependency {
                    project_id: d["projectId"].as_u64().map(|i| i.to_string()),
                    version_id: None,
                    name: d["name"].as_str().map(str::to_string),
                    kind: if d["required"].as_bool().unwrap_or(false) { DependencyKind::Required } else { DependencyKind::Optional },
                    external_url: d["externalUrl"].as_str().map(str::to_string),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(ContentVersion {
        provider: Provider::Hangar,
        project_id: project.to_string(),
        id: format!("{project}@{name}"),
        version_number: name.clone(),
        name,
        game_versions: v["platformDependencies"][plat]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        loaders: vec![plat.to_ascii_lowercase()],
        channel: v["channel"]["name"].as_str().unwrap_or("Release").to_ascii_lowercase(),
        published: v["createdAt"].as_str().unwrap_or_default().to_string(),
        file,
        sha1: None,
        dependencies: deps,
    })
}

pub async fn versions(http: &Http, target: &Target, project: &str) -> Result<Vec<ContentVersion>> {
    let plat = platform(target)?;
    let resp = http
        .client()
        .get(format!("{API}/projects/{project}/versions"))
        .query(&[("platform", plat), ("limit", "50")])
        .send()
        .await?;
    if resp.status().as_u16() == 404 {
        return Ok(Vec::new());
    }
    let v: serde_json::Value = resp.error_for_status()?.json().await?;
    let gv = target.game_version.clone();
    Ok(v["result"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| convert(project, plat, x)).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        // Proxies do not declare game versions meaningfully; servers must match exactly.
        .filter(|c| plat != "PAPER" || gv.as_ref().map(|g| c.game_versions.iter().any(|x| x == g)).unwrap_or(true))
        .collect())
}

/// Resolve a numeric Hangar project id to its slug.
pub async fn slug_for(http: &Http, id: &str) -> Result<Option<(String, String)>> {
    let resp = http.client().get(format!("{API}/projects/{id}")).send().await?;
    if resp.status().as_u16() == 404 {
        return Ok(None);
    }
    let v: serde_json::Value = resp.error_for_status()?.json().await?;
    Ok(v["namespace"]["slug"].as_str().map(|s| (s.to_string(), v["name"].as_str().unwrap_or(s).to_string())))
}
