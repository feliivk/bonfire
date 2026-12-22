//! Los sitios de donde salen mods, plugins y modpacks. Cada uno habla a su
//! manera; aquí todos contestan lo mismo.

mod curseforge;
mod hangar;
mod modrinth;

use crate::http::{Download, Http};
use crate::profile::{Addons, CurseForge};
use crate::sources::Endpoints;
use crate::text::Block;
use anyhow::{Result, bail};
use chrono::{DateTime, Local, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// De dónde salen los dibujos de mods y modpacks. Su dirección puede venir en un
/// archivo de cualquiera, y la ventana no se la pide a nadie más.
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

    /// Se busca y se descarga sin salir de bonfire.
    pub fn inside(self) -> bool {
        self != Provider::CurseForge
    }

    pub fn pack_page(self, slug: &str) -> Option<String> {
        match self {
            Provider::Modrinth => Some(format!("https://modrinth.com/modpack/{slug}")),
            // Los launchers recuerdan el número y no el nombre.
            Provider::CurseForge if slug.bytes().all(|b| b.is_ascii_digit()) => Some(curseforge::page(slug)),
            Provider::CurseForge => Some(format!("https://www.curseforge.com/minecraft/modpacks/{slug}")),
            Provider::Hangar => None,
        }
    }

    /// La página de un mod del que solo se sabe el identificador.
    pub(crate) fn mod_page(self, id: &str) -> String {
        match self {
            Provider::Modrinth => format!("https://modrinth.com/project/{id}"),
            Provider::CurseForge => curseforge::page(id),
            Provider::Hangar => String::new(),
        }
    }
}

/// En qué orden salen los resultados.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sort {
    /// Lo que más se parece a lo escrito. Sin nada escrito, lo más descargado.
    #[default]
    Relevance,
    Popularity,
    Downloads,
    Updated,
    Newest,
}

/// Lo que se busca, en qué orden y qué página de los resultados.
#[derive(Clone, Copy, Debug, Default)]
pub struct Query<'a> {
    pub text: &'a str,
    pub sort: Sort,
    pub page: usize,
}

impl Query<'_> {
    /// La primera página de lo que más se parece.
    pub fn of(text: &str) -> Query<'_> {
        Query { text, ..Query::default() }
    }
}

/// La página de CurseForge donde buscar modpacks.
pub fn curseforge_packs(text: &str, sort: Sort) -> String {
    curseforge::search(&CurseForge { class: curseforge::PACKS.into(), loader: None }, None, text, sort)
}

/// La página de CurseForge con los mapas, empezando por los más conocidos.
pub fn curseforge_maps() -> String {
    curseforge::search(&CurseForge { class: curseforge::MAPS.into(), loader: None }, None, "", Sort::Popularity)
}

/// La página de CurseForge con lo que sirve para un servidor, si publican algo.
pub fn curseforge_addons(rules: &Addons, version: &str, text: &str, sort: Sort) -> Option<String> {
    rules.curseforge.as_ref().map(|place| curseforge::search(place, Some(version), text, sort))
}

/// Un mod, un plugin o un modpack, tal como lo presenta su página.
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
    /// Los amigos también lo tienen que instalar.
    pub friends: bool,
    /// En un servidor sobra.
    pub for_players: bool,
    pub page: String,
}

/// Una versión publicada de un proyecto.
#[derive(Clone, Debug, PartialEq)]
pub struct Upload {
    pub id: String,
    pub project: String,
    pub name: String,
    pub date: Option<NaiveDateTime>,
    pub testing: bool,
    /// Versiones de Minecraft y cargadores para los que sirve.
    pub games: Vec<String>,
    pub loaders: Vec<String>,
    /// `None` si su autor solo deja bajarla a mano desde la página.
    pub file: Option<Download>,
    /// Otros proyectos sin los que no funciona.
    pub needs: Vec<String>,
}

/// La página de un proyecto, resumida.
#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub body: Vec<Block>,
    pub links: Vec<(&'static str, String)>,
}

/// Lo que hace falta para preguntar en cualquiera de los sitios.
#[derive(Clone, Copy)]
pub struct Shop<'a> {
    pub http: &'a Http,
    pub at: &'a Endpoints,
}

/// Cuántos resultados trae cada página de una búsqueda.
pub const PAGE: usize = 20;

/// CurseForge no contesta a los programas sin clave.
const OUTSIDE: &str = "Lo de CurseForge se busca y se descarga desde su página.";

