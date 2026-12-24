//! Backups: one zip per backup, with the date in the name.

use crate::files::{WRITING, check_room, discard, local, relocate, same_name};
use crate::setup::is_world;
use crate::tree::DEEPEST;
use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, NaiveDateTime, TimeDelta};
use i18n::t;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    /// The user asked for it: it is never deleted on its own.
    Manual,
    Automatic,
    /// Made before restoring another one or changing version.
    Safety,
}

impl Reason {
    fn word(self) -> &'static str {
        match self {
            Reason::Manual => "manual",
            Reason::Automatic => "automatica",
            Reason::Safety => "previa",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Backup {
    pub file: String,
    pub at: NaiveDateTime,
    pub reason: Reason,
    pub version: String,
    pub size: u64,
}

const DATE: &str = "%Y-%m-%d_%H-%M-%S";

fn parse(file: &str, size: u64) -> Option<Backup> {
    let stem = file.strip_suffix(".zip")?;
    let (date, rest) = stem.split_at_checked(19)?;
    let (word, version) = rest.strip_prefix('_')?.split_once('_')?;
    let reason = [Reason::Manual, Reason::Automatic, Reason::Safety].into_iter().find(|r| r.word() == word)?;
    let at = NaiveDateTime::parse_from_str(date, DATE).ok()?;
    Some(Backup { file: file.into(), at, reason, version: version.into(), size })
}

/// From newest to oldest.
pub fn list(dir: &Path) -> Vec<Backup> {
    let mut all: Vec<Backup> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| parse(e.file_name().to_str()?, e.metadata().ok()?.len()))
        .collect();
    all.sort_by(|a, b| b.at.cmp(&a.at).then(b.file.cmp(&a.file)));
    all
}

/// Of those made before a change, at least this many are kept: they are only looked for when
/// something went wrong.
const PRIOR: usize = 3;
/// And the number of days for which the first one of each is also kept. Someone trying several
/// backups in a row wants to be able to go back to how it was before starting.
const FIRSTS: i64 = 7;

/// The ones to spare if `keep` automatic ones are kept. Manual ones are never to spare, nor is the
/// last one of each Minecraft version: it is the only way back.
pub fn surplus(all: &[Backup], keep: usize, now: NaiveDateTime) -> Vec<&Backup> {
    // A date that has not arrived yet comes from when the PC clock was wrong. Ahead of the current
    // ones, it would never be to spare and would push out the good ones.
    let when = |b: &Backup| if b.at > now + TimeDelta::days(1) { NaiveDateTime::MIN } else { b.at };
    let mut all: Vec<&Backup> = all.iter().collect();
    all.sort_by_key(|b| std::cmp::Reverse(when(b)));
    let of = |reason| all.iter().copied().filter(move |b| b.reason == reason);
    let first = |b: &Backup| of(Reason::Safety).filter(|o| o.at.date() == b.at.date()).all(|o| o.at >= b.at);
    let spare = |b: &&Backup| (now.date() - when(b).date()).num_days() >= FIRSTS || !first(b);
    let last = |b: &&Backup| all.iter().find(|o| o.version == b.version).is_some_and(|o| o.file == b.file);
    let extra = of(Reason::Automatic).skip(keep.max(1)).chain(of(Reason::Safety).skip(keep.max(PRIOR)).filter(spare));
    extra.filter(|b| !last(b)).collect()
}

/// Whether it can be opened. Nobody can trust one that someone moved, or that got cut off while
/// being copied to another disk.
pub(crate) fn opens(archive: &Path) -> bool {
    let zip = File::open(archive).ok().and_then(|file| ZipArchive::new(BufReader::new(file)).ok());
    zip.is_some_and(|zip| !zip.is_empty())
}

/// `mods/*.jar` works for the files in that folder: the asterisk does not cross from one folder to
/// another. With `**/` in front, the name works in any of them.
fn fits(pattern: &str, path: &str) -> bool {
    fn part(pattern: &str, text: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == text,
            Some((start, rest)) => text
                .strip_prefix(start)
                .is_some_and(|left| (0..=left.len()).any(|i| left.is_char_boundary(i) && part(rest, &left[i..]))),
        }
    }
    if let Some(name) = pattern.strip_prefix("**/") {
        return part(name, path.rsplit('/').next().unwrap_or_default());
    }
    let (mut patterns, mut parts) = (pattern.split('/'), path.split('/'));
    loop {
        match (patterns.next(), parts.next()) {
            (None, None) => return true,
            (Some(pattern), Some(text)) if part(pattern, text) => {}
            _ => return false,
        }
    }
}

pub(crate) fn excluded(relative: &str, exclude: &[String]) -> bool {
    exclude.iter().any(|e| fits(e, relative))
}

/// What is in a folder, minus what is excluded.
#[derive(Default)]
pub(crate) struct Survey {
    /// The paths of the files, relative to it and with forward slashes.
    pub files: Vec<String>,
    /// Where there is no getting in: a link to a disconnected disk, or a folder Windows will not
    /// let open. From here they look the same as if there were nothing.
    pub broken: Vec<String>,
}

/// The spot that keeps a world, or part of it, out of reach.
pub(crate) fn cut_off<'a>(broken: &'a [String], world: &str) -> Option<&'a String> {
    broken.iter().find(|link| is_world(link, world) || is_world(world, link))
}

/// So that nothing is missing for being on a disk that cannot be read right now.
pub(crate) fn reachable(link: Option<&String>) -> Result<()> {
    match link {
        Some(link) => bail!(t!(
            "“{link}” can't be opened. If it is on another drive, connect it; if it is a link to something that no longer exists, delete it."
        )),
        None => Ok(()),
    }
}

pub(crate) fn contents(root: &Path, exclude: &[String]) -> Result<Vec<String>> {
    Ok(survey(root, exclude)?.files)
}

