//! Los sitios de donde salen mods, plugins y modpacks. Cada uno habla a su
//! manera; aquí todos contestan lo mismo.

mod curseforge;
mod hangar;
mod modrinth;

pub use curseforge::fingerprint;

use crate::http::{Download, Http};
use crate::profile::Addons;
use crate::sources::Endpoints;
use crate::text::Block;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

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

    pub fn pack_page(self, slug: &str) -> Option<String> {
        match self {
            Provider::Modrinth => Some(format!("https://modrinth.com/modpack/{slug}")),
            Provider::CurseForge => Some(format!("https://www.curseforge.com/minecraft/modpacks/{slug}")),
            Provider::Hangar => None,
        }
    }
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
    /// El identificador del paquete para servidores, si el autor hizo uno.
    pub server_pack: Option<String>,
    /// Solo sirve en el Minecraft de quien juega, no en el servidor.
    pub client_only: bool,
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
    /// La clave de CurseForge del usuario.
    pub key: Option<&'a str>,
}

/// Cuántos resultados trae cada página de una búsqueda.
pub const PAGE: usize = 20;

pub const NO_KEY: &str = "Para usar CurseForge hace falta tu clave. Se pone una sola vez, al buscar.";

fn local(date: DateTime<Utc>) -> NaiveDateTime {
    date.with_timezone(&Local).naive_local()
}

/// Un identificador que se puede poner en una dirección sin sorpresas.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() < 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !id.contains("..")
}

impl Shop<'_> {
    /// Dónde se puede buscar lo que admite un tipo de servidor.
    pub fn sites(rules: &Addons) -> Vec<Provider> {
        let has = |p: &Provider| match p {
            Provider::Modrinth => true,
            Provider::CurseForge => rules.curseforge.is_some(),
            Provider::Hangar => rules.hangar.is_some(),
        };
        Provider::ALL.into_iter().filter(has).collect()
    }

    /// Mods o plugins para ese Minecraft. Sin texto salen los más usados.
    pub async fn search(&self, site: Provider, rules: &Addons, version: &str, text: &str, page: usize) -> Result<Vec<Project>> {
        match site {
            Provider::Modrinth => self.modrinth_search(&rules.project_type, &rules.loaders, Some(version), text, page).await,
            Provider::CurseForge => {
                let Some(place) = &rules.curseforge else { return Ok(vec![]) };
                self.curseforge_search(place.class, place.loader, Some(version), text, page).await
            }
            Provider::Hangar => {
                let Some(platform) = &rules.hangar else { return Ok(vec![]) };
                self.hangar_search(platform, version, text, page).await
            }
        }
    }

    pub async fn search_packs(&self, site: Provider, loaders: &[String], text: &str, page: usize) -> Result<Vec<Project>> {
        match site {
            Provider::Modrinth => self.modrinth_search("modpack", loaders, None, text, page).await,
            Provider::CurseForge => self.curseforge_search(curseforge::PACKS, None, None, text, page).await,
            Provider::Hangar => Ok(vec![]),
        }
    }

    pub async fn project(&self, site: Provider, id: &str) -> Result<Project> {
        if !plain(id) {
            bail!("Ese proyecto no existe.");
        }
        match site {
            Provider::Modrinth => self.modrinth_project(id).await,
            Provider::CurseForge => self.curseforge_project(id).await,
            Provider::Hangar => self.hangar_project(id).await,
        }
    }

    pub async fn detail(&self, project: &Project) -> Result<Detail> {
        match project.provider {
            Provider::Modrinth => self.modrinth_detail(&project.id).await,
            Provider::CurseForge => self.curseforge_detail(&project.id).await,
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
            Provider::CurseForge => {
                let loader = rules.curseforge.as_ref().and_then(|c| c.loader);
                self.curseforge_uploads(id, loader, Some(version)).await?
            }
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
            Provider::CurseForge => self.curseforge_uploads(id, None, None).await?,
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
            Provider::CurseForge => {
                let all = self.curseforge_files(&[id.to_string()]).await?;
                all.into_iter().next().context("Esa versión ya no está en CurseForge.")
            }
            Provider::Hangar => bail!("Hangar no tiene modpacks."),
        }
    }

    /// Reconoce archivos por su contenido. Recibe la huella SHA-512 y la de
    /// CurseForge de cada uno, y devuelve los que encontró, por posición.
    pub async fn identify(&self, files: &[(String, u32)]) -> Result<HashMap<usize, (Project, Upload)>> {
        let hashes: Vec<&String> = files.iter().map(|(sha, _)| sha).collect();
        let mut found = self.modrinth_identify(&hashes).await?;
        let left: Vec<(usize, u32)> = (0..files.len()).filter(|i| !found.contains_key(i)).map(|i| (i, files[i].1)).collect();
        if self.key.is_some() && !left.is_empty() {
            found.extend(self.curseforge_identify(&left).await?);
        }
        Ok(found)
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
}