fn local(date: DateTime<Utc>) -> NaiveDateTime {
    date.with_timezone(&Local).naive_local()
}

/// Un identificador que se puede poner en una dirección sin sorpresas.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() < 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !id.contains("..")
}

impl Shop<'_> {
    /// Dónde se puede buscar, sin salir de aquí, lo que admite un tipo de
    /// servidor.
    pub fn sites(rules: &Addons) -> Vec<Provider> {
        let has = |p: &Provider| p.inside() && (*p != Provider::Hangar || rules.hangar.is_some());
        Provider::ALL.into_iter().filter(has).collect()
    }

    /// Mods o plugins para ese Minecraft.
    pub async fn search(&self, site: Provider, rules: &Addons, version: &str, query: Query<'_>) -> Result<Vec<Project>> {
        match site {
            Provider::Modrinth => self.modrinth_search(&rules.project_type, &rules.loaders, Some(version), query).await,
            Provider::CurseForge => bail!(OUTSIDE),
            Provider::Hangar => {
                let Some(platform) = &rules.hangar else { return Ok(vec![]) };
                self.hangar_search(platform, version, query).await
            }
        }
    }

    pub async fn search_packs(&self, site: Provider, loaders: &[String], query: Query<'_>) -> Result<Vec<Project>> {
        match site {
            Provider::Modrinth => self.modrinth_search("modpack", loaders, None, query).await,
            Provider::CurseForge => bail!(OUTSIDE),
            Provider::Hangar => Ok(vec![]),
        }
    }

    pub async fn project(&self, site: Provider, id: &str) -> Result<Project> {
        if !plain(id) {
            bail!("Ese proyecto no existe.");
        }
        match site {
            Provider::Modrinth => self.modrinth_project(id).await,
            Provider::CurseForge => bail!(OUTSIDE),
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

    /// Lo publicado para ese Minecraft y ese tipo de servidor, de lo más nuevo
    /// a lo más viejo.
    pub async fn uploads(&self, site: Provider, id: &str, rules: &Addons, version: &str) -> Result<Vec<Upload>> {
        if !plain(id) {
            bail!("Ese proyecto no existe.");
        }
        let mut all = match site {
            Provider::Modrinth => self.modrinth_uploads(id, &rules.loaders, Some(version)).await?,
            Provider::CurseForge => bail!(OUTSIDE),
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
            bail!("Ese modpack no existe.");
        }
        let mut all = match site {
            Provider::Modrinth => self.modrinth_uploads(id, &[], None).await?,
            Provider::CurseForge => bail!(OUTSIDE),
            Provider::Hangar => vec![],
        };
        all.sort_by_key(|u| std::cmp::Reverse(u.date));
        Ok(all)
    }

    /// Una versión concreta.
    pub async fn upload(&self, site: Provider, project: &str, id: &str) -> Result<Upload> {
        if !plain(id) || !plain(project) {
            bail!("Esa versión no existe.");
        }
        match site {
            Provider::Modrinth => self.modrinth_upload(id).await,
            Provider::CurseForge => bail!(OUTSIDE),
            Provider::Hangar => bail!("Hangar no tiene modpacks."),
        }
    }

    /// Reconoce archivos por su contenido. Recibe la huella SHA-512 de cada uno
    /// y devuelve los que encontró, por posición.
    pub async fn identify(&self, hashes: &[String]) -> Result<HashMap<usize, (Project, Upload)>> {
        self.modrinth_identify(hashes).await
    }
}

/// La que conviene instalar: la última estable o, si no hay, la última.
pub fn best(uploads: &[Upload]) -> Option<&Upload> {
    uploads.iter().find(|u| !u.testing).or(uploads.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_identificadores_no_se_salen_de_su_sitio() {
        assert!(["AANobbMI", "fabric-api", "394468", "xaeros_minimap"].into_iter().all(plain));
        assert!(!["", "../x", "a/b", "a?b", "..", "a b", "a%2Fb"].into_iter().any(plain));
    }

    #[test]
    fn la_pagina_de_un_modpack_sale_del_nombre_o_del_numero() {
        let page = |slug: &str| Provider::CurseForge.pack_page(slug).unwrap();
        assert_eq!(page("682001"), "https://www.curseforge.com/projects/682001");
        assert_eq!(page("cursed-walking"), "https://www.curseforge.com/minecraft/modpacks/cursed-walking");
    }
}
