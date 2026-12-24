//! A server's mods and plugins: searching for them, adding them, removing them and naming the ones
//! already there.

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
use i18n::{t, tr};
use sha1::Sha1;
use sha2::{Digest, Sha512};
use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What each site answered in a search.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    pub found: Vec<Project>,
    /// There may be more on the next page.
    pub more: bool,
    /// The sites that did not answer, and why.
    pub failed: Vec<(Provider, String)>,
}

impl Engine {
    pub(crate) fn shop(&self) -> Shop<'_> {
        Shop { http: &self.0.sources.http, at: &self.0.sources.at }
    }

    // ── Search ──────────────────────────────────────────────────────

    fn rules<'a>(&'a self, server: &Server) -> Result<&'a Addons> {
        let Kind { addons, name, .. } = self.kind(&server.record())?;
        addons.as_ref().with_context(|| t!("The {name} server doesn't take add-ons."))
    }

    pub(crate) fn addon_folder(&self, server: &Server) -> Result<PathBuf> {
        Ok(server.files().join(&self.rules(server)?.folder))
    }

    /// The loaders whose mods it can open, just as they say it inside.
    pub(crate) fn loaders_of(&self, record: &Record) -> Result<Vec<String>> {
        let kind = self.kind(record)?;
        let mut out = kind.addons.as_ref().map(|a| a.loaders.clone()).unwrap_or_default();
        // Up to 1.20.4, NeoForge ones carried Forge's card.
        if kind.source == Source::NeoForge && Version::parse(&record.version) < Version::parse("1.20.5") {
            out.push("forge".into());
        }
        Ok(out)
    }

    /// The CurseForge page with what works for this server, to open it in the browser.
    pub fn curseforge(&self, id: &str, text: &str, sort: Sort) -> Option<String> {
        let server = self.server(id).ok()?;
        providers::curseforge_addons(self.rules(&server).ok()?, &server.record().version, text, sort)
    }

    /// Where what belongs to this server can be searched without leaving here.
    pub fn sites(&self, id: &str) -> Vec<Provider> {
        self.server(id).and_then(|s| Ok(Shop::sites(self.rules(&s)?))).unwrap_or_default()
    }

    /// Searches the requested sites at once and merges what they answer.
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

    /// Modpacks that bonfire knows how to set up.
    pub async fn search_packs(&self, game: &str, site: Provider, query: Query<'_>) -> Result<Vec<Project>> {
        self.shop().search_packs(site, &packs::loaders(self.game(game)?), query).await
    }

    pub async fn pack_uploads(&self, project: &Project) -> Result<Vec<Upload>> {
        let all = self.shop().pack_uploads(project.provider, &project.id).await?;
        ensure!(!all.is_empty(), t!("{title} has no published version yet.", title = project.title));
        Ok(all)
    }

    /// What its page says.
    pub async fn detail(&self, project: &Project) -> Result<Detail> {
        self.shop().detail(project).await
    }

    /// The versions of a mod that work for this server.
    pub async fn uploads(&self, id: &str, project: &Project) -> Result<Vec<Upload>> {
        let server = self.server(id)?;
        let (rules, version) = (self.rules(&server)?, server.record().version.clone());
        self.shop().uploads(project.provider, &project.id, rules, &version).await
    }

    /// The picture a file carries inside.
    pub fn addon_picture(&self, id: &str, file: &str) -> Result<Vec<u8>> {
        let server = self.server(id)?;
        let known = server.state().addons.clone();
        let addon = known.iter().find(|a| a.file == file).context(t!("It's no longer there."))?;
        let icon = addon.info.icon.as_ref().context(t!("It has no picture."))?;
        jar::picture_of(&addons::find(&self.addon_folder(&server)?, file)?, icon)
    }

    // ── Adding and removing ─────────────────────────────────────────

    /// Installs it with everything it needs. Returns how many more things came in.
    pub async fn add_addon(&self, id: &str, project: &Project, upload: Option<&Upload>) -> Result<usize> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        let record = server.record();
        let store = Store { shop: self.shop(), rules: self.rules(&server)?, version: &record.version };
        ensure!(!record.addons.iter().any(|a| a.is(project)), t!("{title} is already installed.", title = project.title));
        let _working = self.work(&server, &t!("Installing {title}", title = project.title));
        let picks = store.resolve(project, upload, &record.addons).await?;
        let dir = self.addon_folder(&server)?;
        let progress = self.progress(&server, &t!("Installing {title}", title = project.title));
        store.download(&picks, &dir, &progress).await?;
        server.edit(|r| r.addons.extend(picks.iter().map(|p| p.record.clone())))?;
        self.refresh_addons(&server);
        Ok(picks.len() - 1)
    }

    /// Copies a file the user downloaded. If there was already another version of the same thing,
    /// it takes its place.
    pub async fn add_addon_file(&self, id: &str, path: &Path) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        ensure!(addons::safe_name(&name), t!("Choose a .jar file."));
        let dir = self.addon_folder(&server)?;
        ensure!(addons::find(&dir, &name).is_err(), t!("{name} is already in the folder."));
        let info = jar::read(path).context(t!("That file is not a mod, or it is damaged."))?;
        let (kind, loaders) = (self.kind(&server.record())?, self.loaders_of(&server.record())?);
        // With a server with its own program, what it accepts is not known.
        ensure!(
            info.fits(&loaders) || kind.source == Source::Own,
            t!(
                "{name} is for {loaders}, and this server uses {own}.",
                name = info.name.as_deref().unwrap_or(&name),
                loaders = info.loaders.iter().map(|l| loader_name(l)).collect::<Vec<_>>().join("/"),
                own = kind.name
            )
        );
        let old = server.state().addons.iter().find(|a| a.info.same(&info)).cloned();
        ensure!(old.is_none() || !server.state().phase.alive(), tr(IN_USE));
        std::fs::create_dir_all(&dir)?;
        tokio::fs::copy(path, dir.join(&name)).await.context(t!("Couldn't copy the file"))?;
        if let Some(old) = old {
            addons::remove(&dir, &old.file)?;
            addons::enable(&dir, &name, old.enabled || old.record.is_some_and(|r| r.waiting))?;
            server.edit(|r| r.addons.retain(|a| a.file != old.file))?;
        }
        self.name_addons(&server).await;
        self.changed(&server);
        Ok(())
    }

    /// What its mods ask for and none brings: the internal name of what is missing and who asks for
    /// it.
    pub fn lacking(&self, id: &str) -> Vec<(String, Vec<String>)> {
        let Ok(server) = self.server(id) else { return vec![] };
        let (Ok(loaders), addons) = (self.loaders_of(&server.record()), server.state().addons.clone()) else { return vec![] };
        let own = |(id, who): (String, Vec<&str>)| (id, who.into_iter().map(String::from).collect());
        addons::lacking(&addons, &loaders).into_iter().map(own).collect()
    }

    /// Brings something added up to date and says whether it changed. `None` if it does not exist
    /// for this server's Minecraft or has to be downloaded by hand.
    pub(crate) async fn renew(&self, server: &Arc<Server>, old: &Installed) -> Result<Option<bool>> {
        if !old.provider.inside() {
            return Ok(None);
        }
        let record = server.record();
        let store = Store { shop: self.shop(), rules: self.rules(server)?, version: &record.version };
        let dir = self.addon_folder(server)?;
        let label = t!("Updating {title}", title = old.title);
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

    /// Swaps something added for another of its versions.
    pub async fn switch_addon(&self, id: &str, file: &str, upload: &Upload) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), tr(IN_USE));
        let record = server.record();
        let old = record.addons.iter().find(|a| a.file == file).context(t!("It's no longer there."))?;
        let store = Store { shop: self.shop(), rules: self.rules(&server)?, version: &record.version };
        let (dir, label) = (self.addon_folder(&server)?, t!("Changing {title}", title = old.title));
        let _working = self.work(&server, &label);
        let picks = store.switch(old, upload, &record.addons).await?;
        let on = old.waiting || addons::is_on(&dir, &old.file);
        store.download(&picks, &dir, &self.progress(&server, &label)).await?;
        swap(&server, &dir, old, picks, on)?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(())
    }

    /// Looks for new versions of everything the modpack did not bring. Returns what changed.
    pub async fn update_addons(&self, id: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), tr(IN_USE));
        let record = server.record();
        let own: Vec<&Installed> = record.addons.iter().filter(|a| !record.of_pack(&a.file)).collect();
        ensure!(
            record.pack.is_none() || !own.is_empty(),
            t!("The mods of a modpack are chosen by its author: they change with the modpack.")
        );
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

    /// It goes to the recycle bin: it may be one the user brought by hand that can no longer be
    /// found anywhere.
    pub async fn remove_addon(&self, id: &str, file: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), tr(IN_USE));
        self.discard(&addons::find(&self.addon_folder(&server)?, file)?).await?;
        server.edit(|r| r.addons.retain(|a| a.file != file))?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(())
    }

    /// Swaps the file and records it. Not possible while they are updating: the new list would
    /// overwrite it.
    pub(crate) fn change_addon(
        &self,
        id: &str,
        change: impl FnOnce(&Path) -> Result<()>,
        note: impl FnOnce(&mut Record),
    ) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), tr(IN_USE));
        change(&self.addon_folder(&server)?)?;
        server.edit(note)?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(())
    }

    // ── Naming them ─────────────────────────────────────────────────

    /// How many files there are whose page is not yet known.
    pub fn unnamed(&self, id: &str) -> usize {
        let Ok(server) = self.server(id) else { return 0 };
        let asked = server.record().strangers.clone();
        server.state().addons.iter().filter(|a| a.record.is_none() && !asked.contains(&a.file)).count()
    }

    /// Looks up by content the page of the files bonfire did not add: only their fingerprints reach
    /// Modrinth, and the rest are compared with what other launchers installed on this PC. Returns
    /// how many it found.
    pub async fn identify(&self, id: &str) -> Result<usize> {
        let server = self.server(id)?;
        let asked = server.record().strangers.clone();
        let known = server.state().addons.clone();
        let files: Vec<Addon> = known.iter().filter(|a| a.record.is_none() && !asked.contains(&a.file)).cloned().collect();
        if files.is_empty() {
            return Ok(0);
        }
        let (dir, names) = (self.addon_folder(&server)?, files.iter().map(|a| a.file.clone()).collect::<Vec<_>>());
        let places = self.0.places.clone();
        let look = move || -> Result<_> {
            let print = |name: &String| {
                let raw = std::fs::read(addons::find(&dir, name)?)?;
                Ok((hex(&Sha512::digest(&raw)), hex(&Sha1::digest(&raw))))
            };
            let prints: (Vec<String>, Vec<String>) = names.iter().map(print).collect::<Result<Vec<_>>>()?.into_iter().unzip();
            Ok((prints.0, prints.1, launchers::known(&places.instances())))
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
            // Without an answer from the internet, the rest can be looked up another day.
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

/// How each loader is written.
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

/// Puts what was downloaded in the place of what there was. `on` is checked before downloading: the
/// new one may have the same name as one the user turned off.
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

/// Asks all the sites at once and returns what each one says.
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

/// One from each site in turns, without repeating those on several. What can be compared across
/// sites, which is figures and dates, goes in its own order.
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
