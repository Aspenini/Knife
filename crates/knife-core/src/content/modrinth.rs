use super::{ContentVersion, Dependency, FileRef, Provider, ProjectHit, SearchPage, SearchSort, Target};
use crate::download::{Checksum, Http};
use crate::error::{Error, Result};
use crate::kind::ContentKind;
use serde::Deserialize;
use std::collections::HashMap;

const API: &str = "https://api.modrinth.com/v2";

#[derive(Deserialize)]
struct SearchResp {
    hits: Vec<Hit>,
    total_hits: u64,
}

#[derive(Deserialize)]
struct Hit {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    author: String,
    icon_url: Option<String>,
    downloads: u64,
    date_modified: Option<String>,
}

#[derive(Deserialize, Clone)]
pub(super) struct MrVersion {
    id: String,
    project_id: String,
    name: String,
    version_number: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    version_type: String,
    date_published: String,
    files: Vec<MrFile>,
    dependencies: Vec<MrDep>,
}

#[derive(Deserialize, Clone)]
struct MrFile {
    url: String,
    filename: String,
    primary: bool,
    size: u64,
    hashes: HashMap<String, String>,
}

#[derive(Deserialize, Clone)]
struct MrDep {
    version_id: Option<String>,
    project_id: Option<String>,
    dependency_type: String,
}

fn facets(target: &Target) -> String {
    let mut groups: Vec<Vec<String>> = Vec::new();
    groups.push(target.loaders.iter().map(|l| format!("categories:{l}")).collect());
    if let Some(gv) = &target.game_version {
        groups.push(vec![format!("versions:{gv}")]);
    }
    if target.content == ContentKind::Mods {
        groups.push(vec!["project_type:mod".into()]);
        groups.push(vec!["server_side:required".into(), "server_side:optional".into()]);
    }
    serde_json::to_string(&groups).unwrap()
}

pub async fn search(http: &Http, target: &Target, query: &str, sort: SearchSort, offset: u32, limit: u32) -> Result<SearchPage> {
    let index = match sort {
        SearchSort::Relevance => "relevance",
        SearchSort::Downloads => "downloads",
        SearchSort::Updated => "updated",
    };
    let resp = http
        .client()
        .get(format!("{API}/search"))
        .query(&[
            ("query", query.to_string()),
            ("facets", facets(target)),
            ("index", index.to_string()),
            ("offset", offset.to_string()),
            ("limit", limit.to_string()),
        ])
        .send()
        .await?
        .error_for_status()?;
    let r: SearchResp = resp.json().await?;
    let kind = if target.content == ContentKind::Mods { "mod" } else { "plugin" };
    Ok(SearchPage {
        total: r.total_hits,
        hits: r
            .hits
            .into_iter()
            .map(|h| ProjectHit {
                provider: Provider::Modrinth,
                url: format!("https://modrinth.com/{kind}/{}", h.slug),
                id: h.project_id,
                slug: h.slug,
                title: h.title,
                description: h.description,
                author: h.author,
                icon_url: h.icon_url.filter(|u| !u.is_empty()),
                downloads: h.downloads,
                updated: h.date_modified,
            })
            .collect(),
    })
}

pub(super) fn convert(v: MrVersion) -> Option<ContentVersion> {
    let file = v.files.iter().find(|f| f.primary).or_else(|| v.files.first())?.clone();
    let checksum = file
        .hashes
        .get("sha512")
        .map(|h| Checksum::Sha512(h.clone()))
        .or_else(|| file.hashes.get("sha1").map(|h| Checksum::Sha1(h.clone())));
    Some(ContentVersion {
        provider: Provider::Modrinth,
        project_id: v.project_id,
        id: v.id,
        name: v.name,
        version_number: v.version_number,
        game_versions: v.game_versions,
        loaders: v.loaders,
        channel: v.version_type,
        published: v.date_published,
        file: FileRef { url: file.url, filename: file.filename, size: file.size, checksum: checksum.map(Into::into) },
        sha1: file.hashes.get("sha1").cloned(),
        dependencies: v
            .dependencies
            .into_iter()
            .filter_map(|d| {
                let kind = match d.dependency_type.as_str() {
                    "required" => super::DependencyKind::Required,
                    "optional" => super::DependencyKind::Optional,
                    "incompatible" => super::DependencyKind::Incompatible,
                    _ => return None, // embedded
                };
                if d.project_id.is_none() && d.version_id.is_none() {
                    return None;
                }
                Some(Dependency { project_id: d.project_id, version_id: d.version_id, name: None, kind, external_url: None })
            })
            .collect(),
    })
}

