//! Plugins and mods: the files in the folder and what is known about each one.

use crate::files::{same_name, slug};
use crate::http::{Download, Progress};
use crate::jar::{self, JarInfo};
use crate::profile::Addons;
use crate::providers::{Project, Provider, Shop, Upload, best};
use anyhow::{Context, Result, ensure};
use chrono::NaiveDateTime;
use i18n::t;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// What bonfire remembers about a file whose page it knows.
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
    /// The published version that this file is.
    pub upload: String,
    pub version: String,
    pub date: Option<NaiveDateTime>,
    pub file: String,
    /// Installed by another one that needs it.
    pub dependency: bool,
    /// Friends have to install it too.
    pub friends: bool,
    /// bonfire turned it off because it did not find it for this Minecraft.
    pub waiting: bool,
    /// Only works on the player's PC.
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

    /// Just enough to look it up again on its site.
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

    /// The same project, even if it comes from another site.
    pub fn is(&self, project: &Project) -> bool {
        let same = |a: &str, b: &str| !a.is_empty() && a.eq_ignore_ascii_case(b);
        self.provider == project.provider && self.project == project.id
            || same(&self.slug, &project.slug)
            || same(&self.title, &project.title)
    }
}

/// What needs to be downloaded to add something.
#[derive(Debug, Clone)]
pub struct Pick {
    pub record: Installed,
    download: Download,
}

/// Picks versions for a specific server.
pub struct Store<'a> {
    pub shop: Shop<'a>,
    pub rules: &'a Addons,
    pub version: &'a str,
}

impl Store<'_> {
    /// `upload` is the version the user asked for; without it, the best one. `None` if there is
    /// nothing for this Minecraft.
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
            t!("The author of {title} only lets people download it from its page. Download it there and add it with “From a file”.")
        })?;
        ensure!(safe_name(&download.name), t!("{title} comes with a file name that is not safe."));
        let record = Installed { dependency, ..Installed::new(project, &upload, &download.name) };
        Ok(Some((Pick { record, download }, upload.needs)))
    }

    fn missing(&self, title: &str) -> String {
        t!("{title} has no version for Minecraft {version} yet.", version = self.version)
    }

    /// What was asked for and everything it needs that is not yet in `have`.
    pub async fn resolve(&self, project: &Project, upload: Option<&Upload>, have: &[Installed]) -> Result<Vec<Pick>> {
        let found = self.pick(project, upload, false).await?;
        let (first, needs) = found.with_context(|| self.missing(&project.title))?;
        self.complete(first, needs, have).await
    }

    /// What to download to bring it up to date, with any new things it needs: nothing if it already
    /// is. `None` if it does not exist for this Minecraft.
    pub async fn update(&self, old: &Installed, have: &[Installed]) -> Result<Option<Vec<Pick>>> {
        let Some((first, needs)) = self.pick(&old.project(), None, old.dependency).await? else { return Ok(None) };
        // Those from 0.1 did not remember which one it was, only what it was called.
        let same = if old.upload.is_empty() { first.record.version == old.version } else { first.record.upload == old.upload };
        if same {
            return Ok(Some(vec![]));
        }
        self.complete(first, needs, have).await.map(Some)
    }

    /// What to download to swap it for the version the user asks for.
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
            ensure!(picks.len() < 30, t!("{title} needs too many things.", title = picks[0].record.title));
            let project = self.shop.project(site, &id).await?;
            // It may already be there, downloaded from elsewhere.
            if have.iter().any(|i| i.is(&project)) {
                continue;
            }
            let (pick, more) = self.pick(&project, None, true).await?.with_context(|| self.missing(&project.title))?;
            picks.push(pick);
            pending.extend(more);
        }
        Ok(picks)
    }

    /// Puts each file in place once all of them have arrived: either it all goes in or nothing
    /// does.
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
/// How other programs turn them off.
const OFF_TOO: &str = ".disabled";

/// A file in the folder, whether bonfire or the user put it there.
#[derive(Clone, Debug, PartialEq)]
pub struct Addon {
    /// Without the `.apagado` at the end.
    pub file: String,
    pub enabled: bool,
    pub size: u64,
    pub changed: Option<SystemTime>,
    /// What its page says, if it was found.
    pub record: Option<Installed>,
    /// What it says about itself inside.
    pub info: Arc<JarInfo>,
}

