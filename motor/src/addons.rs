//! Plugins y mods: se buscan en Modrinth y se guardan en su carpeta.

use crate::http::{Hash, Http};
use crate::profile::Addons;
use crate::sources::Endpoints;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Un resultado de la búsqueda.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Hit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    #[serde(default)]
    client_side: String,
}

impl Hit {
    /// Los amigos también lo tienen que instalar.
    pub fn needed_by_friends(&self) -> bool {
        self.client_side == "required"
    }
}

/// Lo que Fogata recuerda de algo que instaló.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub project: String,
    pub title: String,
    pub version: String,
    pub file: String,
    /// Lo instaló otro que lo necesita.
    #[serde(default)]
    pub dependency: bool,
    #[serde(default)]
    pub friends: bool,
    /// Lo apagó Fogata porque no lo encontró para este Minecraft.
    #[serde(default)]
    pub waiting: bool,
}

#[derive(Deserialize)]
struct Release {
    id: String,
    project_id: String,
    version_number: String,
    version_type: String,
    files: Vec<ReleaseFile>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct ReleaseFile {
    url: String,
    filename: String,
    primary: bool,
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

/// Lo que hace falta descargar para añadir algo.
#[derive(Debug, Clone)]
pub struct Pick {
    pub record: Installed,
    url: String,
    hash: Hash,
    release: String,
}

pub struct Store<'a> {
    pub http: &'a Http,
    pub at: &'a Endpoints,
    pub rules: &'a Addons,
    pub version: &'a str,
}

/// Solo lo que puede ir en una dirección sin cambiarla.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

impl Store<'_> {
    /// Sin texto devuelve lo más descargado.
    pub async fn search(&self, text: &str) -> Result<Vec<Hit>> {
        #[derive(Deserialize)]
        struct Answer {
            hits: Vec<Hit>,
        }
        let any = |field: &str, values: &[String]| values.iter().map(|v| format!("{field}:{v}")).collect::<Vec<_>>();
        let facets = serde_json::to_string(&[
            vec![format!("project_type:{}", self.rules.project_type)],
            any("categories", &self.rules.loaders),
            vec![format!("versions:{}", self.version)],
            vec!["server_side:required".into(), "server_side:optional".into()],
        ])?;
        let order = if text.trim().is_empty() { "downloads" } else { "relevance" };
        let url = format!(
            "{}/v2/search?limit=20&index={order}&query={}&facets={}",
            self.at.modrinth,
            encode(text.trim()),
            encode(&facets)
        );
        Ok(self.http.json::<Answer>(&url).await?.hits)
    }

    async fn newest(&self, project: &str) -> Result<Option<Release>> {
        let list = |values: &[String]| serde_json::to_string(values).map(|t| encode(&t));
        let url = format!(
            "{}/v2/project/{}/version?loaders={}&game_versions={}",
            self.at.modrinth,
            encode(project),
            list(&self.rules.loaders)?,
            list(&[self.version.to_string()])?
        );
        let mut all: Vec<Release> = self.http.json(&url).await?;
        let index = all.iter().position(|r| r.version_type == "release").unwrap_or(0);
        Ok((index < all.len()).then(|| all.swap_remove(index)))
    }

    /// Lo último para este Minecraft y lo que necesita. `None` si no hay nada.
    async fn pick(&self, project: &str, title: &str, dependency: bool, friends: bool) -> Result<Option<(Pick, Vec<Dependency>)>> {
        let Some(release) = self.newest(project).await? else { return Ok(None) };
        let index = release.files.iter().position(|f| f.primary).unwrap_or(0);
        let file = release.files.into_iter().nth(index).with_context(|| format!("{title} no tiene archivo."))?;
        ensure!(safe_name(&file.filename), "{title} trae un nombre de archivo que no es seguro.");
        let record = Installed {
            project: release.project_id,
            title: title.into(),
            version: release.version_number,
            file: file.filename,
            dependency,
            friends,
            waiting: false,
        };
        let pick = Pick { record, url: file.url, hash: Hash::Sha512(file.hashes.sha512), release: release.id };
        Ok(Some((pick, release.dependencies)))
    }

    fn missing(&self, title: &str) -> String {
        format!("{title} todavía no tiene versión para Minecraft {}.", self.version)
    }

    /// Lo pedido y todo lo que necesita y todavía no está en `have`.
    pub async fn resolve(&self, hit: &Hit, have: &[Installed]) -> Result<Vec<Pick>> {
        let found = self.pick(&hit.project_id, &hit.title, false, hit.needed_by_friends()).await?;
        let (first, needs) = found.with_context(|| self.missing(&hit.title))?;
        self.complete(first, needs, have).await
    }

    /// Qué descargar para ponerlo al día, con lo nuevo que necesite: nada si ya
    /// lo está. `None` si no existe para este Minecraft.
    pub async fn update(&self, old: &Installed, have: &[Installed]) -> Result<Option<Vec<Pick>>> {
        let Some((first, needs)) = self.pick(&old.project, &old.title, old.dependency, old.friends).await? else {
            return Ok(None);
        };
        if first.record.version == old.version {
            return Ok(Some(vec![]));
        }
        self.complete(first, needs, have).await.map(Some)
    }

