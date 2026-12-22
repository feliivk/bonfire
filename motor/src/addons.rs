//! Plugins y mods: los archivos de la carpeta y lo que se sabe de cada uno.

use crate::files::slug;
use crate::http::{Download, Progress};
use crate::jar::{self, JarInfo};
use crate::profile::Addons;
use crate::providers::{Project, Provider, Shop, Upload, best};
use anyhow::{Context, Result, ensure};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Lo que bonfire recuerda de un archivo cuya página conoce.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Installed {
    pub provider: Provider,
    pub project: String,
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub author: String,
    pub icon: Option<String>,
    pub page: String,
    /// La versión publicada que es este archivo.
    pub upload: String,
    pub version: String,
    pub date: Option<NaiveDateTime>,
    pub file: String,
    /// Lo instaló otro que lo necesita.
    pub dependency: bool,
    /// Los amigos también lo tienen que instalar.
    pub friends: bool,
    /// Lo apagó bonfire porque no lo encontró para este Minecraft.
    pub waiting: bool,
    /// Solo sirve en el PC de quien juega.
    pub for_players: bool,
}

impl Installed {
    pub fn new(project: &Project, upload: &Upload, file: &str) -> Installed {
        Installed {
            provider: project.provider,
            project: project.id.clone(),
            slug: project.slug.clone(),
            title: project.title.clone(),
            summary: project.summary.clone(),
            author: project.author.clone(),
            icon: project.icon.clone(),
            page: project.page.clone(),
            upload: upload.id.clone(),
            version: upload.name.clone(),
            date: upload.date,
            file: file.into(),
            dependency: false,
            friends: project.friends,
            waiting: false,
            for_players: project.for_players,
        }
    }

    /// Lo justo para volver a buscarlo en su sitio.
    pub fn project(&self) -> Project {
        Project {
            provider: self.provider,
            id: self.project.clone(),
            slug: self.slug.clone(),
            title: self.title.clone(),
            summary: self.summary.clone(),
            author: self.author.clone(),
            downloads: 0,
            icon: self.icon.clone(),
            updated: self.date,
            friends: self.friends,
            for_players: self.for_players,
            page: self.page.clone(),
        }
    }

    /// El mismo proyecto, aunque venga de otro sitio.
    pub fn is(&self, project: &Project) -> bool {
        let same = |a: &str, b: &str| !a.is_empty() && a.eq_ignore_ascii_case(b);
        self.provider == project.provider && self.project == project.id
            || same(&self.slug, &project.slug)
            || same(&self.title, &project.title)
    }
}

/// Lo que hace falta descargar para añadir algo.
#[derive(Debug, Clone)]
pub struct Pick {
    pub record: Installed,
    download: Download,
}

/// Elige versiones para un servidor concreto.
pub struct Store<'a> {
    pub shop: Shop<'a>,
    pub rules: &'a Addons,
    pub version: &'a str,
}

