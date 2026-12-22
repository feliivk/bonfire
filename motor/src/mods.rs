//! Los mods y plugins de un servidor: buscarlos, ponerlos, quitarlos y ponerles
//! nombre a los que ya estaban.

use crate::addons::{self, Addon, Installed, Pick, Store};
use crate::engine::{Engine, IN_USE};
use crate::explain;
use crate::http::hex;
use crate::jar;
use crate::launchers;
use crate::packs;
use crate::profile::{Addons, Kind, Source};
use crate::providers::{self, Detail, Project, Provider, Query, Shop, Sort, Upload};
use crate::server::{Record, Server};
use crate::version::Version;
use anyhow::{Context, Result, ensure};
use sha1::Sha1;
use sha2::{Digest, Sha512};
use std::cmp::Reverse;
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
    pub(crate) fn shop(&self) -> Shop<'_> {
        Shop { http: &self.0.sources.http, at: &self.0.sources.at }
    }

    // ── Buscar ────────────────────────────────────────────────

    fn rules<'a>(&'a self, server: &Server) -> Result<&'a Addons> {
        let Kind { addons, name, .. } = self.kind(&server.record())?;
        addons.as_ref().with_context(|| format!("El servidor {name} no admite añadidos."))
    }

    pub(crate) fn addon_folder(&self, server: &Server) -> Result<PathBuf> {
        Ok(server.files().join(&self.rules(server)?.folder))
    }

    /// Los cargadores cuyos mods puede abrir, tal como lo dicen por dentro.
    pub(crate) fn loaders_of(&self, record: &Record) -> Result<Vec<String>> {
        let kind = self.kind(record)?;
        let mut out = kind.addons.as_ref().map(|a| a.loaders.clone()).unwrap_or_default();
        // Hasta la 1.20.4, los de NeoForge llevaban la ficha de Forge.
        if kind.source == Source::NeoForge && Version::parse(&record.version) < Version::parse("1.20.5") {
            out.push("forge".into());
        }
        Ok(out)
    }

    /// La página de CurseForge con lo que sirve para este servidor, para abrirla
    /// en el navegador.
    pub fn curseforge(&self, id: &str, text: &str, sort: Sort) -> Option<String> {
        let server = self.server(id).ok()?;
        providers::curseforge_addons(self.rules(&server).ok()?, &server.record().version, text, sort)
    }

    /// Dónde se puede buscar, sin salir de aquí, lo de este servidor.
    pub fn sites(&self, id: &str) -> Vec<Provider> {
        self.server(id).and_then(|s| Ok(Shop::sites(self.rules(&s)?))).unwrap_or_default()
    }

    /// Busca en los sitios pedidos a la vez y mezcla lo que contesten.
    pub async fn search_addons(&self, id: &str, sites: &[Provider], query: Query<'_>) -> Result<Results> {
        let server = self.server(id)?;
        let (rules, version, shop) = (self.rules(&server)?, server.record().version.clone(), self.shop());
        let mut out = Results::default();
        let mut lists = vec![];
        for (site, answer) in all(sites, |site| shop.search(site, rules, &version, query)).await {
            match answer {
                Ok(list) => {
                    out.more |= list.len() == providers::PAGE;
                    lists.push(list);
                }
                Err(e) if sites.len() == 1 => return Err(e),
                Err(e) => out.failed.push((site, explain(&e))),
            }
        }
        ensure!(!lists.is_empty() || out.failed.is_empty(), "{}", out.failed[0].1);
        out.found = merge(lists, query.sort);
        Ok(out)
    }

    /// Modpacks que bonfire sabe montar.
    pub async fn search_packs(&self, game: &str, site: Provider, query: Query<'_>) -> Result<Vec<Project>> {
        self.shop().search_packs(site, &packs::loaders(self.game(game)?), query).await
    }

    pub async fn pack_uploads(&self, project: &Project) -> Result<Vec<Upload>> {
        let all = self.shop().pack_uploads(project.provider, &project.id).await?;
        ensure!(!all.is_empty(), "{} todavía no tiene ninguna versión publicada.", project.title);
        Ok(all)
    }

    /// Lo que cuenta su página.
    pub async fn detail(&self, project: &Project) -> Result<Detail> {
        self.shop().detail(project).await
    }

    /// Las versiones de un mod que sirven para este servidor.
    pub async fn uploads(&self, id: &str, project: &Project) -> Result<Vec<Upload>> {
        let server = self.server(id)?;
        let (rules, version) = (self.rules(&server)?, server.record().version.clone());
        self.shop().uploads(project.provider, &project.id, rules, &version).await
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
        let record = server.record();
        let store = Store { shop: self.shop(), rules: self.rules(&server)?, version: &record.version };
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

    /// Copia un archivo que descargó el usuario. Si ya había otra versión de lo
    /// mismo, ocupa su lugar.
    pub async fn add_addon_file(&self, id: &str, path: &Path) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        ensure!(addons::safe_name(&name), "Elige un archivo .jar.");
        let dir = self.addon_folder(&server)?;
        ensure!(addons::find(&dir, &name).is_err(), "{name} ya está en la carpeta.");
        let info = jar::read(path).context("Ese archivo no es un mod o está dañado.")?;
        let (kind, loaders) = (self.kind(&server.record())?, self.loaders_of(&server.record())?);
        // De un servidor con su propio programa no se sabe qué admite.
        ensure!(
            info.fits(&loaders) || kind.source == Source::Own,
            "{} es para {}, y este servidor usa {}.",
            info.name.as_deref().unwrap_or(&name),
            info.loaders.iter().map(|l| loader_name(l)).collect::<Vec<_>>().join(" o "),
            kind.name
        );
        let old = server.state().addons.iter().find(|a| a.info.same(&info)).cloned();
        ensure!(old.is_none() || !server.state().phase.alive(), IN_USE);
        std::fs::create_dir_all(&dir)?;
        tokio::fs::copy(path, dir.join(&name)).await.context("No se pudo copiar el archivo")?;
        if let Some(old) = old {
            addons::remove(&dir, &old.file)?;
            addons::enable(&dir, &name, old.enabled || old.record.is_some_and(|r| r.waiting))?;
            server.edit(|r| r.addons.retain(|a| a.file != old.file))?;
        }
        self.name_addons(&server).await;
        self.changed(&server);
        Ok(())
    }

    /// Lo que piden sus mods y no trae ninguno: el nombre interno de lo que falta
    /// y quién lo pide.
    pub fn lacking(&self, id: &str) -> Vec<(String, Vec<String>)> {
        let Ok(server) = self.server(id) else { return vec![] };
        let (Ok(loaders), addons) = (self.loaders_of(&server.record()), server.state().addons.clone()) else { return vec![] };
        let own = |(id, who): (String, Vec<&str>)| (id, who.into_iter().map(String::from).collect());
        addons::lacking(&addons, &loaders).into_iter().map(own).collect()
    }

    /// Pone al día algo añadido y dice si cambió. `None` si no existe para el
    /// Minecraft de este servidor o hay que descargarlo a mano.
    pub(crate) async fn renew(&self, server: &Arc<Server>, old: &Installed) -> Result<Option<bool>> {
        if !old.provider.inside() {
            return Ok(None);
        }
        let record = server.record();
        let store = Store { shop: self.shop(), rules: self.rules(server)?, version: &record.version };
        let dir = self.addon_folder(server)?;
        let label = format!("Actualizando {}", old.title);
        let _working = self.work(server, &label);
        let Some(picks) = store.update(old, &record.addons).await? else { return Ok(None) };
        if picks.is_empty() && !old.waiting {
            return Ok(Some(false));
        }
        let on = old.waiting || addons::is_on(&dir, &old.file);
        store.download(&picks, &dir, &self.progress(server, &label)).await?;
        swap(server, &dir, old, picks, on)?;
        Ok(Some(true))
    }

    /// Cambia algo añadido por otra de sus versiones.
    pub async fn switch_addon(&self, id: &str, file: &str, upload: &Upload) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        let record = server.record();
        let old = record.addons.iter().find(|a| a.file == file).context("Ya no está.")?;
        let store = Store { shop: self.shop(), rules: self.rules(&server)?, version: &record.version };
        let (dir, label) = (self.addon_folder(&server)?, format!("Cambiando {}", old.title));
        let _working = self.work(&server, &label);
        let picks = store.switch(old, upload, &record.addons).await?;
        let on = old.waiting || addons::is_on(&dir, &old.file);
        store.download(&picks, &dir, &self.progress(&server, &label)).await?;
        swap(&server, &dir, old, picks, on)?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(())
    }

    /// Busca versiones nuevas de todo lo que no trajo el modpack. Devuelve lo que
    /// cambió.
    pub async fn update_addons(&self, id: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        let record = server.record();
        let own: Vec<&Installed> = record.addons.iter().filter(|a| !record.of_pack(&a.file)).collect();
        ensure!(record.pack.is_none() || !own.is_empty(), "Los mods de un modpack los elige su autor: cambian con el modpack.");
        let mut fresh = vec![];
        let mut result = Ok(());
        for old in own {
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
        let note = |r: &mut Record| r.addons.iter_mut().filter(|a| a.file == file).for_each(|a| a.waiting = false);
        self.change_addon(id, |dir| addons::enable(dir, file, enabled), note)
    }

    /// Va a la papelera: puede ser uno que el usuario trajo a mano y que ya no
    /// se encuentra en ningún sitio.
    pub async fn remove_addon(&self, id: &str, file: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        self.discard(&addons::find(&self.addon_folder(&server)?, file)?).await?;
        server.edit(|r| r.addons.retain(|a| a.file != file))?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(())
    }

    /// Cambia el archivo y lo apunta. Mientras se actualizan no se puede: la lista
    /// nueva se escribiría encima.
    pub(crate) fn change_addon(
        &self,
        id: &str,
        change: impl FnOnce(&Path) -> Result<()>,
        note: impl FnOnce(&mut Record),
    ) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        change(&self.addon_folder(&server)?)?;
        server.edit(note)?;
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

    /// Busca por su contenido la página de los archivos que no puso bonfire: a
    /// Modrinth solo le llegan sus huellas, y los demás se comparan con lo que
    /// otros launchers instalaron en este PC. Devuelve cuántos encontró.
    pub async fn identify(&self, id: &str) -> Result<usize> {
        let server = self.server(id)?;
        let asked = server.record().strangers.clone();
        let known = server.state().addons.clone();
        let files: Vec<Addon> = known.iter().filter(|a| a.record.is_none() && !asked.contains(&a.file)).cloned().collect();
        if files.is_empty() {
            return Ok(0);
        }
        let (dir, names) = (self.addon_folder(&server)?, files.iter().map(|a| a.file.clone()).collect::<Vec<_>>());
        let homes = self.0.places.launchers.clone();
        let look = move || -> Result<_> {
            let print = |name: &String| {
                let raw = std::fs::read(addons::find(&dir, name)?)?;
                Ok((hex(&Sha512::digest(&raw)), hex(&Sha1::digest(&raw))))
            };
            let prints: (Vec<String>, Vec<String>) = names.iter().map(print).collect::<Result<Vec<_>>>()?.into_iter().unzip();
            Ok((prints.0, prints.1, launchers::known(&homes)))
        };
        let (long, short, known) = tokio::task::spawn_blocking(look).await??;
        let answer = self.shop().identify(&long).await;
        let mut found: Vec<Installed> = vec![];
        for (at, file) in files.iter().map(|a| &a.file).enumerate() {
            let there = answer.as_ref().ok().and_then(|a| a.get(&at));
            let there = there.map(|(project, upload)| Installed::new(project, upload, file));
            let here = || known.get(&short[at]).map(|r| Installed { file: file.clone(), ..r.clone() });
            found.extend(there.or_else(here));
        }
        let count = found.len();
        server.edit(|r| {
            for one in found {
                if !r.addons.iter().any(|a| a.file == one.file) {
                    r.addons.push(one);
                }
            }
            // Sin respuesta de internet, los demás se podrán buscar otro día.
            if answer.is_ok() {
                let known = |file: &String| r.addons.iter().any(|a| a.file == *file);
                let unknown: Vec<String> = files.iter().map(|a| a.file.clone()).filter(|f| !known(f)).collect();
                r.strangers.extend(unknown);
            }
        })?;
        self.refresh_addons(&server);
        self.changed(&server);
        answer.map(|_| count)
    }
}

/// Cómo se escribe cada cargador.
fn loader_name(loader: &str) -> &str {
    match loader {
        "forge" => "Forge",
        "neoforge" => "NeoForge",
        "fabric" => "Fabric",
        "quilt" => "Quilt",
        "paper" | "bukkit" => "Paper",
        other => other,
    }
}

/// Pone lo descargado en el lugar de lo que había. `on` se mira antes de
/// descargar: el nuevo puede llamarse igual que uno que el usuario apagó.
fn swap(server: &Server, dir: &Path, old: &Installed, picks: Vec<Pick>, on: bool) -> Result<()> {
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

/// Uno de cada sitio por turnos, sin repetir los que están en varios. Lo que se
/// puede comparar entre sitios, que son las cifras y las fechas, va en su orden.
fn merge(lists: Vec<Vec<Project>>, sort: Sort) -> Vec<Project> {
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
    match sort {
        Sort::Downloads => out.sort_by_key(|p| Reverse(p.downloads)),
        Sort::Updated => out.sort_by_key(|p| Reverse(p.updated)),
        _ => {}
    }
    out
}