    async fn complete(&self, first: Pick, mut pending: Vec<Dependency>, have: &[Installed]) -> Result<Vec<Pick>> {
        #[derive(Deserialize)]
        struct Project {
            title: String,
            #[serde(default)]
            client_side: String,
        }
        let mut picks = vec![first];
        while let Some(dependency) = pending.pop() {
            let Some(id) = dependency.project_id.filter(|_| dependency.dependency_type == "required") else {
                continue;
            };
            if picks.iter().any(|p| p.record.project == id) || have.iter().any(|i| i.project == id) {
                continue;
            }
            ensure!(picks.len() < 30, "{} necesita demasiadas cosas.", picks[0].record.title);
            let info: Project = self.http.json(&format!("{}/v2/project/{}", self.at.modrinth, encode(&id))).await?;
            let found = self.pick(&id, &info.title, true, info.client_side == "required").await?;
            let (pick, more) = found.with_context(|| self.missing(&info.title))?;
            picks.push(pick);
            pending.extend(more);
        }
        Ok(picks)
    }

    /// Pone cada archivo en su sitio cuando ya llegaron todos: o entra completo
    /// o no entra nada.
    pub async fn download(&self, picks: &[Pick], dir: &Path) -> Result<()> {
        let part = |pick: &Pick| dir.join(format!("{}.{}", pick.record.file, pick.release));
        for pick in picks {
            if let Err(e) = self.http.download(&pick.url, &part(pick), &pick.hash, &|_, _| {}).await {
                picks.iter().for_each(|p| _ = std::fs::remove_file(part(p)));
                return Err(e);
            }
        }
        for pick in picks {
            tokio::fs::rename(part(pick), dir.join(&pick.record.file)).await?;
        }
        Ok(())
    }
}

fn safe_name(name: &str) -> bool {
    name.ends_with(".jar") && !name.starts_with('.') && !name.contains(['/', '\\', ':', '\0']) && name.len() < 200
}

const OFF: &str = ".apagado";

/// Un archivo de la carpeta, lo pusiera Fogata o el usuario.
#[derive(Clone, Debug, PartialEq)]
pub struct Addon {
    /// Sin el `.apagado` del final.
    pub file: String,
    pub enabled: bool,
    pub record: Option<Installed>,
}

impl Addon {
    pub fn title(&self) -> &str {
        self.record.as_ref().map_or_else(|| self.file.trim_end_matches(".jar"), |r| &r.title)
    }
}

pub fn list(dir: &Path, records: &[Installed]) -> Vec<Addon> {
    let mut all: Vec<Addon> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let file = name.strip_suffix(OFF).unwrap_or(&name).to_string();
            let record = records.iter().find(|r| r.file == file).cloned();
            file.ends_with(".jar").then_some(Addon { enabled: file == name, file, record })
        })
        .collect();
    all.sort_by_key(|a| a.title().to_lowercase());
    all
}

fn find(dir: &Path, file: &str) -> Result<PathBuf> {
    ensure!(safe_name(file), "Ese archivo no existe.");
    let on = dir.join(file);
    Ok(if on.exists() { on } else { dir.join(format!("{file}{OFF}")) })
}

pub fn is_on(dir: &Path, file: &str) -> bool {
    dir.join(file).exists()
}

/// Quita el archivo viejo cuando ya está el nuevo, que puede llamarse igual.
pub fn replace(dir: &Path, old: &str, new: &str) -> Result<()> {
    let off = dir.join(format!("{old}{OFF}"));
    if off.exists() {
        std::fs::remove_file(off).with_context(|| format!("No se pudo quitar {old}"))
    } else if old != new {
        remove(dir, old)
    } else {
        Ok(())
    }
}

pub fn enable(dir: &Path, file: &str, enabled: bool) -> Result<()> {
    let from = find(dir, file)?;
    let to = dir.join(if enabled { file.to_string() } else { format!("{file}{OFF}") });
    std::fs::rename(from, to).with_context(|| format!("No se pudo cambiar {file}"))
}

pub fn remove(dir: &Path, file: &str) -> Result<()> {
    std::fs::remove_file(find(dir, file)?).with_context(|| format!("No se pudo quitar {file}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_apagan_sin_borrarlos() {
        let dir = std::env::temp_dir().join(format!("fogata-mods-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("chunky.jar"), "x").unwrap();
        std::fs::write(dir.join("config.yml"), "x").unwrap();
        enable(&dir, "chunky.jar", false).unwrap();
        let state = |dir: &Path| list(dir, &[]).iter().map(|a| (a.file.clone(), a.enabled)).collect::<Vec<_>>();
        assert_eq!(state(&dir), [("chunky.jar".into(), false)]);
        enable(&dir, "chunky.jar", true).unwrap();
        assert_eq!(state(&dir), [("chunky.jar".into(), true)]);
        assert!(remove(&dir, "../chunky.jar").is_err());
        remove(&dir, "chunky.jar").unwrap();
        assert_eq!(state(&dir), []);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn los_nombres_raros_no_salen_de_la_carpeta() {
        assert!(safe_name("fabric-api-0.140.0+1.21.11.jar"));
        for malo in ["../x.jar", "a/b.jar", "a\\b.jar", "C:x.jar", "x.exe", ".jar", ""] {
            assert!(!safe_name(malo), "{malo}");
        }
        assert_eq!(encode("[\"a b\"]"), "%5B%22a%20b%22%5D");
    }
}
