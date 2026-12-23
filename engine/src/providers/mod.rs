//! The sites where mods, plugins and modpacks come from. Each one speaks its own way; here they all
//! answer the same.

mod curseforge;
mod hangar;
mod modrinth;

use crate::http::{Download, Http};
use crate::profile::{Addons, CurseForge};
use crate::sources::Endpoints;
use crate::text::Block;
use anyhow::{Result, bail};
use chrono::{DateTime, Local, NaiveDateTime, Utc};
use i18n::{mark, t, tr};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Where the pictures of mods and modpacks come from. Their address can come in anyone's file, and
/// the window does not ask anyone else for them.
pub const PICTURES: [&str; 3] = ["cdn.modrinth.com", "hangarcdn.papermc.io", "media.forgecdn.net"];

pub fn is_picture(url: &str) -> bool {
    url.strip_prefix("https://").and_then(|rest| rest.split_once('/')).is_some_and(|(host, _)| PICTURES.contains(&host))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Modrinth,
    CurseForge,
    Hangar,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Modrinth, Provider::CurseForge, Provider::Hangar];

    pub fn name(self) -> &'static str {
        match self {
            Provider::Modrinth => "Modrinth",
            Provider::CurseForge => "CurseForge",
            Provider::Hangar => "Hangar",
        }
    }

    /// Searched and downloaded without leaving bonfire.
    pub fn inside(self) -> bool {
        self != Provider::CurseForge
    }

    pub fn pack_page(self, slug: &str) -> Option<String> {
        match self {
            Provider::Modrinth => Some(format!("https://modrinth.com/modpack/{slug}")),
            // Launchers remember the number and not the name.
            Provider::CurseForge if slug.bytes().all(|b| b.is_ascii_digit()) => Some(curseforge::page(slug)),
            Provider::CurseForge => Some(format!("https://www.curseforge.com/minecraft/modpacks/{slug}")),
            Provider::Hangar => None,
        }
    }

    /// The page of a mod of which only the identifier is known.
    pub(crate) fn mod_page(self, id: &str) -> String {
        match self {
            Provider::Modrinth => format!("https://modrinth.com/project/{id}"),
            Provider::CurseForge => curseforge::page(id),
            Provider::Hangar => String::new(),
        }
    }
}

/// The order the results come in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sort {
    /// What is closest to what was typed. With nothing typed, the most downloaded.
    #[default]
    Relevance,
    Popularity,
    Downloads,
    Updated,
    Newest,
}

/// What is searched for, in what order and which page of the results.
#[derive(Clone, Copy, Debug, Default)]
pub struct Query<'a> {
    pub text: &'a str,
    pub sort: Sort,
    pub page: usize,
}

impl Query<'_> {
    /// The first page of what matches best.
    pub fn of(text: &str) -> Query<'_> {
        Query { text, ..Query::default() }
    }
}

/// The CurseForge page to search for modpacks.
pub fn curseforge_packs(text: &str, sort: Sort) -> String {
    curseforge::search(&CurseForge { class: curseforge::PACKS.into(), loader: None }, None, text, sort)
}

/// The CurseForge page with the maps, starting with the best known.
pub fn curseforge_maps() -> String {
    curseforge::search(&CurseForge { class: curseforge::MAPS.into(), loader: None }, None, "", Sort::Popularity)
}

/// The CurseForge page with what works for a server, if they publish anything.
pub fn curseforge_addons(rules: &Addons, version: &str, text: &str, sort: Sort) -> Option<String> {
    rules.curseforge.as_ref().map(|place| curseforge::search(place, Some(version), text, sort))
}

/// A mod, a plugin or a modpack, as its page presents it.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub provider: Provider,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub author: String,
    pub downloads: u64,
    pub icon: Option<String>,
    pub updated: Option<NaiveDateTime>,
    /// Friends have to install it too.
    pub friends: bool,
    /// Not needed on a server.
    pub for_players: bool,
    pub page: String,
}

/// A published version of a project.
#[derive(Clone, Debug, PartialEq)]
pub struct Upload {
    pub id: String,
    pub project: String,
    pub name: String,
    pub date: Option<NaiveDateTime>,
    pub testing: bool,
    /// Minecraft versions and loaders it works with.
    pub games: Vec<String>,
    pub loaders: Vec<String>,
    /// `None` if its author only allows downloading it by hand from the page.
    pub file: Option<Download>,
    /// Other projects it does not work without.
    pub needs: Vec<String>,
}

/// A project's page, summarized.
#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub body: Vec<Block>,
    pub links: Vec<(&'static str, String)>,
}

/// What it takes to ask any of the sites.
#[derive(Clone, Copy)]
pub struct Shop<'a> {
    pub http: &'a Http,
    pub at: &'a Endpoints,
}

/// How many results each page of a search brings.
pub const PAGE: usize = 20;

/// CurseForge does not answer programs without a key.
const OUTSIDE: &str = mark!("What is on CurseForge is searched and downloaded from its page.");

