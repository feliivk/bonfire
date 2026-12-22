//! Modrinth: mods, plugins y modpacks, sin clave.

use super::{Detail, PAGE, Project, Provider, Shop, Upload, local};
use crate::http::{Download, Hash, encode};
use crate::text;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
struct Hit {
    project_id: String,
    slug: Option<String>,
    title: String,
    description: String,
    author: String,
    downloads: u64,
    icon_url: Option<String>,
    date_modified: Option<DateTime<Utc>>,
    project_type: String,
    #[serde(default)]
    client_side: String,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    slug: Option<String>,
    title: String,
    description: String,
    downloads: u64,
    icon_url: Option<String>,
    updated: Option<DateTime<Utc>>,
    project_type: String,
    #[serde(default)]
    client_side: String,
    #[serde(default)]
    body: String,
    source_url: Option<String>,
    issues_url: Option<String>,
    wiki_url: Option<String>,
    discord_url: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    id: String,
    project_id: String,
    version_number: String,
    date_published: Option<DateTime<Utc>>,
    version_type: String,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    files: Vec<File>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct File {
    url: String,
    filename: String,
    primary: bool,
    size: Option<u64>,
    hashes: Hashes,
}

#[derive(Deserialize)]
struct Hashes {
    sha512: String,
}

#[derive(Deserialize)]
struct Dependency {
    project_id: Option<String>,
    dependency_type: String,
}

fn page(kind: &str, slug: &str) -> String {
    format!("https://modrinth.com/{kind}/{slug}")
}

impl From<Hit> for Project {
    fn from(hit: Hit) -> Project {
        let slug = hit.slug.unwrap_or_else(|| hit.project_id.clone());
        Project {
            provider: Provider::Modrinth,
            page: page(&hit.project_type, &slug),
            id: hit.project_id,
            slug,
            title: hit.title,
            summary: hit.description,
            author: hit.author,
            downloads: hit.downloads,
            icon: hit.icon_url.filter(|u| !u.is_empty()),
            updated: hit.date_modified.map(local),
            friends: hit.client_side == "required",
        }
    }
}

impl From<Entry> for Project {
    fn from(entry: Entry) -> Project {
        let slug = entry.slug.unwrap_or_else(|| entry.id.clone());
        Project {
            provider: Provider::Modrinth,
            page: page(&entry.project_type, &slug),
            id: entry.id,
            slug,
            title: entry.title,
            summary: entry.description,
            author: String::new(),
            downloads: entry.downloads,
            icon: entry.icon_url.filter(|u| !u.is_empty()),
            updated: entry.updated.map(local),
            friends: entry.client_side == "required",
        }
    }
}

impl From<Release> for Upload {
    fn from(release: Release) -> Upload {
        let index = release.files.iter().position(|f| f.primary).unwrap_or(0);
        let file = release.files.into_iter().nth(index);
        Upload {
            id: release.id,
            project: release.project_id,
            name: release.version_number,
            date: release.date_published.map(local),
            testing: release.version_type != "release",
            games: release.game_versions,
            loaders: release.loaders,
            file: file.map(|f| Download::new(f.filename, f.url, Hash::Sha512(f.hashes.sha512), f.size)),
            needs: release
                .dependencies
                .into_iter()
                .filter(|d| d.dependency_type == "required")
                .filter_map(|d| d.project_id)
                .collect(),
            server_pack: None,
            client_only: false,
        }
    }
}

fn list(values: &[String]) -> Result<String> {
    Ok(encode(&serde_json::to_string(values)?))
}

impl Shop<'_> {
    pub(super) async fn modrinth_search(
        &self,
        kind: &str,
        loaders: &[String],
        version: Option<&str>,
        text: &str,
        page: usize,
    ) -> Result<Vec<Project>> {
        #[derive(Deserialize)]
        struct Answer {
            hits: Vec<Hit>,
        }
        let any = |field: &str, values: &[String]| values.iter().map(|v| format!("{field}:{v}")).collect::<Vec<_>>();
        let mut facets = vec![vec![format!("project_type:{kind}")], any("categories", loaders)];
        facets.extend(version.map(|v| vec![format!("versions:{v}")]));
        facets.push(["required", "optional", "unknown"].map(|s| format!("server_side:{s}")).into());
        facets.retain(|f| !f.is_empty());
        let url = format!(
            "{}/v2/search?limit={PAGE}&offset={}&index={}&query={}&facets={}",
            self.at.modrinth,
            page * PAGE,
            if text.trim().is_empty() { "downloads" } else { "relevance" },
            encode(text.trim()),
            encode(&serde_json::to_string(&facets)?)
        );
        Ok(self.http.json::<Answer>(&url).await?.hits.into_iter().map(Into::into).collect())
    }

