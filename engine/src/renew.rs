//! Changing a modpack's version without losing the world. The new one is prepared in a separate
//! folder and what was there waits a few days in another, in case something goes wrong and it has
//! to go back.

use crate::addons::{self, Addon, Installed};
use crate::backup;
use crate::detect::Found;
use crate::engine::Engine;
use crate::files::{self, discard, relocate, same_name};
use crate::launchers;
use crate::profile::{Profile, Source};
use crate::properties::{self, WORLD};
use crate::providers::Upload;
use crate::server::{Before, PackInfo, Record, Server, What};
use crate::setup::{is_world, strangers};
use crate::version::Version;
use anyhow::{Context, Result, anyhow, ensure};
use chrono::{Local, NaiveDateTime};
use i18n::{mark, t, tr};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The days the previous version is kept.
pub const UNDO_DAYS: i64 = 7;
/// The mods folder of a server with a modpack.
const MODS: &str = "mods";
/// The folders only the modpack's author writes. They are swapped whole: if two versions got mixed,
/// there would be commands left for mods that are gone.
const WHOLE: [&str; 4] = [MODS, "kubejs", "scripts", "defaultconfigs"];
/// Some servers are opened with this file, and the new one has the same name.
const PROGRAM: &str = "server.jar";
const TRAIL: &str = "volver.json";

/// What it takes to go back, next to the files from then.
#[derive(Serialize, Deserialize)]
struct Trail {
    record: Record,
    /// The files that were not there, and that are left over on going back.
    added: Vec<String>,
}

/// Where the other version comes from.
#[derive(Clone, PartialEq, Debug)]
pub enum PackFrom {
    /// One of the published ones.
    Upload(Upload),
    /// A server pack, a downloaded modpack or another launcher's instance.
    File(PathBuf),
}

/// The mods that changed, by name.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct PackChange {
    /// Empty if the file did not say.
    pub version: String,
    pub updated: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// The user added them, and they are still there.
    pub kept: Vec<String>,
    /// Minecraft changed, so the user's own were turned off.
    pub waiting: bool,
}

/// What to do with the previous mods.
#[derive(PartialEq, Debug, Default)]
struct Plan {
    change: PackChange,
    /// The files carried over to the new version.
    keep: Vec<String>,
    /// The ones the user had turned off.
    off: Vec<String>,
    /// How many of the previous ones are still there.
    shared: usize,
}

/// `from_pack` are the ones that came with the modpack: the rest stay.
fn compare(old: &[Addon], new: &[Addon], from_pack: &BTreeSet<String>) -> Plan {
    let twin = |one: &Addon, all: &[Addon]| all.iter().position(|a| a.file == one.file || a.info.same(&one.info));
    let mut plan = Plan::default();
    for one in old {
        let title = one.title().to_string();
        let Some(next) = twin(one, new).map(|at| &new[at]) else {
            if !from_pack.contains(&one.file) {
                plan.change.kept.push(title);
                plan.keep.push(one.file.clone());
            } else if one.enabled {
                // If it was off, nothing changes for the server.
                plan.change.removed.push(title);
            }
            continue;
        };
        plan.shared += 1;
        if (&next.file, next.size) != (&one.file, one.size) {
            plan.change.updated.push(title);
        }
        // The ones bonfire turned off are decided again by the new version, unless they are still
        // only for playing: turned on, they might stop it from opening.
        let useless = |a: &Addon| a.record.as_ref().is_some_and(|r| r.for_players);
        let waiting = one.record.as_ref().is_some_and(|r| r.waiting);
        let ours = one.info.client_only || waiting || useless(one) && !useless(next);
        if next.enabled && !one.enabled && !ours {
            plan.off.push(next.file.clone());
        }
    }
    let added = new.iter().filter(|a| a.enabled && twin(a, old).is_none());
    plan.change.added = added.map(|a| a.title().to_string()).collect();
    plan
}

/// The words in a text that look like a version: `3.4` or `v3.4b`.
fn versions(text: &str) -> impl Iterator<Item = &str> {
    let looks = |word: &&str| {
        let number = word.trim_start_matches(['v', 'V']);
        number.starts_with(|c: char| c.is_ascii_digit())
            && number.contains('.')
            && number.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
    };
    text.split(|c: char| c.is_whitespace() || "-_+()[]".contains(c)).filter(looks)
}

/// The version a file name states, which is not Minecraft's: `Cursed Walking - 1.20.1 - v3.4 Server
/// Pack.zip`.
pub(crate) fn version_in(path: &Path, game: &str) -> Option<String> {
    let name = path.file_stem()?.to_string_lossy().into_owned();
    versions(&name).find(|v| v.trim_start_matches(['v', 'V']) != game).map(String::from)
}

