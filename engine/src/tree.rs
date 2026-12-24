//! A folder or a zip seen the same way: files with their path, which can be read and copied.

use crate::files::{self, local, odd};
use anyhow::{Context, Result, ensure};
use i18n::t;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use zip::ZipArchive;

pub struct Tree {
    /// Paths with `/` and the size of each file.
    pub files: BTreeMap<String, u64>,
    /// Links to a place that is not there right now, such as an unplugged drive.
    pub broken: Vec<String>,
    from: From,
}

enum From {
    Folder(PathBuf),
    /// With the location of each file. Inside it may be named differently: some programs write
    /// paths with `\`, and many put them all in one folder.
    Zip(Mutex<ZipArchive<BufReader<File>>>, HashMap<String, usize>),
}

/// With more than this, the wrong folder was surely chosen.
pub(crate) const MOST: usize = 1_000_000;
pub(crate) const DEEPEST: usize = 40;

/// Folders that are part of the content even when they come alone.
const OWN: [&str; 6] = ["mods", "plugins", "config", "world", "servidor", "overrides"];

fn walk(dir: &Path, at: &str, depth: usize, out: &mut BTreeMap<String, u64>, broken: &mut Vec<String>) -> Result<()> {
    ensure!(out.len() < MOST && depth < DEEPEST, t!("There are too many files there. Choose the server's folder."));
    for entry in std::fs::read_dir(dir).with_context(|| t!("Couldn't read {path}", path = dir.display()))? {
        let entry = entry?;
        let name = format!("{at}{}", entry.file_name().to_string_lossy());
        // A link to another drive counts as whatever is on the other side.
        let linked = entry.file_type()?.is_symlink();
        match if linked { std::fs::metadata(entry.path()) } else { entry.metadata() } {
            Ok(info) if info.is_dir() => walk(&entry.path(), &format!("{name}/"), depth + 1, out, broken)?,
            Ok(info) => _ = out.insert(name, info.len()),
            Err(_) => broken.push(name),
        }
    }
    Ok(())
}

impl Tree {
    pub fn open(path: &Path) -> Result<Tree> {
        let mut files = BTreeMap::new();
        if path.is_dir() {
            let mut broken = vec![];
            walk(path, "", 0, &mut files, &mut broken)?;
            return Ok(Tree { files, broken, from: From::Folder(path.into()) });
        }
        let file = File::open(path).with_context(|| t!("Couldn't open {path}", path = path.display()))?;
        let mut zip = ZipArchive::new(BufReader::new(file)).context(t!("That file is not a zip, or it is damaged."))?;
        ensure!(zip.len() < MOST, t!("That file has too many files inside."));
        let mut places = HashMap::new();
        for i in 0..zip.len() {
            let entry = zip.by_index_raw(i)?;
            let name = entry.name()?.replace('\\', "/");
            let folder = entry.is_dir() || name.ends_with('/') || name.ends_with("/.");
            if !folder && !name.starts_with("__MACOSX/") {
                files.insert(name.clone(), entry.size());
                places.insert(name, i);
            }
        }
        let first = files.keys().next().and_then(|f| f.split_once('/')).map(|(folder, _)| format!("{folder}/"));
        let base = first.filter(|b| files.keys().all(|f| f.starts_with(b)) && !OWN.contains(&b.trim_end_matches('/')));
        let cut = base.map_or(0, |b| b.len());
        Ok(Tree {
            files: files.into_iter().map(|(name, size)| (name[cut..].to_string(), size)).collect(),
            broken: vec![],
            from: From::Zip(Mutex::new(zip), places.into_iter().map(|(name, i)| (name[cut..].to_string(), i)).collect()),
        })
    }

    pub fn folder(&self) -> Option<&Path> {
        match &self.from {
            From::Folder(path) => Some(path),
            From::Zip(..) => None,
        }
    }

    pub fn has(&self, file: &str) -> bool {
        self.files.contains_key(file)
    }

    /// What it is really called: Windows finds `World` even if `world` is asked for.
    pub fn real(&self, file: &str) -> Option<&str> {
        let same = || self.files.keys().find(|name| cfg!(windows) && files::same_name(name, file));
        self.files.get_key_value(file).map(|(name, _)| name).or_else(same).map(String::as_str)
    }