pub(crate) fn survey(root: &Path, exclude: &[String]) -> Result<Survey> {
    fn walk(dir: &Path, at: &str, depth: usize, exclude: &[String], out: &mut Survey) -> Result<()> {
        ensure!(depth < DEEPEST, t!("{path} has too many folders inside each other.", path = dir.display()));
        for entry in std::fs::read_dir(dir).with_context(|| t!("Couldn't read {path}", path = dir.display()))? {
            let entry = entry?;
            let name = format!("{at}{}", entry.file_name().to_string_lossy());
            if excluded(&name, exclude) {
                continue;
            }
            let kind = entry.file_type()?;
            // A link to another disk counts as whatever is on the other side: the world may be
            // there.
            let folder = match kind.is_symlink() {
                true => std::fs::metadata(entry.path()).ok().map(|there| there.is_dir()),
                false => Some(kind.is_dir()),
            };
            match folder {
                Some(true) if std::fs::read_dir(entry.path()).is_err() => out.broken.push(name),
                Some(true) => walk(&entry.path(), &format!("{name}/"), depth + 1, exclude, out)?,
                Some(false) => out.files.push(name),
                None => out.broken.push(name),
            }
        }
        Ok(())
    }
    let mut out = Survey::default();
    walk(root, "", 0, exclude, &mut out)?;
    out.files.sort();
    Ok(out)
}

/// What a backup lacks. It goes in the comment of its zip: one more file inside would end up in the
/// server of whoever restores it with an older version.
#[derive(Default, Serialize, Deserialize)]
struct Lacks {
    /// Those that would not be read.
    missed: Vec<String>,
    /// There were so many that they did not fit, and which ones is not known.
    more: bool,
}

/// A half-written zip.
pub(crate) struct Zip {
    out: ZipWriter<BufWriter<File>>,
    /// What each file goes through.
    chunk: Vec<u8>,
}

impl Zip {
    /// Writes it alongside and gives it its name when it is complete.
    pub fn write(dest: &Path, fill: impl FnOnce(&mut Zip) -> Result<()>) -> Result<()> {
        let part = dest.with_added_extension(WRITING);
        let work = || -> Result<()> {
            let mut zip = Zip { out: ZipWriter::new(BufWriter::new(File::create(&part)?)), chunk: vec![0; 1 << 20] };
            fill(&mut zip)?;
            Ok(zip.out.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?)
        };
        if let Err(e) = work().and_then(|()| relocate(&part, dest)) {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        Ok(())
    }

    fn start(&mut self, name: &str) -> Result<()> {
        // Worlds and jar files already come compressed.
        let end = name.rsplit('.').next().unwrap_or_default();
        let packed = ["mca", "jar", "png", "zip", "gz", "dat", "ogg"].contains(&end);
        let method = if packed { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        let options = SimpleFileOptions::default().compression_method(method).large_file(true);
        Ok(self.out.start_file(name, options)?)
    }

    pub fn bytes(&mut self, name: &str, raw: &[u8]) -> Result<()> {
        self.start(name)?;
        Ok(self.out.write_all(raw)?)
    }

    /// Adds a file, and if it will not be read says why. Then nothing of it remains, and it can be
    /// tried again.
    ///
    /// `on` receives the bytes of each chunk, and can stop.
    fn take(&mut self, name: &str, path: &Path, on: &dyn Fn(u64) -> Result<()>) -> Result<Option<io::Error>> {
        // One that another program locked opens all the same, but will not be read: that has to be
        // known before starting its part.
        let opened = File::open(path).and_then(|mut source| Ok((source.read(&mut self.chunk)?, source)));
        let (mut read, mut source) = match opened {
            Ok(opened) => opened,
            Err(e) => return Ok(Some(e)),
        };
        self.start(name)?;
        while read > 0 {
            self.out.write_all(&self.chunk[..read])?;
            on(read as u64)?;
            read = match source.read(&mut self.chunk) {
                Ok(read) => read,
                Err(e) => {
                    self.out.abort_file()?;
                    return Ok(Some(e));
                }
            };
        }
        Ok(None)
    }

    /// Adds several, and returns those that would not be read.
    fn take_all<'a>(
        &mut self,
        root: &Path,
        files: impl Iterator<Item = &'a String>,
        on: &dyn Fn(u64) -> Result<()>,
    ) -> Result<Vec<(&'a String, io::Error)>> {
        let mut left = vec![];
        for file in files {
            left.extend(self.take(file, &root.join(file), on)?.map(|e| (file, e)));
        }
        Ok(left)
    }

    /// Notes what could not be added.
    fn lacks(&mut self, missed: &[String]) -> Result<()> {
        let mut note = serde_json::to_vec(&Lacks { missed: missed.into(), more: false })?;
        if note.len() > u16::MAX.into() {
            note = serde_json::to_vec(&Lacks { missed: vec![], more: true })?;
        }
        Ok(self.out.set_raw_comment(note.into())?)
    }

    /// Adds a file that cannot be missing.
    pub fn file(&mut self, name: &str, path: &Path, on: &dyn Fn(u64) -> Result<()>) -> Result<()> {
        self.take(name, path, on)?.map_or(Ok(()), Err).with_context(|| t!("Couldn't read {name}"))
    }
}

pub(crate) fn weigh(root: &Path, files: &[String]) -> u64 {
    files.iter().filter_map(|f| root.join(f).metadata().ok()).map(|m| m.len()).sum()
}

/// Says whether a file belongs to some world. Add-ons make them in folders with any name.
fn of_worlds<'a>(files: &'a [String], world: &'a str) -> impl Fn(&str) -> bool + 'a {
    let homes: Vec<&str> = files.iter().filter_map(|f| f.strip_suffix(HEART)).filter(|home| home.ends_with('/')).collect();
    move |file| is_world(file, world) || homes.iter().any(|home| file.starts_with(home))
}

/// A fingerprint of what would be copied, without reading it: with the same one, a backup made now
/// would be equal to the one made then.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Print {
    pub all: String,
    /// Only that of the worlds, without the configuration.
    pub worlds: String,
}

/// `None` if there is nothing to copy.
pub(crate) fn print(root: &Path, exclude: &[String], world: &str) -> Result<Option<Print>> {
    let Survey { files, broken } = survey(root, exclude)?;
    reachable(cut_off(&broken, world))?;
    let of_world = of_worlds(&files, world);
    let (mut all, mut worlds) = (Sha1::new(), Sha1::new());
    for file in &files {
        let info = root.join(file).metadata().and_then(|info| Ok((info.len(), info.modified()?)));
        // About one that will not let itself be looked at nothing is known, so it counts as just
        // changed.
        let (size, at) = info.unwrap_or((0, SystemTime::now()));
        let at = at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let line = format!("{file}\n{size} {at}\n");
        all.update(&line);
        if of_world(file) {
            worlds.update(&line);
        }
    }
    let hex = |sum: Sha1| sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    Ok((!files.is_empty()).then(|| Print { all: hex(all), worlds: hex(worlds) }))
}