impl Addon {
    /// It is in use and whoever joins has to install it too. Without its page this is assumed,
    /// unless it says otherwise: asking for one too many is less annoying than leaving out one
    /// without which nobody can join.
    pub fn for_friends(&self) -> bool {
        self.enabled && self.record.as_ref().map_or_else(|| self.info.for_players(), |r| r.friends)
    }

    /// What other mods call it. Updating it changes the file, but not this. For one that does not
    /// say, the file.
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

    /// When it came out, according to its page or to itself.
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

/// Those in use, by the name others know them by.
pub(crate) fn keys(all: &[Addon]) -> BTreeSet<String> {
    all.iter().filter(|a| a.enabled).flat_map(Addon::keys).cloned().collect()
}

/// A file's name without the off mark.
pub fn bare(name: &str) -> &str {
    name.strip_suffix(OFF).or(name.strip_suffix(OFF_TOO)).unwrap_or(name)
}

/// What is in the folder. `before` is the previous list: what did not change is not opened again,
/// which shows with two hundred mods.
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
    // The same file both on and off counts only once.
    all.dedup_by(|a, b| {
        a.file == b.file && {
            b.enabled |= a.enabled;
            true
        }
    });
    all
}

/// The ones that are on that only work on the player's PC, and with which a server may not open:
/// those that say so inside, those in `told` and those that do not work without one of those.
pub fn only_for_players(all: &[Addon], loaders: &[String], told: &dyn Fn(&str) -> bool) -> Vec<String> {
    let on: Vec<&Addon> = all.iter().filter(|a| a.enabled).collect();
    let mut out: Vec<bool> = on.iter().map(|a| a.info.client_only || told(&a.file)).collect();
    loop {
        let has = |id: &str, off: bool| on.iter().zip(&out).any(|(a, o)| *o == off && a.info.has(id));
        // What nobody brings says nothing: it may really be optional.
        let left = |a: &Addon| a.info.needs_on(loaders).any(|id| !has(id, false) && has(id, true));
        let more: Vec<usize> = (0..on.len()).filter(|i| !out[*i] && left(on[*i])).collect();
        if more.is_empty() {
            break;
        }
        more.into_iter().for_each(|i| out[i] = true);
    }
    on.iter().zip(out).filter(|(_, out)| *out).map(|(a, _)| a.file.clone()).collect()
}

/// What the ones that are on ask for and none brings: the internal name of what is missing and who
/// asks for it.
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
    ensure!(safe_name(file), t!("That file doesn't exist."));
    let ways = ["", OFF, OFF_TOO].map(|end| dir.join(format!("{file}{end}")));
    ways.into_iter().find(|p| p.exists()).with_context(|| t!("{file} is no longer there."))
}

pub fn is_on(dir: &Path, file: &str) -> bool {
    dir.join(file).exists()
}

/// Removes the old file once the new one is there, which may have the same name.
pub fn replace(dir: &Path, old: &str, new: &str) -> Result<()> {
    for end in [OFF, OFF_TOO] {
        let off = dir.join(format!("{old}{end}"));
        if off.exists() {
            return std::fs::remove_file(off).with_context(|| t!("Couldn't remove {old}"));
        }
    }
    // To Windows, one that only changes its capitals is the one just put there.
    let same = old == new || cfg!(windows) && same_name(old, new);
    if same { Ok(()) } else { remove(dir, old) }
}

pub fn enable(dir: &Path, file: &str, enabled: bool) -> Result<()> {
    let from = find(dir, file)?;
    let to = dir.join(if enabled { file.to_string() } else { format!("{file}{OFF}") });
    std::fs::rename(from, to).with_context(|| t!("Couldn't change {file}"))
}