/// Which of two versions of a modpack is newer, if their numbers say so. "v3.3" and "3.3 (patch)"
/// count as the same.
pub fn pack_order(one: &str, other: &str) -> Option<Ordering> {
    let numbers = |text: &str| -> Option<Vec<u32>> {
        let word = versions(text).next()?.trim_start_matches(['v', 'V']);
        let mut all: Vec<u32> = word.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        while all.last() == Some(&0) {
            all.pop();
        }
        Some(all)
    };
    if one == other {
        return Some(Ordering::Equal);
    }
    Some(numbers(one)?.cmp(&numbers(other)?))
}

/// What is already prepared and this server is going to use. Worlds do not go through, nor do loose
/// files that are already there: those are its settings. Neither do the lists of who joins and who
/// is in charge, even if there are none.
fn useful(fresh: &Path, root: &Path, left: &[String], worlds: &[String]) -> Result<Vec<String>> {
    let mut files = backup::contents(fresh, left)?;
    files.retain(|file| {
        let whole = file.split_once('/').is_some_and(|(folder, _)| WHOLE.contains(&folder));
        !whole && !worlds.iter().any(|w| is_world(file, w)) && (file.contains('/') || !root.join(file).exists())
    });
    Ok(files)
}

/// Puts the contents of `fresh` in `root` and leaves in `old` what was in their place.
fn exchange(fresh: &Path, root: &Path, old: &Path, files: &[String]) -> Result<()> {
    for folder in WHOLE.iter().filter(|f| fresh.join(f).is_dir()) {
        let (here, aside) = (root.join(folder), old.join(folder));
        match here.exists() {
            true => relocate(&here, &aside)?,
            // Empty means there was none: on going back, the current one goes.
            false => std::fs::create_dir_all(&aside)?,
        }
        relocate(&fresh.join(folder), &here)?;
    }
    for file in files {
        let to = root.join(file);
        if to.exists() {
            relocate(&to, &old.join(file))?;
        }
        relocate(&fresh.join(file), &to)?;
    }
    Ok(())
}

/// The opposite. If it is cut off halfway, it can be repeated.
fn put_back(server: &Server, trail: Trail) -> Result<()> {
    let (old, root) = (server.old(), server.files());
    for folder in WHOLE.iter().filter(|f| old.join(f).is_dir()) {
        // It is set aside whole: deleting it here, a file in use would leave it half done.
        let (here, gone) = (root.join(folder), server.stage().join(folder));
        discard(&gone)?;
        if here.exists() {
            relocate(&here, &gone)?;
        }
        relocate(&old.join(folder), &here)?;
    }
    for file in &trail.added {
        let _ = std::fs::remove_file(root.join(file));
    }
    for file in backup::contents(&old, &[TRAIL.into()])? {
        relocate(&old.join(&file), &root.join(&file))?;
    }
    let was = trail.record;
    // The name, the friends and the settings are the current ones.
    server.edit(|r| {
        if r.era != was.era {
            r.turn(Some(was.era));
        }
        (r.kind, r.version, r.loader, r.build) = (was.kind, was.version, was.loader, was.build);
        (r.pack, r.from_pack, r.loose) = (was.pack, was.from_pack, was.loose);
        (r.addons, r.strangers) = (was.addons, was.strangers);
        (r.advanced.start, r.before) = (was.advanced.start, None);
    })?;
    forget_trail(server)?;
    // If they cannot be deleted, they only take up space.
    let _ = (discard(&old), discard(&server.stage()));
    Ok(())
}

/// While it exists, something was left half done or it is possible to go back. That is why it is
/// the first thing deleted.
fn forget_trail(server: &Server) -> Result<()> {
    match std::fs::remove_file(server.old().join(TRAIL)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e).context(t!("Couldn't forget the previous version")),
        _ => Ok(()),
    }
}

/// The previous version is no longer needed.
fn forget(server: &Server) -> Result<()> {
    forget_trail(server)?;
    server.edit(|r| r.before = None)?;
    discard(&server.old())
}

/// A change that did not reach the end is undone, and a return is finished. Says whether it had to
/// do anything.
fn recover(server: &Server) -> Result<bool> {
    let _ = discard(&server.stage());
    if server.record().before.is_some() {
        return Ok(false);
    }
    if let Some(trail) = files::read_json(&server.old().join(TRAIL))? {
        put_back(server, trail)?;
        return Ok(true);
    }
    // If it cannot be deleted, it only takes up space.
    let _ = discard(&server.old());
    Ok(false)
}

/// Fixes what was cut off halfway, even by a power cut. Without this it cannot be turned on: the
/// world would open with another version's mods. Says whether it had to do anything.
pub(crate) fn settle(server: &Server, game: &Profile) -> Result<bool> {
    let restored = backup::recover(&server.files()).context(t!("A backup was left half restored"))?;
    let back = server.record().before.as_ref().is_some_and(|b| b.back);
    if restored {
        accept_world(server, game, if back { arrive } else { |_| () })?;
    } else if back {
        server.edit(stay)?;
    }
    Ok(recover(server).context(t!("The modpack was left half changed"))? || restored)
}