/// What a backup contains.
pub struct Plan<'a> {
    /// The world folder.
    pub world: &'a str,
    pub exclude: &'a [String],
    /// What cannot be missing, inside any world.
    pub vital: &'a [String],
}

#[derive(Clone, PartialEq, Debug)]
pub struct Made {
    /// The file name.
    pub file: String,
    /// Those that would not be read. None is among those that cannot be missing.
    pub missed: Vec<String>,
}

/// The rounds made for those that would not be read: the antivirus lets go of them soon. They are
/// done at the end and for all at once, because the player is waiting for the world to start saving
/// again.
const TRIES: usize = 12;
/// And the rounds made if nothing important is missing.
const BRIEF: usize = 2;
const PAUSE: Duration = Duration::from_millis(250);

const HEART: &str = "level.dat";

/// Whether a file is out of reach because it is on a disk that got disconnected, and not because
/// someone deleted it.
fn unplugged(root: &Path, file: &str) -> bool {
    let mut at = root.to_path_buf();
    if !at.is_dir() {
        return true;
    }
    for part in file.split('/') {
        at.push(part);
        if at.symlink_metadata().is_err() {
            return false;
        }
        if at.metadata().is_err() {
            return true;
        }
    }
    false
}

/// `progress` receives how much is done and the total, and can stop.
pub fn create(
    root: &Path,
    dest: &Path,
    plan: &Plan,
    now: NaiveDateTime,
    reason: Reason,
    version: &str,
    progress: &dyn Fn(u64, u64) -> Result<()>,
) -> Result<Made> {
    let Survey { files, broken } = survey(root, plan.exclude)?;
    // A backup without the world would look fine until the day it was needed.
    reachable(cut_off(&broken, plan.world))?;
    ensure!(!files.is_empty(), t!("There is nothing to back up yet. Turn on the server at least once."));
    let heart = format!("{}/{HEART}", plan.world);
    ensure!(
        files.iter().any(|file| same_name(file, &heart)) || !root.join(&heart).exists(),
        t!("The backup would go without the world, because its folder is called “{world}”. Change its name.", world = plan.world)
    );
    let total = weigh(root, &files);
    // With the disk full, whoever is playing goes without saving.
    check_room(dest, total).context(t!("Couldn't make the backup"))?;
    std::fs::create_dir_all(dest)?;
    // Two backups in the same second do not overwrite each other, and the last one is still the last.
    // One that is far ahead comes from when the PC clock was wrong: there is no waiting for it.
    let near = list(dest).into_iter().map(|b| b.at).filter(|at| *at < now + TimeDelta::minutes(1)).max();
    let first = near.map_or(now, |at| now.max(at + TimeDelta::seconds(1)));
    let named = |late| format!("{}_{}_{version}.zip", (first + TimeDelta::seconds(late)).format(DATE), reason.word());
    let name = (0..).map(named).find(|name| !dest.join(name).exists()).unwrap_or_default();
    let of_world = of_worlds(&files, plan.world);
    let vital = |file: &str| of_world(file) && excluded(file, plan.vital);
    let (done, missed) = (Cell::new(0), RefCell::new(broken));
    let on = |more: u64| {
        done.set(done.get() + more);
        progress(done.get(), total)
    };
    let fill = |zip: &mut Zip| {
        let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
        let mut left = zip.take_all(root, files.iter(), &on)?;
        for turn in 0..TRIES {
            if left.is_empty() || turn >= BRIEF && !left.iter().any(|(file, e)| vital(file) && !gone(e)) {
                break;
            }
            std::thread::sleep(PAUSE);
            left = zip.take_all(root, left.into_iter().map(|(file, _)| file), &on)?;
        }
        for (file, e) in left {
            // Temporary files get deleted while copying, and some add-ons create and destroy whole
            // worlds. That is not a failure.
            if gone(&e) && !same_name(file, &heart) && !unplugged(root, file) {
                continue;
            }
            if vital(file) {
                return Err(e).with_context(|| t!("Couldn't read {file}, which is part of the world"));
            }
            missed.borrow_mut().push(file.clone());
        }
        let missed = missed.borrow();
        if missed.is_empty() { Ok(()) } else { zip.lacks(&missed) }
    };
    Zip::write(&dest.join(&name), fill).context(t!("Couldn't make the backup"))?;
    Ok(Made { file: name, missed: missed.into_inner() })
}

/// The staging folders of a restore, next to the server's. Which ones exist says how far it got, so
/// it can be continued even if cut off.
struct Steps {
    root: PathBuf,
    /// What the backup brings.
    fresh: PathBuf,
    /// The current content while it is moving out. If cut off, it goes back to its place.
    leaving: PathBuf,
    /// The previous content, once it has all moved out. If cut off, putting in the new one is
    /// finished.
    old: PathBuf,
    /// The previous content is not deleted on finishing.
    keep: bool,
}

const TRASH: &str = "sobra";

impl Steps {
    fn of(root: &Path, keep: bool) -> Steps {
        let side = |name: &str| root.with_added_extension(name);
        let old = side(if keep { "antes" } else { "cambiado" });
        Steps { root: root.into(), fresh: side("restaurando"), leaving: side("saliendo"), old, keep }
    }

    fn both(root: &Path) -> [Steps; 2] {
        [false, true].map(|keep| Steps::of(root, keep))
    }

    fn enter(&self) -> Result<()> {
        move_all(&self.fresh, &self.root, "", &|_| false)
    }

    fn come_back(&self) -> Result<()> {
        move_all(&self.leaving, &self.root, "", &|_| false)?;
        let _ = discard(&self.leaving);
        Ok(())
    }

    /// Leaves everything as it was before starting.
    fn undo(&self, stays: &dyn Fn(&str) -> bool) -> Result<()> {
        if self.old.exists() {
            // The new content moves out first: mixed, there would be no telling whose each file is.
            move_all(&self.root, &self.fresh, "", stays)?;
            relocate(&self.old, &self.leaving)?;
        }
        self.come_back()?;
        let _ = discard(&self.fresh);
        Ok(())
    }

