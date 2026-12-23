//! Hangar: los plugins de PaperMC, sin clave.

use super::{Detail, PAGE, Project, Provider, Query, Shop, Sort, Upload, local};
use crate::http::{Download, Hash, encode};
use crate::text;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Page<T> {
    result: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: u64,
    name: String,
    namespace: Namespace,
    #[serde(default)]
    description: String,
    stats: Stats,
    last_updated: Option<DateTime<Utc>>,
    avatar_url: Option<String>,
}

#[derive(Deserialize)]
struct Namespace {
    owner: String,
    slug: String,
}

#[derive(Deserialize)]
struct Stats {
    downloads: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    id: u64,
    project_id: Option<u64>,
    name: String,
    created_at: Option<DateTime<Utc>>,
    channel: Channel,
    downloads: BTreeMap<String, Offer>,
    #[serde(default)]
    plugin_dependencies: BTreeMap<String, Vec<Dependency>>,
    #[serde(default)]
    platform_dependencies: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct Channel {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Offer {
    file_info: Option<FileInfo>,
    download_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileInfo {
    name: String,
    size_bytes: u64,
    sha256_hash: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dependency {
    project_id: Option<u64>,
    required: bool,
}

impl From<Entry> for Project {
    fn from(entry: Entry) -> Project {
        let Namespace { owner, slug } = entry.namespace;
        Project {
            provider: Provider::Hangar,
            id: entry.id.to_string(),
            page: format!("https://hangar.papermc.io/{}/{}", encode(&owner), encode(&slug)),
            slug,
            title: entry.name,
            summary: entry.description,
            author: owner,
            downloads: entry.stats.downloads,
            icon: entry.avatar_url.filter(|u| !u.is_empty()),
            updated: entry.last_updated.map(local),
            friends: false,
            for_players: false,
        }
    }
}

impl Shop<'_> {
    pub(super) async fn hangar_search(&self, platform: &str, version: &str, query: Query<'_>) -> Result<Vec<Project>> {
        let Query { text, sort, page } = query;
        let sort = match sort {
            // No sabe ordenar por parecido.
            Sort::Relevance | Sort::Downloads => "downloads",
            Sort::Popularity => "stars",
            Sort::Updated => "updated",
            Sort::Newest => "newest",
        };
        let url = format!(
            "{}/api/v1/projects?platform={}&version={}&limit={PAGE}&offset={}&sort=-{sort}&query={}",
            self.at.hangar,
            encode(platform),
            encode(version),
            page * PAGE,
            encode(text.trim())
        );
        Ok(self.http.json::<Page<Entry>>(&url).await?.result.into_iter().map(Into::into).collect())
    }

    pub(super) async fn hangar_project(&self, id: &str) -> Result<Project> {
        Ok(self.http.json::<Entry>(&format!("{}/api/v1/projects/{id}", self.at.hangar)).await?.into())
    }

    pub(super) async fn hangar_detail(&self, id: &str) -> Result<Detail> {
        let page = self.http.text(&format!("{}/api/v1/pages/main/{id}", self.at.hangar)).await?;
        Ok(Detail { body: text::blocks(&page), links: vec![] })
    }

    pub(super) async fn hangar_uploads(&self, id: &str, platform: &str, version: &str) -> Result<Vec<Upload>> {
        let url = format!(
            "{}/api/v1/projects/{id}/versions?platform={}&platformVersion={}&limit=25",
            self.at.hangar,
            encode(platform),
            encode(version)
        );
        let found: Page<Release> = self.http.json(&url).await?;
        let upload = |mut release: Release| {
            let file = release.downloads.remove(platform).and_then(|offer| {
                let info = offer.file_info?;
                Some(Download::new(info.name, offer.download_url?, Hash::Sha256(info.sha256_hash), Some(info.size_bytes)))
            });
            let needs = release.plugin_dependencies.remove(platform).unwrap_or_default();
            Upload {
                id: release.id.to_string(),
                project: release.project_id.map_or_else(|| id.to_string(), |p| p.to_string()),
                name: release.name,
                date: release.created_at.map(local),
                testing: release.channel.name != "Release",
                games: release.platform_dependencies.remove(platform).unwrap_or_default(),
                loaders: vec![],
                file,
                needs: needs.into_iter().filter(|d| d.required).filter_map(|d| Some(d.project_id?.to_string())).collect(),
            }
        };
        Ok(found.result.into_iter().map(upload).collect())
    }
}