impl Store<'_> {
    /// `upload` es la versión que pidió el usuario; sin ella, la mejor.
    /// `None` si no hay nada para este Minecraft.
    async fn pick(&self, project: &Project, upload: Option<&Upload>, dependency: bool) -> Result<Option<(Pick, Vec<String>)>> {
        let upload = match upload {
            Some(upload) => upload.clone(),
            None => {
                let all = self.shop.uploads(project.provider, &project.id, self.rules, self.version).await?;
                let Some(found) = best(&all) else { return Ok(None) };
                found.clone()
            }
        };
        let title = &project.title;
        let download = upload.file.clone().with_context(|| {
            format!(
                "El autor de {title} solo deja descargarlo desde su página. Descárgalo allí y añádelo con «Desde un archivo»."
            )
        })?;
        ensure!(safe_name(&download.name), "{title} trae un nombre de archivo que no es seguro.");
        let record = Installed { dependency, ..Installed::new(project, &upload, &download.name) };
        Ok(Some((Pick { record, download }, upload.needs)))
    }

    fn missing(&self, title: &str) -> String {
        format!("{title} todavía no tiene versión para Minecraft {}.", self.version)
    }

    /// Lo pedido y todo lo que necesita y todavía no está en `have`.
    pub async fn resolve(&self, project: &Project, upload: Option<&Upload>, have: &[Installed]) -> Result<Vec<Pick>> {
        let found = self.pick(project, upload, false).await?;
        let (first, needs) = found.with_context(|| self.missing(&project.title))?;
        self.complete(first, needs, have).await
    }

    /// Qué descargar para ponerlo al día, con lo nuevo que necesite: nada si ya
    /// lo está. `None` si no existe para este Minecraft.
    pub async fn update(&self, old: &Installed, have: &[Installed]) -> Result<Option<Vec<Pick>>> {
        let Some((first, needs)) = self.pick(&old.project(), None, old.dependency).await? else { return Ok(None) };
        // Los de la 0.1 no recordaban cuál era, solo cómo se llamaba.
        let same = if old.upload.is_empty() { first.record.version == old.version } else { first.record.upload == old.upload };
        if same {
            return Ok(Some(vec![]));
        }
        self.complete(first, needs, have).await.map(Some)
    }

    /// Qué descargar para cambiarlo por la versión que pide el usuario.
    pub async fn switch(&self, old: &Installed, upload: &Upload, have: &[Installed]) -> Result<Vec<Pick>> {
        let found = self.pick(&old.project(), Some(upload), old.dependency).await?;
        let (first, needs) = found.with_context(|| self.missing(&old.title))?;
        self.complete(first, needs, have).await
    }

    async fn complete(&self, first: Pick, mut pending: Vec<String>, have: &[Installed]) -> Result<Vec<Pick>> {
        let site = first.record.provider;
        let mut picks = vec![first];
        while let Some(id) = pending.pop() {
            if picks.iter().any(|p| p.record.project == id) || have.iter().any(|i| i.provider == site && i.project == id) {
                continue;
            }
            ensure!(picks.len() < 30, "{} necesita demasiadas cosas.", picks[0].record.title);
            let project = self.shop.project(site, &id).await?;
            // Quizá ya está, descargado de otro sitio.
            if have.iter().any(|i| i.is(&project)) {
                continue;
            }
            let (pick, more) = self.pick(&project, None, true).await?.with_context(|| self.missing(&project.title))?;
            picks.push(pick);
            pending.extend(more);
        }
        Ok(picks)
    }

    /// Pone cada archivo en su sitio cuando ya llegaron todos: o entra completo
    /// o no entra nada.
    pub async fn download(&self, picks: &[Pick], dir: &Path, progress: Progress<'_>) -> Result<()> {
        let part = |pick: &Pick| dir.join(format!("{}.{}", pick.record.file, slug(&pick.record.upload)));
        let items = picks.iter().map(|p| (p.download.clone(), part(p))).collect();
        if let Err(e) = self.shop.http.download_all(items, progress).await {
            picks.iter().for_each(|p| _ = std::fs::remove_file(part(p)));
            return Err(e);
        }
        for pick in picks {
            tokio::fs::rename(part(pick), dir.join(&pick.record.file)).await?;
        }
        Ok(())
    }
}

pub fn safe_name(name: &str) -> bool {
    name.ends_with(".jar") && !name.starts_with('.') && !name.contains(['/', '\\', ':', '\0']) && name.len() < 200
}

const OFF: &str = ".apagado";
/// Cómo los apagan otros programas.
const OFF_TOO: &str = ".disabled";

/// Un archivo de la carpeta, lo pusiera bonfire o el usuario.
#[derive(Clone, Debug, PartialEq)]
pub struct Addon {
    /// Sin el `.apagado` del final.
    pub file: String,
    pub enabled: bool,
    pub size: u64,
    pub changed: Option<SystemTime>,
    /// Lo que dice su página, si se encontró.
    pub record: Option<Installed>,
    /// Lo que dice él mismo por dentro.
    pub info: Arc<JarInfo>,
}

impl Addon {
    /// Está en uso y quien entre también lo tiene que instalar. Sin su página se
    /// supone que sí, si no dice lo contrario: pedir uno de más molesta menos que
    /// callar uno sin el que no se entra.
    pub fn for_friends(&self) -> bool {
        self.enabled && self.record.as_ref().map_or_else(|| self.info.for_players(), |r| r.friends)
    }

    /// Cómo lo llaman los demás mods. Al actualizarlo cambia el archivo, pero esto
    /// no. Del que no lo dice, el archivo.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &String> {
        let own = self.info.ids.is_empty().then_some(&self.file);
        self.info.ids.iter().chain(own)
    }

    pub fn title(&self) -> &str {
        let told = self.record.as_ref().map(|r| r.title.as_str()).filter(|t| !t.is_empty());
        told.or(self.info.name.as_deref()).unwrap_or_else(|| self.file.trim_end_matches(".jar"))
    }

    pub fn version(&self) -> Option<&str> {
        let told = self.record.as_ref().map(|r| r.version.as_str()).filter(|t| !t.is_empty());
        self.info.version.as_deref().or(told)
    }

    /// Cuándo salió, según su página o según él mismo.
    pub fn date(&self) -> Option<NaiveDateTime> {
        self.record.as_ref().and_then(|r| r.date).or(self.info.built)
    }

    pub fn summary(&self) -> &str {
        let told = self.record.as_ref().map(|r| r.summary.as_str()).filter(|t| !t.is_empty());
        told.unwrap_or(&self.info.summary)
    }

    pub fn author(&self) -> &str {
        let told = self.record.as_ref().map(|r| r.author.as_str()).filter(|t| !t.is_empty());
        told.unwrap_or(&self.info.author)
    }
}