pub async fn versions(http: &Http, target: &Target, project: &str) -> Result<Vec<ContentVersion>> {
    let mut q: Vec<(&str, String)> = vec![("loaders", serde_json::to_string(&target.loaders).unwrap())];
    if let Some(gv) = &target.game_version {
        q.push(("game_versions", serde_json::to_string(&[gv]).unwrap()));
    }
    let resp = http.client().get(format!("{API}/project/{project}/version")).query(&q).send().await?;
    if resp.status().as_u16() == 404 {
        return Ok(Vec::new());
    }
    let list: Vec<MrVersion> = resp.error_for_status()?.json().await?;
    Ok(list.into_iter().filter_map(convert).collect())
}

pub async fn version(http: &Http, id: &str) -> Result<Option<ContentVersion>> {
    let resp = http.client().get(format!("{API}/version/{id}")).send().await?;
    if resp.status().as_u16() == 404 {
        return Ok(None);
    }
    let v: MrVersion = resp.error_for_status()?.json().await?;
    Ok(convert(v))
}

#[derive(Deserialize)]
pub struct MrProject {
    pub id: String,
    pub title: String,
    pub icon_url: Option<String>,
    /// "required", "optional", "unsupported" or "unknown".
    #[serde(default)]
    pub server_side: Option<String>,
    #[serde(default)]
    pub client_side: Option<String>,
}

pub async fn projects(http: &Http, ids: &[String]) -> Result<Vec<MrProject>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let resp = http
        .client()
        .get(format!("{API}/projects"))
        .query(&[("ids", serde_json::to_string(ids).unwrap())])
        .send()
        .await?
        .error_for_status()?;
    Ok(resp.json().await?)
}

pub async fn project(http: &Http, id: &str) -> Result<MrProject> {
    let resp = http.client().get(format!("{API}/project/{id}")).send().await?;
    if resp.status().as_u16() == 404 {
        return Err(Error::other("This project no longer exists on Modrinth"));
    }
    Ok(resp.error_for_status()?.json().await?)
}

/// Identify files by SHA-1: returns hash -> version they belong to.
pub async fn identify(http: &Http, hashes: &[String]) -> Result<HashMap<String, ContentVersion>> {
    if hashes.is_empty() {
        return Ok(HashMap::new());
    }
    let resp = http
        .client()
        .post(format!("{API}/version_files"))
        .json(&serde_json::json!({ "hashes": hashes, "algorithm": "sha1" }))
        .send()
        .await?
        .error_for_status()?;
    let map: HashMap<String, MrVersion> = resp.json().await?;
    Ok(map.into_iter().filter_map(|(h, v)| convert(v).map(|c| (h, c))).collect())
}

/// Latest compatible version for each file hash.
pub async fn latest_for(http: &Http, target: &Target, hashes: &[String]) -> Result<HashMap<String, ContentVersion>> {
    if hashes.is_empty() {
        return Ok(HashMap::new());
    }
    let mut body = serde_json::json!({ "hashes": hashes, "algorithm": "sha1", "loaders": target.loaders });
    if let Some(gv) = &target.game_version {
        body["game_versions"] = serde_json::json!([gv]);
    }
    let resp = http.client().post(format!("{API}/version_files/update")).json(&body).send().await?.error_for_status()?;
    let map: HashMap<String, MrVersion> = resp.json().await?;
    Ok(map.into_iter().filter_map(|(h, v)| convert(v).map(|c| (h, c))).collect())
}
