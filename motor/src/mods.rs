//! Los mods y plugins de un servidor: buscarlos, ponerlos, quitarlos y ponerles
//! nombre a los que ya estaban.

use crate::addons::{self, Addon, Installed, Pick, Store};
use crate::engine::{Engine, IN_USE};
use crate::http::{hex, tidy_key};
use crate::jar;
use crate::packs;
use crate::profile::{Addons, Kind};
use crate::providers::{Detail, NO_KEY, Project, Provider, Shop, Upload, fingerprint};
use crate::server::Server;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha512};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Lo que contestó cada sitio en una búsqueda.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    pub found: Vec<Project>,
    /// Puede haber más en la página siguiente.
    pub more: bool,
    /// Los sitios que no contestaron, y por qué.
    pub failed: Vec<(Provider, String)>,
}

impl Engine {
    // ── CurseForge ────────────────────────────────────────────

    pub(crate) fn curseforge_key(&self) -> Option<String> {
        self.0.prefs.lock().unwrap().curseforge()
    }

    pub fn has_curseforge(&self) -> bool {
        self.curseforge_key().is_some()
    }

    /// Prueba la clave antes de guardarla. Sin clave, borra la que hubiera.
    pub async fn set_curseforge(&self, key: Option<&str>) -> Result<()> {
        let key = key.map(tidy_key).transpose()?;
        if key.is_some() {
            self.shop(&key).curseforge_check().await?;
        }
        let mut prefs = self.0.prefs.lock().unwrap();
        prefs.set_curseforge(key.as_deref())?;
        prefs.save(&self.0.dirs.prefs())?;
        drop(prefs);
        // Con otro sitio donde mirar, los que no aparecían quizá aparezcan.
        for server in self.servers() {
            server.edit(|r| r.strangers.clear())?;
        }
        self.touch();
        Ok(())
    }

    pub(crate) fn shop<'a>(&'a self, key: &'a Option<String>) -> Shop<'a> {
        Shop { http: &self.0.sources.http, at: &self.0.sources.at, key: key.as_deref() }
    }

    // ── Buscar ────────────────────────────────────────────────