/// Los que están en uso, por su nombre para los demás.
pub(crate) fn keys(all: &[Addon]) -> BTreeSet<String> {
    all.iter().filter(|a| a.enabled).flat_map(Addon::keys).cloned().collect()
}

/// El nombre de un archivo sin la marca de apagado.
pub fn bare(name: &str) -> &str {
    name.strip_suffix(OFF).or(name.strip_suffix(OFF_TOO)).unwrap_or(name)
}

/// Lo que hay en la carpeta. `before` es la lista anterior: lo que no cambió no
/// se vuelve a abrir, que con doscientos mods se nota.
pub fn list(dir: &Path, records: &[Installed], before: &[Addon]) -> Vec<Addon> {
    let mut all: Vec<Addon> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let file = bare(&name).to_string();
            let info = e.metadata().ok()?;
            if !file.ends_with(".jar") || !info.is_file() {
                return None;
            }
            let (size, changed) = (info.len(), info.modified().ok());
            let known = before.iter().find(|a| a.file == file && a.size == size && a.changed == changed);
            Some(Addon {
                enabled: file == name,
                size,
                changed,
                record: records.iter().find(|r| r.file == file).cloned(),
                info: known.map_or_else(|| Arc::new(jar::read(&e.path()).unwrap_or_default()), |a| a.info.clone()),
                file,
            })
        })
        .collect();
    all.sort_by_cached_key(|a| (a.title().to_lowercase(), a.file.clone()));
    // El mismo archivo encendido y apagado a la vez cuenta una sola.
    all.dedup_by(|a, b| {
        a.file == b.file && {
            b.enabled |= a.enabled;
            true
        }
    });
    all
}

/// Los encendidos que solo sirven en el PC de quien juega, y con los que un
/// servidor puede no abrir: los que lo dicen por dentro, los de `told` y los
/// que no funcionan sin alguno de esos.
pub fn only_for_players(all: &[Addon], loaders: &[String], told: &dyn Fn(&str) -> bool) -> Vec<String> {
    let on: Vec<&Addon> = all.iter().filter(|a| a.enabled).collect();
    let mut out: Vec<bool> = on.iter().map(|a| a.info.client_only || told(&a.file)).collect();
    loop {
        let has = |id: &str, off: bool| on.iter().zip(&out).any(|(a, o)| *o == off && a.info.has(id));
        // Lo que no trae nadie no dice nada: quizá es opcional de verdad.
        let left = |a: &Addon| a.info.needs_on(loaders).any(|id| !has(id, false) && has(id, true));
        let more: Vec<usize> = (0..on.len()).filter(|i| !out[*i] && left(on[*i])).collect();
        if more.is_empty() {
            break;
        }
        more.into_iter().for_each(|i| out[i] = true);
    }
    on.iter().zip(out).filter(|(_, out)| *out).map(|(a, _)| a.file.clone()).collect()
}

/// Lo que piden los encendidos y no trae ninguno: el nombre interno de lo que
/// falta y quién lo pide.
pub fn lacking<'a>(all: &'a [Addon], loaders: &[String]) -> Vec<(String, Vec<&'a str>)> {
    let on: Vec<&Addon> = all.iter().filter(|a| a.enabled).collect();
    let mut out: Vec<(String, Vec<&str>)> = vec![];
    for one in &on {
        for id in one.info.needs_on(loaders).filter(|id| !on.iter().any(|a| a.info.has(id))) {
            match out.iter_mut().find(|(known, _)| known.eq_ignore_ascii_case(id)) {
                Some((_, who)) => who.push(one.title()),
                None => out.push((id.to_string(), vec![one.title()])),
            }
        }
    }
    out
}

pub fn find(dir: &Path, file: &str) -> Result<PathBuf> {
    ensure!(safe_name(file), "Ese archivo no existe.");
    let ways = ["", OFF, OFF_TOO].map(|end| dir.join(format!("{file}{end}")));
    ways.into_iter().find(|p| p.exists()).with_context(|| format!("Ya no está {file}."))
}

pub fn is_on(dir: &Path, file: &str) -> bool {
    dir.join(file).exists()
}