fn local(date: DateTime<Utc>) -> NaiveDateTime {
    date.with_timezone(&Local).naive_local()
}

/// An identifier that can be put in an address without surprises.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() < 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !id.contains("..")
}

impl Shop<'_> {
    /// Where what a type of server accepts can be searched for, without leaving here.
    pub fn sites(rules: &Addons) -> Vec<Provider> {
        let has = |p: &Provider| p.inside() && (*p != Provider::Hangar || rules.hangar.is_some());
        Provider::ALL.into_iter().filter(has).collect()
    }

    /// Mods or plugins for that Minecraft.
    pub async fn search(&self, site: Provider, rules: &Addons, version: &str, query: Query<'_>) -> Result<Vec<Project>> {
        match site {
            Provider::Modrinth => self.modrinth_search(&rules.project_type, &rules.loaders, Some(version), query).await,
            Provider::CurseForge => bail!(tr(OUTSIDE)),
            Provider::Hangar => {
                let Some(platform) = &rules.hangar else { return Ok(vec![]) };
                self.hangar_search(platform, version, query).await
            }
        }
    }

    pub async fn search_packs(&self, site: Provider, loaders: &[String], query: Query<'_>) -> Result<Vec<Project>> {
        match site {
            Provider::Modrinth => self.modrinth_search("modpack", loaders, None, query).await,
            Provider::CurseForge => bail!(tr(OUTSIDE)),
            Provider::Hangar => Ok(vec![]),
        }
    }

    pub async fn project(&self, site: Provider, id: &str) -> Result<Project> {
        if !plain(id) {
            bail!(t!("That project doesn't exist."));
        }
        match site {
            Provider::Modrinth => self.modrinth_project(id).await,
            Provider::CurseForge => bail!(tr(OUTSIDE)),
            Provider::Hangar => self.hangar_project(id).await,
        }
    }

    pub async fn detail(&self, project: &Project) -> Result<Detail> {
        match project.provider {
            Provider::Modrinth => self.modrinth_detail(&project.id).await,
            Provider::CurseForge => Ok(Detail { body: vec![], links: vec![] }),
            Provider::Hangar => self.hangar_detail(&project.id).await,
        }
    }

    /// What is published for that Minecraft and that type of server, from newest to oldest.
    pub async fn uploads(&self, site: Provider, id: &str, rules: &Addons, version: &str) -> Result<Vec<Upload>> {
        if !plain(id) {
            bail!(t!("That project doesn't exist."));
        }
        let mut all = match site {
            Provider::Modrinth => self.modrinth_uploads(id, &rules.loaders, Some(version)).await?,
            Provider::CurseForge => bail!(tr(OUTSIDE)),
            Provider::Hangar => {
                let platform = rules.hangar.as_deref().unwrap_or("PAPER");
                self.hangar_uploads(id, platform, version).await?
            }
        };
        all.sort_by_key(|u| std::cmp::Reverse(u.date));
        Ok(all)
    }

    pub async fn pack_uploads(&self, site: Provider, id: &str) -> Result<Vec<Upload>> {
        if !plain(id) {
            bail!(t!("That modpack doesn't exist."));
        }
        let mut all = match site {
            Provider::Modrinth => self.modrinth_uploads(id, &[], None).await?,
            Provider::CurseForge => bail!(tr(OUTSIDE)),
            Provider::Hangar => vec![],
        };
        all.sort_by_key(|u| std::cmp::Reverse(u.date));
        Ok(all)
    }

    /// A specific version.
    pub async fn upload(&self, site: Provider, project: &str, id: &str) -> Result<Upload> {
        if !plain(id) || !plain(project) {
            bail!(t!("That version doesn't exist."));
        }
        match site {
            Provider::Modrinth => self.modrinth_upload(id).await,
            Provider::CurseForge => bail!(tr(OUTSIDE)),
            Provider::Hangar => bail!(t!("Hangar has no modpacks.")),
        }
    }

    /// Recognizes files by their content. It takes the SHA-512 hash of each and returns the ones it
    /// found, by position.
    pub async fn identify(&self, hashes: &[String]) -> Result<HashMap<usize, (Project, Upload)>> {
        self.modrinth_identify(hashes).await
    }
}

/// The one worth installing: the latest stable or, if there is none, the latest.
pub fn best(uploads: &[Upload]) -> Option<&Upload> {
    uploads.iter().find(|u| !u.testing).or(uploads.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_do_not_leave_their_place() {
        assert!(["AANobbMI", "fabric-api", "394468", "xaeros_minimap"].into_iter().all(plain));
        assert!(!["", "../x", "a/b", "a?b", "..", "a b", "a%2Fb"].into_iter().any(plain));
    }

    #[test]
    fn a_modpack_page_comes_from_the_name_or_the_number() {
        let page = |slug: &str| Provider::CurseForge.pack_page(slug).unwrap();
        assert_eq!(page("682001"), "https://www.curseforge.com/projects/682001");
        assert_eq!(page("cursed-walking"), "https://www.curseforge.com/minecraft/modpacks/cursed-walking");
    }
}