    fn rules<'a>(&'a self, server: &Server) -> Result<&'a Addons> {
        let Kind { addons, name, .. } = self.kind(&server.record())?;
        addons.as_ref().with_context(|| format!("El servidor {name} no admite añadidos."))
    }

    pub(crate) fn addon_folder(&self, server: &Server) -> Result<PathBuf> {
        Ok(server.files().join(&self.rules(server)?.folder))
    }

    /// Dónde se puede buscar lo de este servidor.
    pub fn sites(&self, id: &str) -> Vec<Provider> {
        self.server(id).and_then(|s| Ok(Shop::sites(self.rules(&s)?))).unwrap_or_default()
    }

    /// Busca en los sitios pedidos a la vez y mezcla lo que contesten.
    pub async fn search_addons(&self, id: &str, sites: &[Provider], text: &str, page: usize) -> Result<Results> {
        let server = self.server(id)?;
        let (rules, version, key) = (self.rules(&server)?, server.record().version.clone(), self.curseforge_key());
        let shop = self.shop(&key);
        let mut out = Results::default();
        let mut lists = vec![];
        for (site, answer) in all(sites, |site| shop.search(site, rules, &version, text, page)).await {
            match answer {
                Ok(list) => {
                    out.more |= list.len() == crate::providers::PAGE;
                    lists.push(list);
                }
                Err(e) if sites.len() == 1 => return Err(e),
                Err(e) => out.failed.push((site, format!("{e:#}"))),
            }
        }
        ensure!(!lists.is_empty() || out.failed.is_empty(), "{}", out.failed[0].1);
        out.found = merge(lists);
        Ok(out)
    }

    /// Modpacks que bonfire sabe montar.
    pub async fn search_packs(&self, game: &str, site: Provider, text: &str, page: usize) -> Result<Vec<Project>> {
        let (loaders, key) = (packs::loaders(self.game(game)?), self.curseforge_key());
        ensure!(site != Provider::CurseForge || key.is_some(), "{NO_KEY}");
        self.shop(&key).search_packs(site, &loaders, text, page).await
    }

    pub async fn pack_uploads(&self, project: &Project) -> Result<Vec<Upload>> {
        let key = self.curseforge_key();
        let all = self.shop(&key).pack_uploads(project.provider, &project.id).await?;
        ensure!(!all.is_empty(), "{} todavía no tiene ninguna versión publicada.", project.title);
        Ok(all)
    }

    /// Lo que cuenta su página.
    pub async fn detail(&self, project: &Project) -> Result<Detail> {
        let key = self.curseforge_key();
        self.shop(&key).detail(project).await
    }

    /// Las versiones de un mod que sirven para este servidor.
    pub async fn uploads(&self, id: &str, project: &Project) -> Result<Vec<Upload>> {
        let server = self.server(id)?;
        let (rules, version, key) = (self.rules(&server)?, server.record().version.clone(), self.curseforge_key());
        self.shop(&key).uploads(project.provider, &project.id, rules, &version).await
    }

    /// El dibujo que trae un archivo por dentro.
    pub fn addon_picture(&self, id: &str, file: &str) -> Result<Vec<u8>> {
        let server = self.server(id)?;
        let known = server.state().addons.clone();
        let addon = known.iter().find(|a| a.file == file).context("Ya no está.")?;
        let icon = addon.info.icon.as_ref().context("No trae dibujo.")?;
        jar::picture_of(&addons::find(&self.addon_folder(&server)?, file)?, icon)
    }

    // ── Poner y quitar ────────────────────────────────────────

    /// Lo instala con todo lo que necesite. Devuelve cuántas cosas más entraron.
    pub async fn add_addon(&self, id: &str, project: &Project, upload: Option<&Upload>) -> Result<usize> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        let (record, key) = (server.record(), self.curseforge_key());
        let store = Store { shop: self.shop(&key), rules: self.rules(&server)?, version: &record.version };
        ensure!(!record.addons.iter().any(|a| a.is(project)), "{} ya está instalado.", project.title);
        let _working = self.work(&server, &format!("Instalando {}", project.title));
        let picks = store.resolve(project, upload, &record.addons).await?;
        let dir = self.addon_folder(&server)?;
        let progress = self.progress(&server, &format!("Instalando {}", project.title));
        store.download(&picks, &dir, &progress).await?;
        server.edit(|r| r.addons.extend(picks.iter().map(|p| p.record.clone())))?;
        self.refresh_addons(&server);
        Ok(picks.len() - 1)
    }

    /// Copia un archivo que descargó el usuario.
    pub async fn add_addon_file(&self, id: &str, path: &Path) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        ensure!(addons::safe_name(&name), "Elige un archivo .jar.");
        let dir = self.addon_folder(&server)?;
        ensure!(addons::find(&dir, &name).is_err(), "{name} ya está en la carpeta.");
        jar::read(path).context("Ese archivo no es un mod o está dañado.")?;
        std::fs::create_dir_all(&dir)?;
        tokio::fs::copy(path, dir.join(&name)).await.context("No se pudo copiar el archivo")?;
        self.name_addons(&server).await;
        self.changed(&server);
        Ok(())
    }

    /// Los del modpack que hay que traer a mano y todavía no están: nombre y
    /// página.
    pub fn missing(&self, id: &str) -> Vec<(String, String)> {
        let Ok(server) = self.server(id) else { return vec![] };
        let missing = server.record().pack.as_ref().map(|p| p.missing.clone()).unwrap_or_default();
        let addons = server.state().addons.clone();
        let here = |title: &str, page: &str| {
            let same = |r: &Installed| !r.page.is_empty() && page.starts_with(&r.page);
            addons.iter().any(|a| a.title().eq_ignore_ascii_case(title) || a.record.as_ref().is_some_and(same))
        };
        missing.into_iter().filter(|(title, page)| !here(title, page)).collect()
    }

    /// Pone al día algo añadido y dice si cambió. `None` si no existe para el
    /// Minecraft de este servidor.
    pub(crate) async fn renew(&self, server: &Arc<Server>, old: &Installed) -> Result<Option<bool>> {
        let (record, key) = (server.record(), self.curseforge_key());
        ensure!(old.provider != Provider::CurseForge || key.is_some(), "{NO_KEY}");
        let store = Store { shop: self.shop(&key), rules: self.rules(server)?, version: &record.version };
        let dir = self.addon_folder(server)?;
        let label = format!("Actualizando {}", old.title);
        let _working = self.work(server, &label);
        let Some(picks) = store.update(old, &record.addons).await? else { return Ok(None) };
        if picks.is_empty() && !old.waiting {
            return Ok(Some(false));
        }
        store.download(&picks, &dir, &self.progress(server, &label)).await?;
        swap(server, &dir, old, picks)?;
        Ok(Some(true))
    }

    /// Cambia algo añadido por otra de sus versiones.
    pub async fn switch_addon(&self, id: &str, file: &str, upload: &Upload) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        let (record, key) = (server.record(), self.curseforge_key());
        let old = record.addons.iter().find(|a| a.file == file).context("Ya no está.")?;
        let store = Store { shop: self.shop(&key), rules: self.rules(&server)?, version: &record.version };
        let (dir, label) = (self.addon_folder(&server)?, format!("Cambiando {}", old.title));
        let _working = self.work(&server, &label);
        let picks = store.switch(old, upload, &record.addons).await?;
        store.download(&picks, &dir, &self.progress(&server, &label)).await?;
        swap(&server, &dir, old, picks)?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(())
    }

    /// Busca versiones nuevas de todo lo añadido. Devuelve lo que cambió.
    pub async fn update_addons(&self, id: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        ensure!(server.record().pack.is_none(), "Los mods de un modpack los elige su autor: cambian con el modpack.");
        let mut fresh = vec![];
        let mut result = Ok(());
        for old in &server.record().addons {
            match self.renew(&server, old).await {
                Ok(Some(true)) => fresh.push(old.title.clone()),
                Ok(_) => {}
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        self.refresh_addons(&server);
        self.changed(&server);
        result.map(|()| fresh)
    }

    pub fn enable_addon(&self, id: &str, file: &str, enabled: bool) -> Result<()> {
        self.change_addon(id, |dir| addons::enable(dir, file, enabled))?;
        let server = self.server(id)?;
        server.edit(|r| r.addons.iter_mut().filter(|a| a.file == file).for_each(|a| a.waiting = false))?;
        self.refresh_addons(&server);
        Ok(())
    }

    pub fn remove_addon(&self, id: &str, file: &str) -> Result<()> {
        self.change_addon(id, |dir| addons::remove(dir, file))?;
        let server = self.server(id)?;
        server.edit(|r| r.addons.retain(|a| a.file != file))?;
        self.refresh_addons(&server);
        Ok(())
    }

    fn change_addon(&self, id: &str, change: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
        let server = self.server(id)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        change(&self.addon_folder(&server)?)?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(())
    }

    // ── Ponerles nombre ───────────────────────────────────────

    /// Cuántos archivos hay de los que todavía no se conoce la página.
    pub fn unnamed(&self, id: &str) -> usize {
        let Ok(server) = self.server(id) else { return 0 };
        let asked = server.record().strangers.clone();
        server.state().addons.iter().filter(|a| a.record.is_none() && !asked.contains(&a.file)).count()
    }

    /// Busca por su contenido la página de los archivos que no puso bonfire. Del
    /// PC solo salen sus huellas. Devuelve cuántos encontró.
    pub async fn identify(&self, id: &str) -> Result<usize> {
        let server = self.server(id)?;
        let asked = server.record().strangers.clone();
        let known = server.state().addons.clone();
        let files: Vec<Addon> = known.iter().filter(|a| a.record.is_none() && !asked.contains(&a.file)).cloned().collect();
        if files.is_empty() {
            return Ok(0);
        }
        let (dir, names) = (self.addon_folder(&server)?, files.iter().map(|a| a.file.clone()).collect::<Vec<_>>());
        let prints = tokio::task::spawn_blocking(move || {
            let print = |name: &String| {
                let raw = std::fs::read(addons::find(&dir, name)?)?;
                Ok((hex(&Sha512::digest(&raw)), fingerprint(&raw)))
            };
            names.iter().map(print).collect::<Result<Vec<_>>>()
        })
        .await??;
        let key = self.curseforge_key();
        let found = self.shop(&key).identify(&prints).await?;
        let count = found.len();
        server.edit(|r| {
            for (at, (project, upload)) in &found {
                let file = &files[*at].file;
                if !r.addons.iter().any(|a| a.file == *file) {
                    r.addons.push(Installed::new(project, upload, file));
                }
            }
            let known = |file: &String| r.addons.iter().any(|a| a.file == *file);
            let unknown: Vec<String> = files.iter().map(|a| a.file.clone()).filter(|f| !known(f)).collect();
            r.strangers.extend(unknown);
        })?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(count)
    }
}

/// Pone lo descargado en el lugar de lo que había, sin encender lo que el
/// usuario apagó. Lo que esperaba una versión sí vuelve.
fn swap(server: &Server, dir: &Path, old: &Installed, picks: Vec<Pick>) -> Result<()> {
    let on = old.waiting || addons::is_on(dir, &old.file);
    let mut picks = picks.into_iter().map(|p| p.record);
    let new = match picks.next() {
        Some(new) => {
            addons::replace(dir, &old.file, &new.file)?;
            new
        }
        None => Installed { waiting: false, ..old.clone() },
    };
    addons::enable(dir, &new.file, on)?;
    server.edit(|r| {
        r.addons.iter_mut().filter(|a| a.file == old.file).for_each(|a| *a = new.clone());
        r.addons.extend(picks);
    })
}

/// Pregunta a todos los sitios a la vez y devuelve lo que diga cada uno.
async fn all<T, F: Future<Output = Result<T>>>(sites: &[Provider], ask: impl Fn(Provider) -> F) -> Vec<(Provider, Result<T>)> {
    let mut waiting: Vec<_> = sites.iter().map(|s| (*s, Box::pin(ask(*s)))).collect();
    let mut out = vec![];
    std::future::poll_fn(|context| {
        waiting.retain_mut(|(site, future)| match future.as_mut().poll(context) {
            std::task::Poll::Ready(answer) => {
                out.push((*site, answer));
                false
            }
            std::task::Poll::Pending => true,
        });
        if waiting.is_empty() { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    })
    .await;
    out.sort_by_key(|(site, _)| sites.iter().position(|s| s == site));
    out
}

/// Uno de cada sitio por turnos, sin repetir los que están en varios.
fn merge(lists: Vec<Vec<Project>>) -> Vec<Project> {
    let mut out: Vec<Project> = vec![];
    let longest = lists.iter().map(Vec::len).max().unwrap_or_default();
    for at in 0..longest {
        for project in lists.iter().filter_map(|l| l.get(at)) {
            let twin = |p: &Project| p.slug.eq_ignore_ascii_case(&project.slug) || p.title.eq_ignore_ascii_case(&project.title);
            if !out.iter().any(|p| p.provider != project.provider && twin(p)) {
                out.push(project.clone());
            }
        }
    }
    out
}