    /// Deletes what is no longer needed. First it renames it, so it is not in the way even if
    /// Windows will not let it be deleted until another day.
    ///
    /// If it has to be kept, says which folder it ended up in.
    fn finish(&self) -> Option<PathBuf> {
        let _ = discard(&self.fresh);
        if self.keep {
            let mut names = (0..).map(|late| Local::now().naive_local() + TimeDelta::seconds(late));
            let aside =
                names.find_map(|at| Some(self.root.with_file_name(format!("antes-{}", at.format(DATE)))).filter(|p| !p.exists()));
            return aside.filter(|aside| self.old.exists() && relocate(&self.old, aside).is_ok());
        }
        let mut names = (0..).map(|n| self.root.with_added_extension(format!("{TRASH}{n}")));
        if self.old.exists()
            && let Some(aside) = names.find(|name| !name.exists())
        {
            let _ = std::fs::rename(&self.old, aside);
        }
        let start = format!("{}.{TRASH}", self.root.file_name().unwrap_or_default().to_string_lossy());
        for entry in self.root.parent().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(&start) {
                let _ = discard(&entry.path());
            }
        }
        None
    }
}

/// Finishes or undoes a restore that was cut off, even by a power cut. Says whether the server
/// ended up with the backup's content.
pub fn recover(root: &Path) -> Result<bool> {
    let all = Steps::both(root);
    let half = all.iter().find(|at| at.old.exists() && at.fresh.exists());
    match half {
        Some(at) => at.enter()?,
        None if all[0].leaving.exists() => all[0].come_back()?,
        None => {}
    }
    let half = half.is_some();
    all.iter().for_each(|at| _ = at.finish());
    Ok(half)
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Restored {
    /// Where the previous content went, if keeping it was requested.
    pub aside: Option<PathBuf>,
    /// Those with a name this system does not allow, which were left out.
    pub odd: Vec<String>,
    /// The backup did not hold everything there was when it was made.
    pub lacking: bool,
}

/// Replaces the server's content with the backup's. What `stays` says is left as it is, and so is
/// what the backup says it lacks: here it may be the only one there is. If anything fails, it goes
/// back to the previous state.
///
/// With `keep`, the previous content is not deleted: all of it goes to another folder. `settle` runs
/// with the backup's content already in place, and if it fails it also goes back.
pub fn restore(archive: &Path, root: &Path, stays: &[String], keep: bool, settle: &dyn Fn() -> Result<()>) -> Result<Restored> {
    recover(root)?;
    for at in Steps::both(root) {
        ensure!(!at.old.exists(), t!("Another program is using {path}. Close it and try again.", path = at.old.display()));
    }
    let mut zip = ZipArchive::new(BufReader::new(File::open(archive)?)).context(t!("The backup is damaged"))?;
    // Older ones say nothing, and another program may have left a comment of its own.
    let lacks: Lacks = serde_json::from_slice(zip.comment()).unwrap_or_default();
    let at = Steps::of(root, keep || lacks.more);
    // Anything left over from another time would mix with this one's.
    discard(&at.fresh)?;
    check_room(root, zip.decompressed_size().map_or(0, |size| size as u64)).context(t!("Couldn't restore the backup"))?;
    let plain = |name: &str| if cfg!(windows) { name.to_lowercase() } else { name.to_string() };
    let lacking = lacks.more || !lacks.missed.is_empty();
    let missed: HashSet<String> = lacks.missed.iter().filter(|_| !at.keep).map(|name| plain(name)).collect();
    let stays = |name: &str| excluded(name, stays) || !missed.is_empty() && missed.contains(&plain(name));
    let odd = match unpack(&mut zip, &at.fresh, &stays) {
        Ok(odd) => odd,
        Err(e) => {
            let _ = discard(&at.fresh);
            return Err(e).context(t!("The backup is damaged. Your current world was not touched."));
        }
    };

    std::fs::create_dir_all(&at.leaving)?;
    let out = move_all(root, &at.leaving, "", &stays).and_then(|()| relocate(&at.leaving, &at.old));
    if let Err(e) = out.and_then(|()| at.enter()).and_then(|()| settle()) {
        at.undo(&stays).context(t!(
            "It could be neither restored nor undone. Nothing is missing: it will be tried again when the server turns on."
        ))?;
        return Err(e.context(t!("Couldn't restore it. Everything stayed as it was.")));
    }
    Ok(Restored { aside: at.finish(), odd, lacking })
}

/// Extracts the backup to a folder, except what `stays` says: older ones also carried who can join.
/// Returns those that cannot be created on this system.
///
/// The previous content is deleted on finishing, so each file has to be on disk already: with a
/// power cut both would be lost.
fn unpack(zip: &mut ZipArchive<BufReader<File>>, to: &Path, stays: &dyn Fn(&str) -> bool) -> Result<Vec<String>> {
    std::fs::create_dir_all(to)?;
    let (mut odd, mut made) = (vec![], HashSet::new());
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name()?.to_string();
        if entry.is_dir() || stays(&name) {
            continue;
        }
        let Some(path) = local(&name).map(|path| to.join(path)) else {
            odd.push(name);
            continue;
        };
        if let Some(dir) = path.parent()
            && made.insert(dir.to_path_buf())
        {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = File::create(&path)?;
        let (size, done) = (entry.size(), io::copy(&mut entry, &mut out)?);
        ensure!(done == size, t!("Part of {name} is missing."));
        out.sync_all()?;
    }
    Ok(odd)
}

/// Moves everything except what `keep` says, which stays where it is.
fn move_all(from: &Path, to: &Path, at: &str, keep: &dyn Fn(&str) -> bool) -> Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = format!("{at}{}", entry.file_name().to_string_lossy());
        if keep(&name) {
            continue;
        }
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        // A folder goes in one go, unless it leaves something behind or there is already another
        // like it.
        if entry.file_type()?.is_dir() && (target.is_dir() || holds(&path, &name, keep)?) {
            std::fs::create_dir_all(&target)?;
            move_all(&path, &target, &format!("{name}/"), keep)?;
            // If something was left inside, it stays there.
            let _ = std::fs::remove_dir(&path);
        } else {
            relocate(&path, &target)?;
        }
    }
    Ok(())
}