pub fn remove(dir: &Path, file: &str) -> Result<()> {
    std::fs::remove_file(find(dir, file)?).with_context(|| t!("Couldn't remove {file}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::{put, temp, zip};

    #[test]
    fn turned_off_without_being_deleted() {
        let dir = temp("mods");
        put(&dir, "chunky.jar", "x");
        put(&dir, "config.yml", "x");
        put(&dir, "old.jar.disabled", "x");
        let state = |dir: &Path| list(dir, &[], &[]).iter().map(|a| (a.file.clone(), a.enabled)).collect::<Vec<_>>();
        enable(&dir, "chunky.jar", false).unwrap();
        assert_eq!(state(&dir), [("chunky.jar".into(), false), ("old.jar".into(), false)]);
        enable(&dir, "chunky.jar", true).unwrap();
        enable(&dir, "old.jar", true).unwrap();
        assert_eq!(state(&dir), [("chunky.jar".into(), true), ("old.jar".into(), true)]);
        assert!(remove(&dir, "../chunky.jar").is_err());
        remove(&dir, "chunky.jar").unwrap();
        remove(&dir, "old.jar").unwrap();
        assert_eq!(state(&dir), []);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_new_file_takes_the_place_of_the_old_one() {
        let after = |was: &str, old: &str, new: &str| {
            let dir = temp("replace");
            put(&dir, was, "old");
            // Just as it arrives.
            put(&dir, "download", "new");
            std::fs::rename(dir.join("download"), dir.join(new)).unwrap();
            replace(&dir, old, new).unwrap();
            let left = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap());
            let left: Vec<_> = left.map(|e| (e.file_name().into_string().unwrap(), std::fs::read(e.path()).unwrap())).collect();
            std::fs::remove_dir_all(&dir).unwrap();
            left
        };
        let only = |file: &str| vec![(file.to_string(), b"new".to_vec())];
        assert_eq!(after("a-1.jar", "a-1.jar", "a-2.jar"), only("a-2.jar"));
        assert_eq!(after("a.jar", "a.jar", "a.jar"), only("a.jar"));
        // On Windows they are the same file, and on Linux two.
        assert_eq!(after("Chunky.jar", "Chunky.jar", "chunky.jar"), only("chunky.jar"));
        for off in ["Chunky.jar.apagado", "Chunky.jar.disabled"] {
            assert_eq!(after(off, "Chunky.jar", "chunky.jar"), only("chunky.jar"));
        }
    }

    #[test]
    fn the_real_name_comes_from_the_page_or_the_file() {
        let dir = temp("names");
        let toml = "[[mods]]\nmodId=\"tacz\"\ndisplayName=\"Timeless and Classics Zero\"\nversion=\"1.1.4\"\n";
        put(&dir, "tacz-1.20.1-1.1.4.jar", zip(&[("META-INF/mods.toml", toml.as_bytes())]));
        put(&dir, "odd.jar", "it is not a zip");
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
            [("Just Enough Items (JEI)", Some("15.2")), ("odd", None), ("Timeless and Classics Zero", Some("1.1.4"))]
        );
        // The second time, what did not change is not opened.
        let again = list(&dir, &[], &all);
        assert!(again.iter().all(|a| all.iter().any(|b| Arc::ptr_eq(&a.info, &b.info))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sets_aside_the_ones_that_are_only_for_playing() {
        let dir = temp("play");
        let card = |id: &str, needs: &str, top: &str| {
            let toml = format!("{top}\n[[mods]]\nmodId=\"{id}\"\n");
            let needs = needs.split_whitespace().map(|n| format!("[[dependencies.{id}]]\nmodId=\"{n}\"\nmandatory=true\n"));
            zip(&[("META-INF/mods.toml", (toml + &needs.collect::<String>()).as_bytes())])
        };
        put(&dir, "shadows.jar", card("shadows", "", "clientSideOnly=true"));
        put(&dir, "tweak.jar", card("tweak", "shadows", ""));
        put(&dir, "of-the-tweak.jar", card("ofthetweak", "tweak library", ""));
        put(&dir, "library.jar", card("library", "", ""));
        put(&dir, "zombies.jar", card("zombies", "library nobody", ""));
        put(&dir, "menu.jar", card("menu", "", ""));
        let (all, forge) = (list(&dir, &[], &[]), ["forge".to_string()]);
        let off = only_for_players(&all, &forge, &|file| file == "menu.jar");
        assert_eq!(off, ["menu.jar", "of-the-tweak.jar", "shadows.jar", "tweak.jar"]);
        off.iter().for_each(|file| enable(&dir, file, false).unwrap());
        let all = list(&dir, &[], &[]);
        assert!(only_for_players(&all, &forge, &|_| false).is_empty());
        assert_eq!(lacking(&all, &forge), [("nobody".to_string(), vec!["zombies"])]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn odd_names_do_not_escape_the_folder() {
        assert!(safe_name("fabric-api-0.140.0+1.21.11.jar"));
        for bad in ["../x.jar", "a/b.jar", "a\\b.jar", "C:x.jar", "x.exe", ".jar", ""] {
            assert!(!safe_name(bad), "{bad}");
        }
    }
}