    pub(super) async fn modrinth_project(&self, id: &str) -> Result<Project> {
        Ok(self.http.json::<Entry>(&format!("{}/v2/project/{id}", self.at.modrinth)).await?.into())
    }

    pub(super) async fn modrinth_detail(&self, id: &str) -> Result<Detail> {
        let entry: Entry = self.http.json(&format!("{}/v2/project/{id}", self.at.modrinth)).await?;
        let links = [
            ("Código", entry.source_url),
            ("Ayuda", entry.wiki_url),
            ("Fallos", entry.issues_url),
            ("Discord", entry.discord_url),
        ];
        Ok(Detail { body: text::blocks(&entry.body), links: text::safe_links(links) })
    }

    pub(super) async fn modrinth_uploads(&self, id: &str, loaders: &[String], version: Option<&str>) -> Result<Vec<Upload>> {
        let mut url = format!("{}/v2/project/{id}/version?include_changelog=false", self.at.modrinth);
        if !loaders.is_empty() {
            url += &format!("&loaders={}", list(loaders)?);
        }
        if let Some(version) = version {
            url += &format!("&game_versions={}", list(&[version.into()])?);
        }
        Ok(self.http.json::<Vec<Release>>(&url).await?.into_iter().map(Into::into).collect())
    }

    pub(super) async fn modrinth_upload(&self, id: &str) -> Result<Upload> {
        Ok(self.http.json::<Release>(&format!("{}/v2/version/{id}", self.at.modrinth)).await?.into())
    }

    /// De muchas huellas a la vez, qué archivo publicado es cada una.
    pub(super) async fn modrinth_identify(&self, hashes: &[&String]) -> Result<HashMap<usize, (Project, Upload)>> {
        let mut found: HashMap<usize, Upload> = HashMap::new();
        for (block, some) in hashes.chunks(200).enumerate() {
            let body = serde_json::json!({ "hashes": some, "algorithm": "sha512" });
            let url = format!("{}/v2/version_files", self.at.modrinth);
            let answer: HashMap<String, Release> = self.http.post(&url, &body, None).await?;
            for (hash, mut release) in answer {
                let Some(at) = some.iter().position(|h| h.eq_ignore_ascii_case(&hash)) else { continue };
                // Una versión puede traer varios archivos; interesa este.
                release.files.iter_mut().for_each(|f| f.primary = f.hashes.sha512.eq_ignore_ascii_case(&hash));
                found.insert(block * 200 + at, release.into());
            }
        }
        let projects = self.modrinth_projects(found.values().map(|u| u.project.clone()).collect()).await?;
        Ok(found.into_iter().filter_map(|(i, u)| Some((i, (projects.get(&u.project)?.clone(), u)))).collect())
    }

    async fn modrinth_projects(&self, mut ids: Vec<String>) -> Result<HashMap<String, Project>> {
        ids.sort();
        ids.dedup();
        let mut found = HashMap::new();
        for some in ids.chunks(100) {
            let url = format!("{}/v2/projects?ids={}", self.at.modrinth, list(some)?);
            let entries: Vec<Entry> = self.http.json(&url).await.context("No se pudieron leer los nombres de los mods")?;
            found.extend(entries.into_iter().map(|e| (e.id.clone(), e.into())));
        }
        Ok(found)
    }
}