/// The world of the previous version is already there: all that is left is to carry on to it.
fn arrive(record: &mut Record) {
    record.before = None;
}

/// It did not get to change anything, so it can be requested again.
fn stay(record: &mut Record) {
    if let Some(before) = &mut record.before {
        before.back = false;
    }
}

/// Which folder the world is in, according to the game's file. `None` if there is no file.
pub(crate) fn world_in(root: &Path, game: &Profile) -> Result<Option<String>> {
    let Some(rules) = &game.properties else { return Ok(None) };
    let Some(raw) = files::read(&root.join(&rules.file))? else { return Ok(None) };
    let world = properties::world(&properties::read(&files::text(&raw)));
    // Neither backups nor version changes would touch it.
    world.map(Some).map_err(|out| {
        anyhow!(
            t!("{file} says that the world is in “{out}”, and that is not a folder of this server. Copy it inside and set {key} to just the name of its folder.", file = rules.file, key = WORLD)
        )
    })
}

/// Writes in the game's file which folder the world is in. What it said may only hold where it was
/// before.
pub(crate) fn name_world(server: &Server, game: &Profile) -> Result<()> {
    let Some(rules) = &game.properties else { return Ok(()) };
    let bukkit = server.files().join(properties::BUKKIT);
    if let Some(yml) = files::read(&bukkit)?.map(|raw| files::text(&raw)).filter(|yml| properties::container(yml).is_some()) {
        files::save(&bukkit, properties::contained(&yml).as_bytes())?;
    }
    let (path, world) = (server.files().join(&rules.file), server.record().world.clone());
    let Some(raw) = files::read(&path)? else { return Ok(()) };
    let before = files::text(&raw);
    if properties::world(&properties::read(&before)).as_ref() == Ok(&world) {
        return Ok(());
    }
    files::save(&path, properties::edit(&before, &[(WORLD.to_string(), world)].into()).as_bytes())
}

/// A modpack can bring its world in another folder, and someone can also change it by hand.
pub(crate) fn follow_world(server: &Server, game: &Profile) -> Result<()> {
    match world_in(&server.files(), game)? {
        Some(world) if world != server.record().world => server.edit(|r| r.world = world),
        _ => Ok(()),
    }
}

/// The world in a backup brings its rules, and all of them have to be sent again. If it was in
/// another folder then, it is that one again: with the current name an empty world would open.
/// `also` is noted down at the same time.
pub(crate) fn accept_world(server: &Server, game: &Profile, also: fn(&mut Record)) -> Result<()> {
    let then = world_in(&server.files(), game)?;
    server.edit(|r| {
        also(r);
        r.applied.clear();
        if let Some(world) = then {
            if let Some(chosen) = r.advanced.properties.get_mut(WORLD) {
                chosen.clone_from(&world);
            }
            r.world = world;
        }
    })
}

impl Found {
    /// Its modpack's version, according to itself or to the file name. Empty if there is no way to
    /// know.
    pub fn pack_version(&self) -> String {
        let told = self.pack.as_ref().map(|p| p.version.clone()).filter(|v| !v.is_empty());
        told.or_else(|| version_in(&self.path, &self.version)).unwrap_or_default()
    }
}

impl Engine {
    /// The published versions of a modpack a server already has.
    pub async fn pack_versions(&self, pack: &PackInfo) -> Result<Vec<Upload>> {
        let all = self.shop().pack_uploads(pack.provider, &pack.project).await?;
        ensure!(!all.is_empty(), t!("{title} no longer has any published version.", title = pack.title));
        Ok(all)
    }

    /// Notes which modpack a server's mods are from and which ones it brought, if that can be
    /// known.
    pub(crate) fn follow_pack(&self, server: &Server) {
        let record = server.record();
        let known = record.pack.clone().filter(|pack| !pack.version.is_empty());
        if record.loose || record.build.is_none() || (known.is_some() && !record.from_pack.is_empty()) {
            return;
        }
        let files: Vec<String> = server.state().addons.iter().map(|a| a.file.clone()).collect();
        let same = |pack: &PackInfo| record.pack.as_ref().is_none_or(|known| known.is(pack));
        let found = launchers::pack_of(&self.0.places.instances(), &files).filter(|(pack, _)| same(pack));
        let (pack, own) = match (found, known) {
            (Some((_, own)), Some(known)) => (known, own),
            (Some((pack, own)), None) => (pack, own),
            (None, Some(known)) => (known, files.into_iter().collect()),
            (None, None) => return,
        };
        server.mark(|r| (r.pack, r.from_pack) = (Some(pack), own));
    }

