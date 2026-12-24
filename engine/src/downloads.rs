//! What arrives in the Downloads folder. Some pages do not let programs download: the user
//! downloads it with their browser and here it is recognized.

use crate::detect::{self, Found};
use crate::engine::Engine;
use crate::jar::{self, JarInfo};
use crate::packs::OnlyList;
use crate::worlds::{self, World};
use anyhow::{Context, Result, bail};
use i18n::t;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

/// How the names of files a browser is still downloading end.
const HALF: [&str; 4] = ["crdownload", "part", "download", "opdownload"];
/// A half-finished download that nobody has touched for this long is not going to finish.
const STALE: Duration = Duration::from_secs(60 * 60);
/// A mod from another day is probably for something else.
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// How many files are opened, newest first, and how many are shown.
const LOOK: usize = 40;
const SHOWN: usize = 8;

/// Something downloaded that is useful.
#[derive(Clone, PartialEq, Debug)]
pub struct Arrival {
    pub path: PathBuf,
    pub what: Arrived,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Arrived {
    /// With this a server can already be created.
    Server(Box<Found>),
    /// A modpack of the playing kind: the name, and nothing to install.
    OnlyList(String),
    /// A map: a world made by someone else.
    World(Box<World>),
    /// A mod, and the file it would bring up to date if there was already another version.
    Addon(Arc<JarInfo>, Option<String>),
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Arrivals {
    pub list: Vec<Arrival>,
    /// The browser is still downloading something.
    pub busy: bool,
}

/// What was learned about each file, so it is not opened again if it did not change.
pub(crate) type Seen = HashMap<PathBuf, (u64, SystemTime, Option<Arrived>)>;

fn ending(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// What is useful in a folder, from newest to oldest.
fn gather(dir: &Path, ends: &[&str], age: Duration, seen: &Mutex<Seen>, read: &dyn Fn(&Path) -> Option<Arrived>) -> Arrivals {
    let mut out = Arrivals::default();
    let mut files = vec![];
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(info) = entry.metadata().ok().filter(|m| m.is_file()) else { continue };
        let (path, changed) = (entry.path(), info.modified().unwrap_or(SystemTime::UNIX_EPOCH));
        // A changed clock can leave files from the future: they count as from now.
        let old = changed.elapsed().unwrap_or_default();
        let end = ending(&path);
        out.busy |= HALF.contains(&end.as_str()) && old < STALE;
        if ends.contains(&end.as_str()) && info.len() > 0 && old < age {
            files.push((changed, info.len(), path));
        }
    }
    files.sort_by(|a, b| b.cmp(a));
    for (changed, size, path) in files.into_iter().take(LOOK) {
        let same = |(s, c, _): &&(u64, SystemTime, _)| (*s, *c) == (size, changed);
        let known = seen.lock().unwrap().get(&path).filter(same).map(|(_, _, what)| what.clone());
        // Reading a large one takes a while, and meanwhile someone wants to see the rest.
        let what = known.unwrap_or_else(|| read(&path));
        seen.lock().unwrap().insert(path.clone(), (size, changed, what.clone()));
        out.list.extend(what.map(|what| Arrival { path, what }));
    }
    out
}

impl Engine {
    async fn arrived(
        &self,
        ends: &'static [&'static str],
        age: Duration,
        read: impl Fn(&Path) -> Option<Arrived> + Send + 'static,
    ) -> Arrivals {
        let Some(dir) = self.0.places.downloads.clone() else { return Arrivals::default() };
        let engine = self.clone();
        let look = move || {
            // One at a time: two at once would open the same ones.
            let _one = engine.0.gathering.lock();
            gather(&dir, ends, age, &engine.0.arrived, &read)
        };
        tokio::task::spawn_blocking(look).await.unwrap_or_default()
    }

    /// The servers and modpacks in Downloads.
    pub async fn arrivals(&self, game: &str) -> Arrivals {
        self.unzipped(game, |what| !matches!(what, Arrived::World(_))).await
    }

    /// The maps in Downloads.
    pub async fn arrived_worlds(&self, game: &str) -> Arrivals {
        self.unzipped(game, |what| matches!(what, Arrived::World(_))).await
    }

    /// Each file is opened once and it is known what it is, whoever asks.
    async fn unzipped(&self, game: &str, wanted: fn(&Arrived) -> bool) -> Arrivals {
        let Ok(game) = self.game(game).cloned() else { return Arrivals::default() };
        // Only for something new, and once: the disk they are on may be asleep.
        let places = self.0.places.clone();
        let homes = LazyLock::new(move || places.instances());
        let read = move |path: &Path| match detect::inspect(path, &game) {
            Ok(found) => Some(Arrived::Server(found.recognize(&homes).into())),
            Err(e) => match e.downcast_ref::<OnlyList>() {
                Some(list) => Some(Arrived::OnlyList(list.0.clone())),
                None => Some(Arrived::World(worlds::open(path).ok()?.into())),
            },
        };
        let mut out = self.arrived(&["zip", "mrpack"], Duration::MAX, read).await;
        out.list.retain(|one| wanted(&one.what));
        out.list.truncate(SHOWN);
        out
    }

    /// The drawing of a just downloaded mod, by its file name.
    pub fn arrived_picture(&self, file: &str) -> Result<Vec<u8>> {
        let path = self.0.places.downloads.as_ref().context(t!("No folder is being watched."))?.join(file);
        let known = self.0.arrived.lock().unwrap().get(&path).and_then(|(_, _, what)| what.clone());
        let Some(Arrived::Addon(info, _)) = known else { bail!(t!("It's no longer there.")) };
        jar::picture_of(&path, info.icon.as_ref().context(t!("It has no picture."))?)
    }

    /// The just downloaded mods that work for a server and that it does not have.
    pub async fn arrived_addons(&self, id: &str) -> Arrivals {
        let Ok(server) = self.server(id) else { return Arrivals::default() };
        let Ok(loaders) = self.loaders_of(&server.record()) else { return Arrivals::default() };
        let read = |path: &Path| jar::read(path).ok().map(|info| Arrived::Addon(info.into(), None));
        let mut out = self.arrived(&["jar"], FRESH, read).await;
        let here = server.state().addons.clone();
        let mut seen: Vec<Arc<JarInfo>> = vec![];
        out.list.retain_mut(|one| {
            let Arrived::Addon(info, old) = &mut one.what else { return false };
            let name = one.path.file_name().unwrap_or_default().to_string_lossy();
            let same = here.iter().find(|a| a.info.same(info));
            let useful = !info.loaders.is_empty() && info.fits(&loaders);
            // For each one the last thing downloaded counts, even if already installed: otherwise,
            // going back to an older one would be offered.
            if !useful || seen.iter().any(|s| s.same(info)) {
                return false;
            }
            seen.push(info.clone());
            *old = same.map(|a| a.file.clone());
            !here.iter().any(|a| a.file == name) && same.is_none_or(|a| a.info.version != info.version)
        });
        out.list.truncate(SHOWN);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::{put, temp};
    use std::cell::Cell;

    #[test]
    fn looks_at_downloads_only_once() {
        let (dir, seen, reads) = (temp("descargas"), Mutex::new(Seen::new()), Cell::new(0));
        let read = |path: &Path| {
            reads.set(reads.get() + 1);
            let name = path.file_stem()?.to_string_lossy().into_owned();
            (name != "photos").then_some(Arrived::OnlyList(name))
        };
        let look = |ends: &[&str], age| {
            let found = gather(&dir, ends, age, &seen, &read);
            let names = |a: &Arrival| a.path.file_name().unwrap().to_string_lossy().into_owned();
            (found.list.iter().map(names).collect::<Vec<_>>(), found.busy)
        };
        let at = |file: &str, hours: u64| {
            put(&dir, file, "123");
            let file = std::fs::File::options().write(true).open(dir.join(file)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(hours * 3600)).unwrap();
        };
        at("old.zip", 90);
        at("photos.zip", 2);
        at("new.ZIP", 1);
        at("mod.jar", 1);
        put(&dir, "empty.zip", "");
        put(&dir, "inside/another.zip", "123");
        assert_eq!(look(&["zip"], Duration::MAX), (vec!["new.ZIP".into(), "old.zip".into()], false));
        assert_eq!(look(&["zip"], FRESH).0, ["new.ZIP"]);
        assert_eq!(reads.get(), 3, "what did not change is not opened again");
        at("new.ZIP", 3);
        at("pack.zip.crdownload", 0);
        assert_eq!(look(&["zip", "jar"], FRESH), (vec!["mod.jar".into(), "new.ZIP".into()], true));
        assert_eq!(reads.get(), 5);
        // One that nobody has touched for hours is not going to finish.
        at("pack.zip.crdownload", 5);
        assert!(!look(&["zip"], FRESH).1);
        assert_eq!(gather(&dir.join("does not exist"), &["zip"], FRESH, &seen, &read), Arrivals::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