/// Quita el archivo viejo cuando ya está el nuevo, que puede llamarse igual.
pub fn replace(dir: &Path, old: &str, new: &str) -> Result<()> {
    for end in [OFF, OFF_TOO] {
        let off = dir.join(format!("{old}{end}"));
        if off.exists() {
            return std::fs::remove_file(off).with_context(|| format!("No se pudo quitar {old}"));
        }
    }
    if old != new { remove(dir, old) } else { Ok(()) }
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
    use crate::tree::tests::{put, temp, zip};

    #[test]
    fn se_apagan_sin_borrarlos() {
        let dir = temp("mods");
        put(&dir, "chunky.jar", "x");
        put(&dir, "config.yml", "x");
        put(&dir, "viejo.jar.disabled", "x");
        let state = |dir: &Path| list(dir, &[], &[]).iter().map(|a| (a.file.clone(), a.enabled)).collect::<Vec<_>>();
        enable(&dir, "chunky.jar", false).unwrap();
        assert_eq!(state(&dir), [("chunky.jar".into(), false), ("viejo.jar".into(), false)]);
        enable(&dir, "chunky.jar", true).unwrap();
        enable(&dir, "viejo.jar", true).unwrap();
        assert_eq!(state(&dir), [("chunky.jar".into(), true), ("viejo.jar".into(), true)]);
        assert!(remove(&dir, "../chunky.jar").is_err());
        remove(&dir, "chunky.jar").unwrap();
        remove(&dir, "viejo.jar").unwrap();
        assert_eq!(state(&dir), []);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn el_nombre_de_verdad_sale_de_la_pagina_o_del_archivo() {
        let dir = temp("nombres");
        let toml = "[[mods]]\nmodId=\"tacz\"\ndisplayName=\"Timeless and Classics Zero\"\nversion=\"1.1.4\"\n";
        put(&dir, "tacz-1.20.1-1.1.4.jar", zip(&[("META-INF/mods.toml", toml.as_bytes())]));
        put(&dir, "raro.jar", "no es un zip");
        put(&dir, "jei-1.20.1.jar", "x");
        let record = Installed {
            title: "Just Enough Items (JEI)".into(),
            version: "15.2".into(),
            file: "jei-1.20.1.jar".into(),
            ..Default::default()
        };
        let all = list(&dir, &[record], &[]);
        let seen: Vec<(&str, Option<&str>)> = all.iter().map(|a| (a.title(), a.version())).collect();
        assert_eq!(
            seen,
            [("Just Enough Items (JEI)", Some("15.2")), ("raro", None), ("Timeless and Classics Zero", Some("1.1.4"))]
        );
        // La segunda vez no se abre lo que no cambió.
        let again = list(&dir, &[], &all);
        assert!(again.iter().all(|a| all.iter().any(|b| Arc::ptr_eq(&a.info, &b.info))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn aparta_los_que_son_solo_para_jugar() {
        let dir = temp("jugar");
        let card = |id: &str, needs: &str, top: &str| {
            let toml = format!("{top}\n[[mods]]\nmodId=\"{id}\"\n");
            let needs = needs.split_whitespace().map(|n| format!("[[dependencies.{id}]]\nmodId=\"{n}\"\nmandatory=true\n"));
            zip(&[("META-INF/mods.toml", (toml + &needs.collect::<String>()).as_bytes())])
        };
        put(&dir, "sombras.jar", card("sombras", "", "clientSideOnly=true"));
        put(&dir, "retoque.jar", card("retoque", "sombras", ""));
        put(&dir, "del-retoque.jar", card("delretoque", "retoque biblioteca", ""));
        put(&dir, "biblioteca.jar", card("biblioteca", "", ""));
        put(&dir, "zombis.jar", card("zombis", "biblioteca nadie", ""));
        put(&dir, "menu.jar", card("menu", "", ""));
        let (all, forge) = (list(&dir, &[], &[]), ["forge".to_string()]);
        let off = only_for_players(&all, &forge, &|file| file == "menu.jar");
        assert_eq!(off, ["del-retoque.jar", "menu.jar", "retoque.jar", "sombras.jar"]);
        off.iter().for_each(|file| enable(&dir, file, false).unwrap());
        let all = list(&dir, &[], &[]);
        assert!(only_for_players(&all, &forge, &|_| false).is_empty());
        assert_eq!(lacking(&all, &forge), [("nadie".to_string(), vec!["zombis"])]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn los_nombres_raros_no_salen_de_la_carpeta() {
        assert!(safe_name("fabric-api-0.140.0+1.21.11.jar"));
        for malo in ["../x.jar", "a/b.jar", "a\\b.jar", "C:x.jar", "x.exe", ".jar", ""] {
            assert!(!safe_name(malo), "{malo}");
        }
    }
}