/// Whether there is something inside a folder that stays.
fn holds(dir: &Path, at: &str, keep: &dyn Fn(&str) -> bool) -> Result<bool> {
    let entries = match std::fs::read_dir(dir) {
        // One Windows will not let open can still be moved, and whole it loses nothing.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(false),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let name = format!("{at}/{}", entry.file_name().to_string_lossy());
        if keep(&name) || entry.file_type()?.is_dir() && holds(&entry.path(), &name, keep)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Checks that the name is that of a backup and not just any path.
pub fn path(dir: &Path, file: &str) -> Result<PathBuf> {
    let single = matches!(Path::new(file).components().collect::<Vec<_>>()[..], [Component::Normal(_)]);
    ensure!(single && parse(file, 0).is_some(), t!("That backup doesn't exist."));
    Ok(dir.join(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bonfire-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(root: &Path, file: &str) -> Option<String> {
        std::fs::read_to_string(root.join(file)).ok()
    }

    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 21).unwrap().and_hms_opt(21, 46, 5).unwrap()
    }

    /// A backup of a server with the world in `world`.
    fn copy(root: &Path, dest: &Path, exclude: &[String]) -> Result<Made> {
        let vital = ["**/*.mca", "**/*.mcc", "**/*.dat"].map(String::from);
        let plan = Plan { world: "world", exclude, vital: &vital };
        create(root, dest, &plan, now(), Reason::Manual, "1.21.11", &|_, _| Ok(()))
    }

    /// Goes back to the latest one.
    fn back(dest: &Path, root: &Path, stays: &[String]) -> Result<Restored> {
        restore(&dest.join(&list(dest)[0].file), root, stays, false, &|| Ok(()))
    }

    #[test]
    fn the_last_one_of_the_same_second_is_listed_first() {
        let dir = temp("same-second");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "world");
        let made = [Reason::Safety, Reason::Manual, Reason::Automatic, Reason::Safety, Reason::Safety].map(|reason| {
            let plan = Plan { world: "world", exclude: &[], vital: &[] };
            create(&root, &dest, &plan, now(), reason, "1.21.11", &|_, _| Ok(())).unwrap().file
        });
        let listed: Vec<String> = list(&dest).into_iter().rev().map(|b| b.file).collect();
        assert_eq!(listed, made);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backs_up_and_restores_without_touching_what_is_excluded() {
        let dir = temp("copias");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        let exclude = ["server.jar".to_string(), "logs".into(), "world/session.lock".into()];
        write(&root, "server.jar", "jar");
        write(&root, "logs/latest.log", "log");
        write(&root, "world/session.lock", "x");
        write(&root, "world/level.dat", "good world");
        write(&root, "world/región/r.0.0.mca", &"piece".repeat(5000));
        write(&root, "ops.json", "[]");
        copy(&root, &dest, &exclude).unwrap();

        let all = list(&dest);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].file, "2026-12-21_21-46-05_manual_1.21.11.zip");
        assert_eq!((all[0].at, all[0].reason, all[0].version.as_str()), (now(), Reason::Manual, "1.21.11"));

        write(&root, "world/level.dat", "broken world");
        write(&root, "world/new.dat", "extra");
        write(&root, "plugins/odd.jar", "extra");
        std::fs::remove_file(root.join("ops.json")).unwrap();
        back(&dest, &root, &exclude).unwrap();
        let read = |f: &str| read(&root, f);
        assert_eq!(read("world/level.dat").as_deref(), Some("good world"));
        assert_eq!(read("world/región/r.0.0.mca").map(|t| t.len()), Some(25_000));
        assert_eq!(read("ops.json").as_deref(), Some("[]"));
        assert_eq!((read("world/new.dat"), read("plugins/odd.jar")), (None, None));
        assert_eq!((read("server.jar").as_deref(), read("logs/latest.log").as_deref()), (Some("jar"), Some("log")));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "leaves no folders half done");

        // With a damaged backup nothing is touched.
        let raw = std::fs::read(dest.join(&all[0].file)).unwrap();
        std::fs::write(dest.join(&all[0].file), &raw[..raw.len() / 2]).unwrap();
        assert!(back(&dest, &root, &exclude).is_err());
        assert_eq!(read("world/level.dat").as_deref(), Some("good world"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_backup_brings_back_no_permissions_or_impossible_names() {
        let dir = temp("old-backup");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "today");
        write(&root, "ops.json", "nobody");
        write(&root, "banned-players.json", "Luis");
        // Older ones also carried who can join.
        let name = "2026-12-01_10-00-00_manual_1.21.11.zip";
        let old = [
            ("world/level.dat", "yesterday"),
            ("ops.json", "Luis"),
            ("banned-players.json", "nobody"),
            ("world/datapacks/x/aux.lua", "made on another system"),
        ];
        std::fs::create_dir_all(&dest).unwrap();
        Zip::write(&dest.join(name), |zip| old.iter().try_for_each(|(file, text)| zip.bytes(file, text.as_bytes()))).unwrap();
        let stays = ["ops.json", "banned-players.json"].map(String::from);
        let done = back(&dest, &root, &stays).unwrap();
        let odd = Vec::from_iter(cfg!(windows).then(|| "world/datapacks/x/aux.lua".to_string()));
        assert_eq!(done, Restored { odd, ..Restored::default() });
        let all = ["world/level.dat", "ops.json", "banned-players.json"].map(|f| read(&root, f).unwrap());
        assert_eq!(all, ["yesterday", "nobody", "Luis"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The current content is deleted at the end, so what is not brought back is lost.
    #[cfg(not(windows))]
    #[test]
    fn names_only_windows_forbids_come_back_too() {
        let dir = temp("own-names");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        let files = ["world/level.dat", "world/datapacks/a/aux.lua", "plugins/x/2026-12-24T10:00:00.yml", "plugins/x/what?."];
        files.iter().for_each(|file| write(&root, file, "yesterday"));
        copy(&root, &dest, &[]).unwrap();
        files.iter().for_each(|file| write(&root, file, "today"));
        assert_eq!(back(&dest, &root, &[]).unwrap(), Restored::default());
        for file in files {
            assert_eq!(read(&root, file).as_deref(), Some("yesterday"), "{file}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Restores, over what there is today, a backup with yesterday's world whose zip says that.
    fn over_today(dir: &Path, say: impl FnOnce(&mut Zip) -> Result<()>) -> (PathBuf, Restored) {
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        discard(dir).unwrap();
        for file in ["world/level.dat", "world/data/idle.lock", "plugins/x*.db", "plugins/xyz.db"] {
            if !cfg!(windows) || !file.contains('*') {
                write(&root, file, "today");
            }
        }
        std::fs::create_dir_all(&dest).unwrap();
        let fill = |zip: &mut Zip| {
            zip.bytes("world/level.dat", b"yesterday")?;
            say(zip)
        };
        Zip::write(&dest.join("2026-12-01_10-00-00_manual_26.3.zip"), fill).unwrap();
        let done = back(&dest, &root, &[]).unwrap();
        assert_eq!(read(&root, "world/level.dat").as_deref(), Some("yesterday"));
        (root, done)
    }

    #[test]
    fn what_a_backup_says_it_lacks_stays_where_it_is() {
        let dir = temp("lacks");
        let said = ["world/data/idle.lock", "plugins/x*.db", "plugins/gone.db"].map(String::from);
        let (root, done) = over_today(&dir, |zip| zip.lacks(&said));
        assert_eq!(done, Restored { lacking: true, ..Restored::default() });
        assert_eq!(read(&root, "world/data/idle.lock").as_deref(), Some("today"));
        // A name is a name, even if it has an asterisk.
        assert_eq!((root.join("plugins/x*.db").exists(), root.join("plugins/xyz.db").exists()), (!cfg!(windows), false));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "leaves no folders half done");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The comment of a zip holds 64 KB. Without knowing which ones, nothing is deleted.
    #[test]
    fn if_it_lacks_too_many_everything_is_set_aside() {
        let dir = temp("lacks-many");
        let many: Vec<String> = (0..5000).map(|n| format!("plugins/map/{n}.db")).collect();
        let (root, done) = over_today(&dir, |zip| zip.lacks(&many));
        assert!(done.lacking && !root.join("world/data").exists());
        assert_eq!(read(&done.aside.unwrap(), "world/data/idle.lock").as_deref(), Some("today"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_comment_that_is_not_ours_changes_nothing() {
        let dir = temp("comments");
        let ours = serde_json::to_vec(&Lacks { missed: vec!["world/data/idle.lock".into()], more: false }).unwrap();
        for comment in [&b""[..], b"Made with another program", b"{}", b"[1]", b"\xff\x00", &ours[..ours.len() - 3]] {
            let (root, done) = over_today(&dir, |zip| Ok(zip.out.set_raw_comment(comment.into())?));
            assert_eq!((done, root.join("world/data").exists()), (Restored::default(), false), "{comment:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn previous_content_can_be_set_aside_and_a_bad_end_undone() {
        let dir = temp("aside");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "yesterday");
        copy(&root, &dest, &[]).unwrap();
        write(&root, "world/level.dat", "today");
        let archive = dest.join(&list(&dest)[0].file);
        let error = restore(&archive, &root, &[], false, &|| anyhow::bail!("It could not be written down.")).unwrap_err();
        assert_eq!(crate::explain(&error), "Couldn't restore it. Everything stayed as it was. It could not be written down.");
        assert_eq!(read(&root, "world/level.dat").as_deref(), Some("today"));

        let aside = restore(&archive, &root, &[], true, &|| Ok(())).unwrap().aside.unwrap();
        assert_eq!(read(&root, "world/level.dat").as_deref(), Some("yesterday"));
        assert_eq!(read(&aside, "world/level.dat").as_deref(), Some("today"));
        assert!(aside.file_name().unwrap().to_string_lossy().starts_with("antes-"), "{aside:?}");
        // Nobody deletes it afterwards.
        back(&dest, &root, &[]).unwrap();
        assert!(aside.is_dir() && std::fs::read_dir(&dir).unwrap().count() == 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Changing modpack changes the configuration, and the world is already saved.
    #[test]
    fn knows_whether_a_world_or_only_the_configuration_changed() {
        let dir = temp("fingerprint");
        let print = || print(&dir, &["mods".into()], "world").unwrap().unwrap();
        // The second is from an add-on, and the third is missing its main file.
        for file in ["world/level.dat", "mines/level.dat", "world_nether/DIM-1/r.0.0.mca", "config/a.toml", "mods/a.jar"] {
            write(&dir, file, "1");
        }
        let first = print();
        write(&dir, "mods/a.jar", "another mod");
        assert_eq!(print(), first);
        write(&dir, "config/a.toml", "another configuration");
        let second = print();
        assert!(second.all != first.all && second.worlds == first.worlds);
        for file in ["world/r.0.0.mca", "mines/r.0.0.mca", "world_nether/DIM-1/r.0.0.mca"] {
            let before = print();
            write(&dir, file, "more blocks");
            assert!(print().worlds != before.worlds, "{file}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_its_world_there_is_no_backup() {
        let dir = temp("no-world");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "realm");
        write(&root, "config/a.toml", "x");
        let error = copy(&root, &dest, &["world".into()]).unwrap_err();
        assert!(error.to_string().contains("would go without the world"), "{error}");
        assert!(list(&dest).is_empty());
        // One that has no world yet can still be saved.
        std::fs::remove_dir_all(root.join("world")).unwrap();
        copy(&root, &dest, &[]).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows does not let what another program locked be read.
    #[cfg(windows)]
    #[test]
    fn a_foreign_file_does_not_stop_the_backup_a_world_one_does() {
        let dir = temp("locked");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        for file in ["plugins/x.mv.db", "world/data/idle.lock", "world/region/r.0.0.mca", "world/level.dat"] {
            write(&root, file, "something");
        }
        let hold = |file: &str| {
            let held = File::options().read(true).write(true).open(root.join(file)).unwrap();
            held.lock().unwrap();
            held
        };
        let others = ["plugins/x.mv.db", "world/data/idle.lock"].map(hold);
        // The antivirus lets go of it soon.
        let brief = hold("world/region/r.0.0.mca");
        let waiting = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            drop(brief);
        });
        assert_eq!(copy(&root, &dest, &[]).unwrap().missed, ["plugins/x.mv.db", "world/data/idle.lock"]);
        waiting.join().unwrap();
        let mut zip = ZipArchive::new(File::open(dest.join(&list(&dest)[0].file)).unwrap()).unwrap();
        let mut names: Vec<String> = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["world/level.dat", "world/region/r.0.0.mca"], "no leftovers of the ones that were not read");
        let mut text = String::new();
        zip.by_name("world/region/r.0.0.mca").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "something");

        // A very large chunk goes in its own file, and an add-on may have more worlds.
        for file in ["world/region/c.1.1.mcc", "arena/level.dat", "arena/region/r.0.0.mca"] {
            write(&root, file, "something");
        }
        let mut held = Vec::from(["arena/region/r.0.0.mca", "world/region/c.1.1.mcc"].map(hold));
        for file in ["arena/region/r.0.0.mca", "world/region/c.1.1.mcc"] {
            let error = format!("{:#}", copy(&root, &dest, &[]).unwrap_err());
            assert!(error.contains(&format!("{file}, which is part of the world")), "{error}");
            held.remove(0);
        }
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 1, "leaves no backup half done");
        drop(others);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    fn link(at: &Path, to: &Path) {
        let mut link = std::process::Command::new("cmd");
        assert!(link.args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success());
    }

    /// With the disk disconnected, its folder is still there and leads nowhere.
    #[cfg(windows)]
    fn unplug(at: &Path) {
        let _ = std::fs::remove_dir(at);
        let nowhere = at.with_extension("none");
        std::fs::create_dir_all(&nowhere).unwrap();
        link(at, &nowhere);
        std::fs::remove_dir(&nowhere).unwrap();
    }

    /// A broken link does not always let itself be deleted.
    #[cfg(windows)]
    fn unlink(at: &Path) {
        std::fs::create_dir_all(at.with_extension("none")).unwrap();
        std::fs::remove_dir(at).unwrap();
        std::fs::remove_dir(at.with_extension("none")).unwrap();
    }

    /// A backup without the world would look fine until the day it was needed.
    #[cfg(windows)]
    #[test]
    fn without_the_world_disk_there_is_no_backup() {
        let dir = temp("no-disk");
        let (root, dest, far) = (dir.join("servidor"), dir.join("copias"), dir.join("another-disk"));
        for file in ["level.dat", "region/r.0.0.mca", "region/r.1.0.mca"] {
            write(&far, file, "piece");
        }
        write(&root, "a.txt", "something");
        link(&root.join("world"), &far);
        let vital = ["**/*.mca", "**/*.dat"].map(String::from);
        let plan = Plan { world: "world", exclude: &[], vital: &vital };
        let first = Cell::new(true);
        let halfway = |_: u64, _: u64| {
            if first.replace(false) {
                unplug(&root.join("world"));
            }
            Ok(())
        };
        let error = format!("{:#}", create(&root, &dest, &plan, now(), Reason::Manual, "26.3", &halfway).unwrap_err());
        assert!(error.contains("world/level.dat, which is part of the world"), "{error}");
        let error = copy(&root, &dest, &[]).unwrap_err().to_string();
        assert!(error.contains("“world” can't be opened"), "{error}");
        assert!(print(&root, &[], "world").is_err() && list(&dest).is_empty());

        // About what is not part of the world, knowing that is enough.
        unlink(&root.join("world"));
        link(&root.join("world"), &far);
        unplug(&root.join("mapas"));
        assert_eq!(copy(&root, &dest, &[]).unwrap().missed, ["mapas"]);
        unlink(&root.join("mapas"));
        std::fs::remove_dir(root.join("world")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder Windows will not even let open.
    #[cfg(windows)]
    #[test]
    fn what_will_not_open_is_set_aside_whole() {
        let dir = temp("closed");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "yesterday");
        write(&root, "plugins/closed/data.txt", "someone's");
        let rights = |at: &Path, args: &[&str]| {
            assert!(std::process::Command::new("icacls").arg(at).args(args).output().unwrap().status.success());
        };
        rights(&root.join("plugins/closed"), &["/deny", "*S-1-1-0:(RD)"]);
        if std::fs::read_dir(root.join("plugins/closed")).is_ok() {
            // An administrator opens it anyway from Git Bash, which grants itself the backup
            // permission.
            rights(&root.join("plugins/closed"), &["/remove:d", "*S-1-1-0"]);
            return std::fs::remove_dir_all(&dir).unwrap();
        }
        assert_eq!(copy(&root, &dest, &[]).unwrap().missed, ["plugins/closed"]);
        write(&root, "world/level.dat", "today");
        let aside = restore(&dest.join(&list(&dest)[0].file), &root, &[], true, &|| Ok(())).unwrap().aside.unwrap();
        rights(&aside.join("plugins/closed"), &["/remove:d", "*S-1-1-0"]);
        assert_eq!(read(&aside, "plugins/closed/data.txt").as_deref(), Some("someone's"));
        assert_eq!(
            (read(&aside, "world/level.dat").as_deref(), read(&root, "world/level.dat").as_deref()),
            (Some("today"), Some("yesterday"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Some people keep the world on another disk, with a link in its place.
    #[cfg(windows)]
    #[test]
    fn a_world_on_another_disk_is_saved_too() {
        let dir = temp("link");
        let (root, dest, far) = (dir.join("servidor"), dir.join("copias"), dir.join("another-disk"));
        write(&far, "level.dat", "yesterday");
        write(&far, "region/r.0.0.mca", "piece");
        write(&root, "server.properties", "level-name=world");
        link(&root.join("world"), &far);
        copy(&root, &dest, &[]).unwrap();
        write(&far, "level.dat", "today");
        back(&dest, &root, &[]).unwrap();
        assert_eq!(read(&root, "world/level.dat").as_deref(), Some("yesterday"));
        assert_eq!(read(&root, "world/region/r.0.0.mca").as_deref(), Some("piece"));
        assert_eq!(read(&far, "level.dat").as_deref(), Some("today"), "what is outside is not deleted");
        assert!(far.join("region/r.0.0.mca").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file open in another program prevents moving it on Windows.
    #[cfg(windows)]
    #[test]
    fn if_it_cannot_restore_it_goes_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp("lock");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        let files = ["a.txt", "world/data/a.dat", "world/level.dat", "world/region/r.mca", "z.txt"];
        files.iter().for_each(|file| write(&root, file, "old"));
        copy(&root, &dest, &[]).unwrap();
        files.iter().for_each(|file| write(&root, file, "now"));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(root.join("world/level.dat")).unwrap();
        let error = back(&dest, &root, &[]).unwrap_err();
        assert!(format!("{error:#}").contains("Everything stayed as it was"), "{error:#}");
        drop(lock);
        for file in files {
            assert_eq!(std::fs::read_to_string(root.join(file)).unwrap(), "now", "{file}");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Each row is how the folders look if the PC shuts down at that moment.
    #[test]
    fn a_cut_off_restore_is_finished_or_undone() {
        let dir = temp("cut");
        let root = dir.join("servidor");
        for (when, folders, expected, finished) in [
            ("taking the backup out of the zip", &[("servidor", "ab"), ("servidor.restaurando", "a")][..], "now", false),
            (
                "taking out what is there now",
                &[("servidor", "b"), ("servidor.saliendo", "a"), ("servidor.restaurando", "ab")],
                "now",
                false,
            ),
            (
                "putting in what the backup has",
                &[("servidor", "a"), ("servidor.cambiado", "ab"), ("servidor.restaurando", "b")],
                "backup",
                true,
            ),
            ("deleting what is left over", &[("servidor", "ab"), ("servidor.cambiado", "b")], "backup", false),
        ] {
            std::fs::remove_dir_all(&dir).unwrap();
            for (folder, files) in folders {
                // The server folder holds what it should by that step.
                let from_copy = *folder == "servidor.restaurando" || *folder == "servidor" && expected == "backup";
                for file in files.chars() {
                    write(&dir.join(folder), &format!("world/{file}.dat"), if from_copy { "backup" } else { "now" });
                }
            }
            assert_eq!(recover(&root).unwrap(), finished, "{when}");
            for file in ["a", "b"] {
                assert_eq!(std::fs::read_to_string(root.join(format!("world/{file}.dat"))).unwrap(), expected, "{when}");
            }
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "{when}: leaves no folders half done");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn manual_ones_are_not_deleted_on_their_own() {
        let make = |minute: u32, reason| {
            let at = now().date().and_hms_opt(10, minute, 0).unwrap();
            Backup { file: format!("{minute}"), at, reason, version: "1.21.11".into(), size: 1 }
        };
        let mut all: Vec<Backup> = (0..6).map(|m| make(m, Reason::Automatic)).collect();
        all.extend((10..14).map(|m| make(m, Reason::Manual)));
        all.sort_by_key(|b| std::cmp::Reverse(b.at));
        let gone: Vec<&str> = surplus(&all, 4, now()).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["1", "0"]);
        assert_eq!(surplus(&all, 0, now()).len(), 5, "at least one always stays");
    }

    #[test]
    fn a_clock_set_ahead_does_not_push_out_the_good_ones() {
        let make = |days: i64, version: &str| {
            let at = now() - TimeDelta::days(days);
            Backup { file: format!("{days}"), at, reason: Reason::Automatic, version: version.into(), size: 1 }
        };
        // The list arrives with next year's one first.
        let all: Vec<Backup> = [-365, 0, 1, 2, 3].map(|days| make(days, "1.21.11")).into();
        let gone: Vec<&str> = surplus(&all, 3, now()).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["3", "-365"]);
        // The last one of each version is the only way back to it.
        let all: Vec<Backup> = [(0, "26.3"), (1, "26.3"), (8, "1.21.11"), (9, "1.21.11")].map(|(d, v)| make(d, v)).into();
        let gone: Vec<&str> = surplus(&all, 1, now()).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["1", "9"]);
    }

    #[test]
    fn after_many_trials_it_is_as_it_was_before_starting() {
        let make = |days: i64, minute: u32| {
            let at = (now() - TimeDelta::days(days)).date().and_hms_opt(10, minute, 0).unwrap();
            Backup { file: format!("{days}-{minute}"), at, reason: Reason::Safety, version: "1.21.11".into(), size: 1 }
        };
        let all: Vec<Backup> =
            [(0, 5), (0, 4), (0, 3), (0, 2), (0, 1), (3, 2), (3, 1), (9, 1)].map(|(days, minute)| make(days, minute)).into();
        let gone: Vec<&str> = surplus(&all, 1, now()).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["0-2", "3-2", "9-1"]);
    }

    #[test]
    fn mods_and_locks_stay_where_they_are() {
        let dir = temp("patterns");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        let exclude: Vec<String> = ["libraries", "*.jar", "mods/*.jar", "**/session.lock"].map(String::from).into();
        write(&root, "mods/tacz.jar", "mod");
        write(&root, "mods/notes/readme.txt", "good");
        write(&root, "config/mod/inside.jar", "good");
        write(&root, "libraries/a/b.jar", "library");
        write(&root, "forge-1.20.1.jar", "jar");
        write(&root, "realm/session.lock", "x");
        write(&root, "worlds/island/session.lock", "x");
        copy(&root, &dest, &exclude).unwrap();
        assert_eq!(contents(&root, &exclude).unwrap(), ["config/mod/inside.jar", "mods/notes/readme.txt"]);

        write(&root, "mods/notes/readme.txt", "broken");
        write(&root, "mods/new.jar", "another mod");
        write(&root, "mods/loose.toml", "extra");
        back(&dest, &root, &exclude).unwrap();
        let read = |f: &str| read(&root, f);
        assert_eq!(read("mods/notes/readme.txt").as_deref(), Some("good"));
        assert_eq!((read("mods/tacz.jar").as_deref(), read("mods/new.jar").as_deref()), (Some("mod"), Some("another mod")));
        assert_eq!((read("realm/session.lock").as_deref(), read("mods/loose.toml")), (Some("x"), None));
        assert_eq!(read("libraries/a/b.jar").as_deref(), Some("library"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_accepts_backup_names() {
        let dir = Path::new("copias");
        assert!(path(dir, "2026-12-21_21-46-05_manual_1.21.11.zip").is_ok());
        for bad in
            ["../x.zip", "..\\2026-12-21_21-46-05_manual_1.zip", "another.zip", "", "C:\\x.zip", "ñandúes-very-long-x_y_z.zip"]
        {
            assert!(path(dir, bad).is_err(), "{bad}");
        }
    }
}