    /// What is inside `folder/`, with the path from there.
    pub fn under<'a>(&'a self, folder: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        let start = format!("{folder}/");
        let from = self.files.range(start.clone()..).map(|(name, _)| name.as_str());
        from.map_while(move |name| name.strip_prefix(start.as_str()))
    }

    /// The size of what `place` would take. A maliciously made file can claim any size.
    pub fn weigh(&self, place: &dyn Fn(&str) -> bool) -> u64 {
        let sizes = self.files.iter().filter(|(name, _)| place(name)).map(|(_, size)| *size);
        sizes.fold(0, u64::saturating_add)
    }

    /// `None` if it is not there or is larger than `limit`.
    pub fn bytes(&self, file: &str, limit: u64) -> Option<Vec<u8>> {
        self.files.get(file).filter(|size| **size <= limit)?;
        match &self.from {
            From::Folder(root) => std::fs::read(root.join(file)).ok(),
            From::Zip(zip, places) => {
                let mut out = vec![];
                let mut zip = zip.lock().unwrap();
                let entry = zip.by_index(*places.get(file)?).ok()?;
                entry.take(limit).read_to_end(&mut out).ok()?;
                Some(out)
            }
        }
    }

    pub fn text(&self, file: &str) -> Option<String> {
        self.bytes(file, 4 << 20).map(|raw| files::text(&raw))
    }

    /// Copies what `place` says and where it says, with a path relative to `to`. `on` receives each
    /// file's bytes. Returns the ones this system does not allow creating.
    pub fn copy(&self, to: &Path, place: &dyn Fn(&str) -> Option<String>, on: &dyn Fn(u64)) -> Result<Vec<String>> {
        let (mut made, mut left) = (HashSet::new(), vec![]);
        for (name, size) in &self.files {
            let Some(target) = place(name) else { continue };
            if odd(&target) {
                left.push(target);
                continue;
            }
            let target = to.join(local(&target).with_context(|| t!("It has a file with a strange path: {name}"))?);
            if let Some(dir) = target.parent()
                && made.insert(dir.to_path_buf())
            {
                std::fs::create_dir_all(dir)?;
            }
            let copy = || -> Result<u64> {
                match &self.from {
                    From::Folder(root) => {
                        let done = std::fs::copy(root.join(name), &target)?;
                        files::open_up(&target)?;
                        Ok(done)
                    }
                    From::Zip(zip, places) => {
                        let mut zip = zip.lock().unwrap();
                        let entry = zip.by_index(places[name])?;
                        let mut out = BufWriter::new(File::create(&target)?);
                        // A maliciously made one can give more than it claims. And without reaching
                        // the end, it is not checked that it came whole.
                        let done = io::copy(&mut entry.take(size.saturating_add(1)), &mut out)?;
                        ensure!(done == *size, t!("It's not the size it says: that file is damaged."));
                        out.into_inner().map_err(|e| e.into_error())?;
                        Ok(done)
                    }
                }
            };
            on(copy().with_context(|| t!("Couldn't copy {name}"))?);
        }
        Ok(left)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    pub fn temp(name: &str) -> PathBuf {
        // With the same name in two tests, one would delete what the other is using.
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("bonfire-{name}-{}-{made}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn put(root: &Path, file: &str, body: impl AsRef<[u8]>) {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(io::Cursor::new(vec![]));
        for (name, body) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn a_zip_and_a_folder_give_the_same() {
        let dir = temp("tree");
        let files: [(&str, &[u8]); 4] =
            [("server.properties", b"a=1"), ("mods/one.jar", b"1"), ("mods/two.jar", b"22"), ("mods-old/x.jar", b"3")];
        files.iter().for_each(|(name, body)| put(&dir.join("folder"), name, body));
        let nested: Vec<(String, &[u8])> = files.iter().map(|(n, b)| (format!("My Pack v1/{n}"), *b)).collect();
        let nested: Vec<(&str, &[u8])> = nested.iter().map(|(n, b)| (n.as_str(), *b)).collect();
        put(&dir, "pack.zip", zip(&nested));
        for path in [dir.join("folder"), dir.join("pack.zip")] {
            let tree = Tree::open(&path).unwrap();
            assert_eq!(tree.files.values().sum::<u64>(), 7);
            assert_eq!(tree.under("mods").collect::<Vec<_>>(), ["one.jar", "two.jar"]);
            assert_eq!((tree.text("server.properties").as_deref(), tree.has("nothing")), (Some("a=1"), false));
            let out = dir.join("out");
            tree.copy(&out, &|n| n.strip_prefix("mods/").map(|n| format!("m/{n}")), &|_| {}).unwrap();
            assert_eq!(std::fs::read(out.join("m/two.jar")).unwrap(), b"22");
            assert!(!out.join("server.properties").exists());
            std::fs::remove_dir_all(&out).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows PowerShell writes paths with `\`, and on Linux a file can be named in ways Windows
    /// does not allow.
    #[test]
    fn a_zip_from_another_program_opens_just_the_same() {
        let dir = temp("other-slashes");
        put(&dir, "pack.zip", zip(&[("My Pack\\mods\\one.jar", b"1"), ("My Pack\\config\\aux.toml", b"22")]));
        let tree = Tree::open(&dir.join("pack.zip")).unwrap();
        assert_eq!(tree.files.keys().collect::<Vec<_>>(), ["config/aux.toml", "mods/one.jar"]);
        assert_eq!(tree.bytes("mods/one.jar", 9).as_deref(), Some(&b"1"[..]));
        let left = tree.copy(&dir.join("out"), &|n| Some(n.into()), &|_| {}).unwrap();
        let odd = Vec::from_iter(cfg!(windows).then_some("config/aux.toml"));
        assert_eq!(left, odd);
        assert_eq!(dir.join("out/config/aux.toml").is_file(), !cfg!(windows));
        assert_eq!(std::fs::read(dir.join("out/mods/one.jar")).unwrap(), b"1");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Duplicating a server or bringing it from another folder.
    #[cfg(not(windows))]
    #[test]
    fn names_only_windows_forbids_are_copied_too() {
        let dir = temp("own-names");
        let files = ["world/datapacks/a/aux.lua", "plugins/x/2026-12-24T10:00:00.yml", "plugins/x/what?."];
        files.iter().for_each(|file| put(&dir.join("from"), file, "something"));
        let left = Tree::open(&dir.join("from")).unwrap().copy(&dir.join("to"), &|n| Some(n.into()), &|_| {}).unwrap();
        assert!(left.is_empty(), "{left:?}");
        for file in files {
            assert_eq!(std::fs::read_to_string(dir.join("to").join(file)).unwrap(), "something", "{file}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows makes a file `ops.json` when asked for `ops.json/.`, whoever looks at the name does not
    /// see it, and the folders of some programs are written like that.
    #[test]
    fn what_ends_in_a_dot_is_a_folder() {
        let dir = temp("dot");
        put(&dir, "pack.zip", zip(&[("ops.json/.", b"1"), ("mods/.", b""), ("mods/one.jar", b"22"), (".mixin", b"3")]));
        let tree = Tree::open(&dir.join("pack.zip")).unwrap();
        assert_eq!(tree.files.keys().collect::<Vec<_>>(), [".mixin", "mods/one.jar"]);
        assert!(tree.copy(&dir.join("out"), &|n| Some(n.into()), &|_| {}).unwrap().is_empty());
        assert_eq!(std::fs::read(dir.join("out/mods/one.jar")).unwrap(), b"22");
        assert!(!dir.join("out/ops.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_only_and_damaged_files_do_not_pass_alike() {
        let dir = temp("read-only");
        put(&dir.join("from"), "world/level.dat", "realm");
        let path = dir.join("from/world/level.dat");
        let mut rights = path.metadata().unwrap().permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&path, rights).unwrap();
        Tree::open(&dir.join("from")).unwrap().copy(&dir.join("a"), &|n| Some(n.into()), &|_| {}).unwrap();
        let locked = |path: &Path| path.metadata().unwrap().permissions().readonly();
        assert!(!locked(&dir.join("a/world/level.dat")) && locked(&path), "the original stays as it was");
        std::fs::write(dir.join("a/world/level.dat"), "it can be saved").unwrap();
        files::open_up(&path).unwrap();

        // With a different checksum, it is not what was saved.
        let mut raw = zip(&[("a.txt", b"hello hello hello")]);
        let list = raw.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        raw[list + 16] ^= 0xff;
        put(&dir, "broken.zip", raw);
        let error = Tree::open(&dir.join("broken.zip")).unwrap().copy(&dir.join("b"), &|n| Some(n.into()), &|_| {});
        assert!(format!("{:#}", error.unwrap_err()).contains("Couldn't copy a.txt"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_zip_does_not_write_outside_its_place() {
        let dir = temp("outside");
        put(&dir, "bad.zip", zip(&[("a.txt", b"good"), ("../../outside.txt", b"bad")]));
        let tree = Tree::open(&dir.join("bad.zip")).unwrap();
        assert!(tree.copy(&dir.join("one/two"), &|n| Some(n.into()), &|_| {}).is_err());
        assert!(!dir.join("outside.txt").exists());
        put(&dir, "nothing.zip", "this is not a zip");
        assert!(Tree::open(&dir.join("nothing.zip")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