    /// Its mods are looked after one by one, as if they were not from a modpack.
    pub async fn leave_pack(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        self.finish_cut(&server).await?;
        let one = server.clone();
        tokio::task::spawn_blocking(move || forget(&one)).await??;
        server.edit(|r| {
            (r.pack, r.loose) = (None, true);
            r.from_pack.clear();
        })?;
        self.changed(&server);
        Ok(())
    }

    /// Puts in the mods and configuration of another version of the modpack. The world, the
    /// settings and the mods the user added stay.
    pub async fn change_pack(&self, id: &str, from: PackFrom) -> Result<PackChange> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), t!("Turn off the server before changing the modpack."));
        discard(&server.stage())?;
        self.finish_cut(&server).await?;
        // Someone may have added or removed a mod by hand with the window open.
        self.refresh_addons(&server);
        let result = match from {
            PackFrom::File(path) => self.change_to(&server, &path, None).await,
            PackFrom::Upload(upload) => {
                let known = server.record().pack.clone().context(t!("This server doesn't follow any modpack."))?;
                let next = PackInfo { upload: upload.id, version: upload.name, ..known };
                let archive = self.fetch_pack(&server, &next).await?;
                let result = self.change_to(&server, &archive, Some(next)).await;
                let _ = std::fs::remove_file(archive);
                result
            }
        };
        let _ = discard(&server.stage());
        self.refresh_addons(&server);
        self.changed(&server);
        result
    }

    /// What it will be opened with, which may not be the current one.
    fn next_program(&self, record: &Record, found: &Found) -> Result<Record> {
        let mut next = Record { before: None, ..record.clone() };
        let own = |kind: &str| Ok::<_, anyhow::Error>(self.game(&record.game)?.kind(kind)?.source == Source::Own);
        // A server pack does not always say, and then it is the same.
        if own(&found.kind)? || found.version.is_empty() {
            return Ok(next);
        }
        if own(&record.kind)? {
            ensure!(
                found.version == record.version,
                t!(
                    "That version is for Minecraft {version}, and this server opens with its own program, which is for {own}.",
                    version = found.version,
                    own = record.version
                )
            );
            return Ok(next);
        }
        ensure!(
            Version::parse(&found.version) >= Version::parse(&record.version),
            t!(
                "That version is for Minecraft {version}, and going back from {own} would damage the world.",
                version = found.version,
                own = record.version
            )
        );
        (next.kind, next.version) = (found.kind.clone(), found.version.clone());
        next.loader = found.loader.clone().or(record.loader.clone().filter(|_| next.kind == record.kind));
        Ok(next)
    }

    async fn change_to(&self, server: &Arc<Server>, path: &Path, told: Option<PackInfo>) -> Result<PackChange> {
        let record = server.record();
        let opened = self.open_file(server, path).await?;
        let found = &opened.found;
        if let (Some(now), Some(other)) = (&record.pack, &found.pack) {
            ensure!(now.is(other), t!("That is {title}, and this server has {own}.", title = other.title, own = now.title));
        }
        let next = self.next_program(&record, found)?;
        let pack = match told.or(found.pack.clone()) {
            Some(pack) if !pack.version.is_empty() => Some(pack),
            other => {
                let version = found.pack_version();
                other.or(record.pack.clone()).map(|pack| PackInfo { upload: String::new(), version, ..pack })
            }
        };
        let icon = record.pack.as_ref().and_then(|p| p.icon.clone());
        let pack = pack.map(|pack| PackInfo { icon: pack.icon.or(icon), ..pack });
        let mut worlds = vec![record.world.clone(), found.world.clone()];

        // Everything goes into its own folder first: if it fails, nothing happened here.
        let place = self.place(&next, server.stage())?;
        let mods = place.mods.clone().filter(|m| m.ends_with(MODS)).context(t!("That file is not from a server with mods."))?;
        std::fs::create_dir_all(&mods)?;
        let known = self.unload(server, opened, place, false).await?;
        for root in [server.files(), server.stage()] {
            worlds.extend(world_in(&root, self.game(&record.game)?)?);
        }
        let (old, records) = (server.state().addons.clone(), known.clone());
        let came = |file: &String| record.of_pack(file) || record.from_pack.contains(file);
        let own = old.iter().map(|a| a.file.clone()).filter(came).collect();
        let was = old.clone();
        let look = move || {
            let new = addons::list(&mods, &records, &[]);
            let plan = compare(&was, &new, &own);
            (plan, new.into_iter().map(|a| a.file).collect::<BTreeSet<_>>())
        };
        let (mut plan, files) = tokio::task::spawn_blocking(look).await?;
        ensure!(!files.is_empty(), t!("That file has no mods."));
        let (shared, lost) = (plan.shared, plan.change.removed.len());
        ensure!(
            lost <= shared * 2,
            t!("It looks like another modpack: it only has {shared} of the {all} mods this server uses.", all = shared + lost)
        );
        let moved = next.version != record.version;
        plan.change.version = pack.as_ref().map(|p| p.version.clone()).unwrap_or_default();
        plan.change.waiting = moved && !plan.keep.is_empty();

        // Even if there is no world yet: on going back, there will not be one either.
        let copy = self.safeguard(server, None).await?.context(t!("This server has no files."))?;
        // The one before the current one.
        forget(server)?;
        if let Err(e) = self.put_in(server, &next, &plan, &worlds).await {
            recover(server).context(t!(
                "The modpack could be neither changed nor undone. It will be tried again when the server turns on."
            ))?;
            return Err(e.context(t!("Couldn't change the modpack. Everything stayed as it was.")));
        }

        server.edit(|r| {
            let mut mine: Vec<Installed> = r.addons.iter().filter(|a| plan.keep.contains(&a.file)).cloned().collect();
            // The ones that were already off stay off when there is another version.
            let on = |file: &str| old.iter().any(|a| a.file == file && a.enabled);
            mine.iter_mut().filter(|a| moved && on(&a.file)).for_each(|a| a.waiting = true);
            r.turn(None);
            r.addons = known.into_iter().chain(mine).collect();
            r.strangers.retain(|file| plan.keep.contains(file));
            (r.pack, r.from_pack, r.loose) = (pack.clone(), files, false);
            let version = record.pack.as_ref().map(|p| p.version.clone()).unwrap_or_default();
            r.before = Some(Before { at: Local::now().naive_local(), version, copy: copy.file, back: false });
        })?;
        if let Some(PackInfo { title, version, .. }) = pack {
            server.event(What::PackChanged { title, version });
        }
        self.name_addons(server).await;
        Ok(plan.change)
    }

    /// What is already prepared becomes what the server uses.
    async fn put_in(&self, server: &Arc<Server>, next: &Record, plan: &Plan, worlds: &[String]) -> Result<()> {
        let record = server.record();
        let (root, old, fresh) = (server.files(), server.old(), server.stage());
        let game = self.game(&record.game)?;
        let mut files = useful(&fresh, &root, &game.uncopied(), worlds)?;
        files.retain(|file| !strangers(game).iter().any(|list| same_name(file, list)));
        let added = files.iter().filter(|file| !root.join(file).exists()).cloned().collect();

        let label = record.build.as_ref().map(|b| b.label.clone());
        let same_loader = next.loader.is_none() || next.loader == record.loader || next.loader == label;
        let moved = next.version != record.version;
        let other_program = moved || next.kind != record.kind || !same_loader;
        std::fs::create_dir_all(&old)?;
        if other_program && root.join(PROGRAM).exists() {
            // Before noting that it is possible to go back: half copied it would be no use.
            std::fs::copy(root.join(PROGRAM), old.join(PROGRAM))?;
            files::flush(&old.join(PROGRAM))?;
        }
        files::save_json(&old.join(TRAIL), &Trail { record: Record::clone(&record), added })?;
        if other_program {
            server.edit(|r| {
                (r.kind, r.loader) = (next.kind.clone(), next.loader.clone());
                // What opened the previous version may no longer exist.
                r.advanced.start = None;
            })?;
            self.install(server, &next.version, next.loader.as_deref()).await?;
        }
        let _working = self.work(server, t!("Changing the mods"));
        let (keep, off) = (plan.keep.clone(), plan.off.clone());
        let swap = move || {
            exchange(&fresh, &root, &old, &files)?;
            let (here, before) = (root.join(MODS), old.join(MODS));
            for file in keep {
                let from = addons::find(&before, &file)?;
                std::fs::copy(&from, here.join(from.file_name().unwrap_or_default()))?;
                // They are made for the previous Minecraft.
                if moved {
                    addons::enable(&here, &file, false)?;
                }
            }
            off.iter().try_for_each(|file| addons::enable(&here, file, false))
        };
        tokio::task::spawn_blocking(swap).await?
    }

    /// Goes back to the modpack version from before, with the world from then. The current one is
    /// kept in a backup. With `anyway`, if it cannot be backed up, it is set aside in a folder, and
    /// which one is returned.
    pub async fn undo_pack(&self, id: &str, anyway: bool) -> Result<Option<PathBuf>> {
        const GONE: &str = mark!("The previous version is no longer kept.");
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), t!("Turn off the server before changing the modpack."));
        self.finish_cut(&server).await?;
        let before = server.record().before.clone().context(tr(GONE))?;
        let trail: Trail = files::read_json(&server.old().join(TRAIL))?.context(tr(GONE))?;
        let kept = backup::opens(&self.0.dirs.backups(id).join(&before.copy));
        ensure!(
            kept,
            t!("The backup of the world from back then is missing, and with today's world that version could damage it.")
        );
        // It is noted down first: if it is cut off with that world already in place, the return has
        // to be finished, because the current mods would ruin it.
        server.edit(|r| r.before.iter_mut().for_each(|b| b.back = true))?;
        let aside = self.bring_back(&server, &before.copy, anyway, arrive).await?;
        let pack = trail.record.pack.clone();
        {
            let _working = self.work(&server, t!("Going back to the previous version"));
            let one = server.clone();
            let done = tokio::task::spawn_blocking(move || put_back(&one, trail)).await?;
            done.context(t!("Going back is not finished. It will be tried again when the server turns on."))?;
        }
        if let Some(PackInfo { title, version, .. }) = pack {
            server.event(What::PackChanged { title, version });
        }
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(aside)
    }

    /// What was cut off last time comes before anything else.
    pub(crate) async fn finish_cut(&self, server: &Arc<Server>) -> Result<()> {
        let (one, game) = (server.clone(), self.game(&server.record().game)?.clone());
        if tokio::task::spawn_blocking(move || settle(&one, &game)).await?? {
            self.refresh_addons(server);
        }
        Ok(())
    }

    pub(crate) fn forget_old_pack(&self, server: &Server, now: NaiveDateTime) {
        let due = server.record().before.as_ref().is_some_and(|b| (now - b.at).num_days() >= UNDO_DAYS);
        if due && let Ok(_busy) = server.busy.try_lock() {
            let _ = forget(server);
            self.touch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jar::JarInfo;
    use crate::tree::tests::{put, temp};

    fn addon(file: &str, id: &str, enabled: bool) -> Addon {
        let info = JarInfo { ids: vec![id.into()], name: Some(id.to_uppercase()), ..JarInfo::default() };
        Addon { file: file.into(), enabled, size: 1, changed: None, record: None, info: info.into() }
    }

    #[test]
    fn compares_two_versions_of_the_modpack() {
        let old = [
            addon("a-1.jar", "a", true),
            addon("b-1.jar", "b", false),
            addon("c-1.jar", "c", true),
            addon("mine.jar", "mine", true),
            addon("e.jar", "e", true),
        ];
        let new = [
            addon("a-2.jar", "a", true),
            addon("b-1.jar", "b", true),
            addon("d-1.jar", "d", true),
            addon("e.jar", "e", true),
            addon("pc-only.jar", "f", false),
        ];
        // One that was already off and does not come back matters to no one.
        let old = [&old[..], &[addon("g.jar", "g", false)]].concat();
        let from_pack = old.iter().map(|a| a.file.clone()).filter(|f| f != "mine.jar").collect();
        let plan = compare(&old, &new, &from_pack);
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(plan.change.updated, names(&["A"]));
        assert_eq!(plan.change.added, names(&["D"]), "what stays off is not counted");
        assert_eq!(plan.change.removed, names(&["C"]));
        assert_eq!((plan.change.kept, plan.keep), (names(&["MINE"]), names(&["mine.jar"])));
        assert_eq!((plan.off, plan.shared), (names(&["b-1.jar"]), 3), "what the user turned off stays off");
        // Without a modpack they are all the user's, and the ones the new one does not bring stay.
        assert_eq!(compare(&old, &new, &BTreeSet::new()).keep, names(&["c-1.jar", "mine.jar", "g.jar"]));
    }

    #[test]
    fn knows_which_of_two_versions_is_newer() {
        assert_eq!(pack_order("v3.3 (patch)", "3.3"), Some(Ordering::Equal));
        assert_eq!(pack_order("v3.10", "v3.4"), Some(Ordering::Greater));
        assert_eq!(pack_order("Cursed Walking 3.3", "3.3.1"), Some(Ordering::Less));
        assert_eq!(pack_order("Christmas", "Christmas"), Some(Ordering::Equal));
        assert_eq!((pack_order("Christmas", "3.1"), pack_order("", "3.1")), (None, None));
    }

    #[test]
    fn takes_the_version_from_the_file_name() {
        let read = |name: &str| version_in(Path::new(name), "1.20.1");
        assert_eq!(read("Cursed Walking - 1.20.1 - v3.4 Server Pack.zip").as_deref(), Some("v3.4"));
        assert_eq!(read("cursed-walking-server-pack.zip"), None);
        assert_eq!(read("ServerFiles-2.10.zip").as_deref(), Some("2.10"));
        assert_eq!(read("My pack 1.20.1.mrpack"), None);
        assert_eq!(read("Better_MC_[FORGE]_v33.5b.zip").as_deref(), Some("v33.5b"));
    }

    #[test]
    fn swaps_the_files_and_knows_how_to_go_back() {
        let dir = temp("change");
        let (fresh, root, old) = (dir.join("new"), dir.join("servidor"), dir.join("anterior"));
        for (file, text) in [
            ("mods/a-1.jar", "a1"),
            ("mods/old.jar", "v"),
            ("config/a.toml", "from before"),
            ("config/mine.toml", "mine"),
            ("kubejs/old.js", "x"),
            ("server.properties", "motd=Hello"),
            ("realm/level.dat", "realm"),
        ] {
            put(&root, file, text);
        }
        for (file, text) in [
            ("mods/a-2.jar", "a2"),
            ("config/a.toml", "from now"),
            ("config/new.toml", "n"),
            ("kubejs/new.js", "and"),
            ("scripts/s.zs", "z"),
            ("server.properties", "motd=From the author"),
            ("readme.txt", "hello"),
            ("world/datapacks/a.zip", "another world"),
            ("realm/level.dat", "no"),
        ] {
            put(&fresh, file, text);
        }
        let photo = |dir: &Path| {
            let files = backup::contents(dir, &[]).unwrap();
            files.into_iter().map(|f| (f.clone(), std::fs::read_to_string(dir.join(f)).unwrap())).collect::<Vec<_>>()
        };
        let before = photo(&root);
        let files = useful(&fresh, &root, &["mods/*.jar".into()], &["realm".into(), "world".into()]).unwrap();
        assert_eq!(files, ["config/a.toml", "config/new.toml", "readme.txt"]);
        let added: Vec<String> = files.iter().filter(|f| !root.join(f).exists()).cloned().collect();
        exchange(&fresh, &root, &old, &files).unwrap();
        let now = photo(&root);
        let has = |file: &str, text: &str| now.contains(&(file.to_string(), text.to_string()));
        assert!(has("mods/a-2.jar", "a2") && !root.join("mods/old.jar").exists());
        assert!(has("config/a.toml", "from now") && has("config/mine.toml", "mine") && has("kubejs/new.js", "and"));
        assert!(!root.join("kubejs/old.js").exists(), "the scripts of two versions are not mixed");
        assert!(has("server.properties", "motd=Hello") && has("realm/level.dat", "realm") && !root.join("world").exists());

        let record = Record::new("Zombies".into(), "minecraft", "forge", "1.20.1");
        Server::save_new(&dir, &record).unwrap();
        let dirs = files::Dirs { root: dir.clone() };
        let server = Server::load("zombies".into(), dir.clone(), &dirs).unwrap();
        files::save_json(&old.join(TRAIL), &Trail { record, added }).unwrap();
        recover(&server).unwrap();
        let mut after = photo(&root);
        after.retain(|(file, _)| !file.starts_with("scripts/"));
        assert_eq!(after, before, "going back leaves everything as it was");
        assert!(!old.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn game() -> Profile {
        crate::profile::builtin().unwrap().remove(0)
    }

    #[test]
    fn the_world_is_whatever_the_file_says() {
        let dir = temp("world-folder");
        Server::save_new(&dir, &Record::new("Island".into(), "minecraft", "forge", "1.20.1")).unwrap();
        let server = Server::load("island".into(), dir.clone(), &files::Dirs { root: dir.clone() }).unwrap();
        let world = || server.record().world.clone();
        follow_world(&server, &game()).unwrap();
        assert_eq!(world(), "world", "without the file it does not change");
        put(&server.files(), "server.properties", "motd=Hello\nlevel-name=lost island\n");
        follow_world(&server, &game()).unwrap();
        assert_eq!(world(), "lost island");
        for bad in ["../outside", "C:/other", ""] {
            put(&server.files(), "server.properties", format!("level-name={bad}\n"));
            let error = follow_world(&server, &game()).unwrap_err().to_string();
            assert!(error.contains(&format!("“{bad}”")) && error.contains("Copy it inside"), "{error}");
            assert_eq!(world(), "lost island", "{bad}");
        }
        put(&server.files(), "server.properties", "motd=Hello\n");
        follow_world(&server, &game()).unwrap();
        assert_eq!(world(), "world", "if it does not say so, it is the usual one");
        // The backup is from before it was renamed in the window.
        let chosen = |r: &mut Record| _ = r.advanced.properties.insert(WORLD.into(), "new".into());
        server.edit(chosen).unwrap();
        put(&server.files(), "server.properties", "level-name=old\n");
        accept_world(&server, &game(), |_| ()).unwrap();
        assert_eq!((world().as_str(), server.record().advanced.properties[WORLD].as_str()), ("old", "old"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A server with the v2 mods and the v1 ones waiting in `anterior`.
    fn halfway(name: &str) -> (PathBuf, Server) {
        let dir = temp(name);
        let record = Record::new("Zombies".into(), "minecraft", "forge", "1.20.1");
        Server::save_new(&dir, &record).unwrap();
        let server = Server::load("zombies".into(), dir.clone(), &files::Dirs { root: dir.clone() }).unwrap();
        for (file, text) in [("mods/a-2.jar", "a2"), ("config/a.toml", "v2"), ("config/new.toml", "v2")] {
            put(&server.files(), file, text);
        }
        for (file, text) in [("mods/a-1.jar", "a1"), ("config/a.toml", "v1")] {
            put(&server.old(), file, text);
        }
        files::save_json(&server.old().join(TRAIL), &Trail { record, added: vec!["config/new.toml".into()] }).unwrap();
        (dir, server)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut all = backup::contents(dir, &[]).unwrap_or_default();
        all.sort();
        all
    }

    /// A power cut can fall between any two steps.
    #[test]
    fn if_cut_off_while_going_back_it_gets_finished() {
        let old = ["config/a.toml", "mods/a-1.jar"];
        type Cut = fn(&Path, &Path, &Path);
        let cuts: [(&str, Cut); 4] = [
            ("not started", |_, _, _| {}),
            ("with the mods set aside", |root, _, stage| relocate(&root.join("mods"), &stage.join("mods")).unwrap()),
            ("with the mods in place", |root, old, stage| {
                relocate(&root.join("mods"), &stage.join("mods")).unwrap();
                relocate(&old.join("mods"), &root.join("mods")).unwrap();
            }),
            ("with everything in place", |root, old, stage| {
                relocate(&root.join("mods"), &stage.join("mods")).unwrap();
                relocate(&old.join("mods"), &root.join("mods")).unwrap();
                std::fs::remove_file(root.join("config/new.toml")).unwrap();
                relocate(&old.join("config/a.toml"), &root.join("config/a.toml")).unwrap();
            }),
        ];
        for (when, cut) in cuts {
            let (dir, server) = halfway("cut-going-back");
            cut(&server.files(), &server.old(), &server.stage());
            assert!(settle(&server, &game()).unwrap(), "{when}");
            assert_eq!(names(&server.files()), old, "{when}");
            assert_eq!(std::fs::read_to_string(server.files().join("config/a.toml")).unwrap(), "v1", "{when}");
            assert!(!server.old().exists() && !server.stage().exists(), "{when}");
            assert!(!settle(&server, &game()).unwrap(), "{when}: nothing is left to do");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// The world from then is already in place and its mods are not back yet: with the current ones
    /// it would be ruined.
    #[test]
    fn old_world_and_mods_both_come_back_or_neither() {
        let (dir, server) = halfway("cut-on-the-way-back");
        let root = server.files();
        let side = |name: &str| root.with_added_extension(name);
        let before = Before { at: Local::now().naive_local(), version: "v1".into(), copy: "x.zip".into(), back: true };
        server.edit(|r| r.before = Some(before.clone())).unwrap();

        // It was cut off while taking the backup out of the zip: nothing changed.
        put(&root, "world/level.dat", "v2");
        put(&side("restaurando"), "world/level.dat", "v1");
        assert!(!settle(&server, &game()).unwrap());
        assert_eq!(server.record().before, Some(Before { back: false, ..before.clone() }), "it can be asked for again");
        assert!(root.join("mods/a-2.jar").exists());

        // It was cut off with the current one already out.
        server.edit(|r| r.before = Some(before)).unwrap();
        relocate(&root.join("world"), &side("cambiado").join("world")).unwrap();
        put(&side("restaurando"), "world/level.dat", "v1");
        assert!(settle(&server, &game()).unwrap());
        assert_eq!(names(&root), ["config/a.toml", "mods/a-1.jar", "world/level.dat"]);
        assert_eq!(std::fs::read_to_string(root.join("world/level.dat")).unwrap(), "v1");
        assert!(server.record().before.is_none() && !server.old().exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forgetting_the_previous_one_leaves_the_current_one() {
        let (dir, server) = halfway("forget");
        let now = names(&server.files());
        // It is cut off with half a folder deleted: what is left is no longer any use for going
        // back.
        server
            .edit(|r| {
                r.before = Some(Before {
                    at: Local::now().naive_local(),
                    version: "v1".into(),
                    copy: "the-previous-one.zip".into(),
                    back: false,
                })
            })
            .unwrap();
        assert!(
            !settle(&server, &game()).unwrap() && server.old().join(TRAIL).exists(),
            "while going back is possible, it waits"
        );
        forget_trail(&server).unwrap();
        server.edit(|r| r.before = None).unwrap();
        assert!(!settle(&server, &game()).unwrap());
        assert_eq!((names(&server.files()), server.old().exists()), (now, false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A mod held open by another program cannot be moved or deleted.
    #[cfg(windows)]
    #[test]
    fn if_it_cannot_go_back_it_loses_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, server) = halfway("busy");
        let (now, then) = (names(&server.files()), names(&server.old()));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(server.files().join("mods/a-2.jar")).unwrap();
        assert!(format!("{:#}", settle(&server, &game()).unwrap_err()).contains("half changed"));
        assert_eq!((names(&server.files()), names(&server.old())), (now, then));
        drop(lock);
        assert!(settle(&server, &game()).unwrap());
        assert_eq!(names(&server.files()), ["config/a.toml", "mods/a-1.jar"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
