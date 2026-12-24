//! The worlds already on the PC, to carry on with them with friends: single-player ones, another
//! server's or a downloaded map.

use crate::backup::reachable;
use crate::nbt::{Leaf, leaves, unpack};
use crate::tree::Tree;
use crate::version::Version;
use anyhow::{Context, Result, bail, ensure};
use i18n::t;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    /// Its folder, or the .zip it comes in.
    pub folder: PathBuf,
    pub name: String,
    /// Which instance or server it is from. Empty if it is in the usual place.
    pub place: String,
    pub version: Option<String>,
    /// Milliseconds since 1970.
    pub last_played: i64,
    /// Which mod loader it was played with, if any.
    pub brand: Option<&'static str>,
    /// The game rules it was saved with.
    pub rules: BTreeMap<String, String>,
    /// The mode, the difficulty and whether there is only one life, as a server would write it in
    /// its properties file.
    pub lines: BTreeMap<String, String>,
}

pub(crate) const LEVEL: &str = "level.dat";
/// Since 26.1 the game rules go in their own file.
const RULES: &str = "data/minecraft/game_rules.dat";

/// Up to 26.1, Paper keeps the Nether and the End next to the world and not inside it.
const ASIDE: [&str; 2] = ["_nether", "_the_end"];
/// What is taken from those folders: the rest is repeated in the main one.
const SPACES: [&str; 3] = ["DIM-1", "DIM1", "dimensions"];

/// What it was played with, as each one presents itself.
const BRANDS: [(&str, &str); 4] = [("fabric", "Fabric"), ("forge", "Forge"), ("neoforge", "NeoForge"), ("quilt", "Quilt")];
const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];
const MODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];

impl World {
    /// A world cannot be opened in a version older than its own.
    pub fn fits(&self, version: &str) -> bool {
        match (self.version.as_deref().and_then(Version::parse), Version::parse(version)) {
            (Some(world), Some(server)) => world <= server,
            _ => true,
        }
    }

    /// Notes a value from `level.dat`, if it is one of the needed ones.
    fn learn(&mut self, path: &[String], leaf: Leaf) {
        let path: Vec<&str> = match path {
            [data, rest @ ..] if data == "Data" && rest.len() < 3 => rest.iter().map(String::as_str).collect(),
            _ => return,
        };
        let pick = |names: [&str; 4], at: i32| Some(names.get(usize::try_from(at).ok()?)?.to_string());
        let (key, value) = match (&path[..], leaf) {
            (["LastPlayed"], Leaf::Long(at)) => return self.last_played = at,
            (["LevelName"], Leaf::Text(name)) if !name.trim().is_empty() => return self.name = name,
            (["Version", "Name"], Leaf::Text(name)) => return self.version = Some(name),
            (["ServerBrands", _], Leaf::Text(told)) => {
                let known = BRANDS.iter().find(|(id, _)| told.eq_ignore_ascii_case(id));
                return self.brand = known.map(|(_, name)| *name).or(self.brand);
            }
            (["GameRules" | "game_rules", name], leaf) => return self.rule(name, leaf),
            // Up to 26.1 it goes by a number; after that, by its name.
            (["Difficulty"], Leaf::Byte(at)) => ("difficulty", pick(DIFFICULTIES, at.into())),
            (["difficulty_settings", "difficulty"], Leaf::Text(name)) => ("difficulty", Some(name)),
            (["hardcore"] | ["difficulty_settings", "hardcore"], Leaf::Byte(on)) => ("hardcore", Some((on != 0).to_string())),
            (["GameType"], Leaf::Int(at)) => ("gamemode", pick(MODES, at)),
            _ => return,
        };
        if let Some(value) = value {
            self.lines.insert(key.into(), value);
        }
    }

    /// Up to 1.21.10 they were all saved as text; after that, each with its type and with
    /// `minecraft:` in front.
    fn rule(&mut self, name: &str, leaf: Leaf) {
        let value = match leaf {
            Leaf::Byte(on) => (on != 0).to_string(),
            Leaf::Int(many) => many.to_string(),
            Leaf::Text(text) => text,
            Leaf::Long(_) | Leaf::Float(_) => return,
        };
        self.rules.insert(name.trim_start_matches("minecraft:").into(), value);
    }
}

/// Where the usual launcher keeps them.
pub fn saves() -> Option<PathBuf> {
    if cfg!(windows) {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join(".minecraft").join("saves"))
    } else if cfg!(target_os = "macos") {
        Some(std::env::home_dir()?.join("Library/Application Support/minecraft/saves"))
    } else {
        Some(std::env::home_dir()?.join(".minecraft").join("saves"))
    }
}

/// The ones in a folder, from most recently played to oldest.
pub fn under(saves: &Path) -> Vec<World> {
    let entries = std::fs::read_dir(saves).into_iter().flatten().flatten();
    let mut worlds: Vec<World> = entries.filter_map(|e| read(&e.path()).ok()).collect();
    worlds.sort_by_key(|w| std::cmp::Reverse(w.last_played));
    worlds
}

/// While it has it open, Minecraft locks that file.
#[cfg(not(target_os = "linux"))]
pub(crate) fn in_use(folder: &Path) -> bool {
    let lock = File::options().write(true).open(folder.join("session.lock"));
    lock.is_ok_and(|file| file.try_lock().is_err())
}

/// While it has it open, Minecraft locks that file. Linux has two kinds of lock that do not see each
/// other, and Java takes the one Rust does not ask about.
///
/// It only asks to share it, which collides with whoever has it for themselves and for which reading
/// is enough: a server may belong to another user. And on a network disk, where both kinds do see
/// each other, the first question does not get in the way of the second.
#[cfg(target_os = "linux")]
pub(crate) fn in_use(folder: &Path) -> bool {
    use rustix::{fs, io::Errno};
    use std::fs::TryLockError;
    // Any other error is a disk without locks, and says nothing about who has it open.
    File::open(folder.join("session.lock")).is_ok_and(|file| {
        matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock))
            || matches!(fs::fcntl_lock(&file, fs::FlockOperation::NonBlockingLockShared), Err(Errno::AGAIN | Errno::ACCESS))
    })
}

/// Copied while being written, it would come out with parts from two moments.
pub(crate) fn check_closed(folder: &Path, name: &str) -> Result<()> {
    ensure!(!in_use(folder), t!("“{name}” is open. Leave that world, or turn off its server, so all of it can be copied."));
    Ok(())
}

pub fn read(folder: &Path) -> Result<World> {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    from(folder, &name, &|file| std::fs::read(folder.join(file)).ok())
}

/// `name` is the one it takes if there is no other inside, and `file` gives what is in one of the
/// world's files.
pub(crate) fn from(folder: &Path, name: &str, file: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<World> {
    let mut world = World { folder: folder.into(), name: name.into(), ..World::default() };
    let level = file(LEVEL).context(t!("Couldn't read level.dat"))?;
    let read = |raw: &[u8], on: &mut dyn FnMut(&[String], Leaf)| leaves(&unpack(raw)?, on);
    read(&level, &mut |path, leaf| world.learn(path, leaf)).context(t!("Its level.dat file makes no sense"))?;
    if let Some(raw) = file(RULES) {
        // The rule names are not confused with anything, at whatever level they are. And if it
        // cannot be understood, the world can be carried on just the same.
        let _ = read(&raw, &mut |path, leaf| match path.last() {
            Some(name) if name != "DataVersion" => world.rule(name, leaf),
            _ => {}
        });
    }
    Ok(world)
}

/// A world chosen by hand: its folder, the one containing it or a map as a .zip.
pub fn open(path: &Path) -> Result<World> {
    if path.join(LEVEL).is_file() {
        return read(path);
    }
    if path.is_dir() {
        let inside = std::fs::read_dir(path).with_context(|| t!("Couldn't read {path}", path = path.display()))?.flatten();
        let inside = inside.filter(|e| e.path().join(LEVEL).is_file());
        let names = inside.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        return read(&path.join(only(names, false)?));
    }
    let tree = Tree::open(path)?;
    let home = home(&tree)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    from(path, &name, &|file| tree.bytes(&format!("{home}{file}"), 64 << 20))
}

/// Of several folders with worlds, the only one that really is one: with Paper, the Nether and the
/// End look like worlds too.
fn only(found: Vec<String>, packed: bool) -> Result<String> {
    let aside = |name: &str| ASIDE.iter().any(|end| name.strip_suffix(end).is_some_and(|main| found.iter().any(|f| f == main)));
    let main: Vec<&String> = found.iter().filter(|name| !aside(name)).collect();
    match &main[..] {
        [one] => Ok(one.to_string()),
        [] => bail!(t!("There is no Minecraft world there: its level.dat file is missing.")),
        many => {
            let names = many.iter().take(6).map(|n| n.as_str()).collect::<Vec<_>>().join(", ");
            if packed {
                bail!(t!("There is more than one world there. Unzip it and choose the folder of one: {names}."))
            }
            bail!(t!("There is more than one world there. Choose the folder of one: {names}."))
        }
    }
}

/// Which folder of a file the world is in, with the trailing slash. Empty if it is loose.
fn home(tree: &Tree) -> Result<String> {
    if tree.has(LEVEL) {
        return Ok(String::new());
    }
    let homes: Vec<&str> = tree.files.keys().filter_map(|f| f.strip_suffix(LEVEL)?.strip_suffix('/')).collect();
    let depth = |f: &str| f.matches('/').count();
    let least = homes.iter().map(|f| depth(f)).min();
    let near = homes.iter().filter(|f| Some(depth(f)) == least).map(|f| f.to_string()).collect();
    Ok(only(near, true)? + "/")
}

/// A piece of a world: which folder it comes from, and whether it goes whole.
pub(crate) struct Part {
    tree: Arc<Tree>,
    at: String,
    whole: bool,
}

/// Everything that has to be copied to have the whole world of a folder or a zip.
pub(crate) fn parts(from: &Path) -> Result<Vec<Part>> {
    if from.is_file() {
        let tree = Arc::new(Tree::open(from)?);
        let home = home(&tree)?;
        let part = |end: &str| Part { tree: tree.clone(), at: format!("{}{end}/", home.trim_end_matches('/')), whole: false };
        let main = Part { tree: tree.clone(), at: home.clone(), whole: true };
        return Ok([main].into_iter().chain(ASIDE.map(part)).collect());
    }
    let tree = Tree::open(from)?;
    reachable(tree.broken.first())?;
    let mut all = vec![Part { tree: tree.into(), at: String::new(), whole: true }];
    for end in ASIDE {
        let mut name = from.file_name().unwrap_or_default().to_os_string();
        name.push(end);
        let beside = from.with_file_name(name);
        if beside.is_dir() {
            all.push(Part { tree: Tree::open(&beside)?.into(), at: String::new(), whole: false });
        }
    }
    Ok(all)
}

/// The size of all of it.
pub(crate) fn size(from: &Path) -> u64 {
    parts(from).unwrap_or_default().iter().map(Part::size).fold(0, u64::saturating_add)
}

impl Part {
    /// Where each file goes inside the new world, if it goes.
    fn place(&self, file: &str) -> Option<String> {
        let name = file.strip_prefix(&self.at)?;
        // The lock belongs to whoever had it open.
        let goes =
            if self.whole { name != "session.lock" } else { name.split_once('/').is_some_and(|(top, _)| SPACES.contains(&top)) };
        goes.then(|| name.to_string())
    }

    pub fn size(&self) -> u64 {
        self.tree.weigh(&|file| self.place(file).is_some())
    }

    pub fn copy(&self, to: &Path, on: &dyn Fn(u64)) -> Result<Vec<String>> {
        self.tree.copy(to, &|file| self.place(file), on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nbt::tests::{group, named, pack, text};
    use crate::tree::tests::{put, zip};

    #[test]
    fn knows_whether_minecraft_has_it_open() {
        let dir = crate::tree::tests::temp("open-world");
        assert!(!in_use(&dir), "without a lock, nobody ever opened it");
        put(&dir, "session.lock", "x");
        assert!(!in_use(&dir), "the lock stays on closing");
        let game = File::options().write(true).open(dir.join("session.lock")).unwrap();
        game.lock().unwrap();
        assert!(in_use(&dir));
        drop(game);
        assert!(!in_use(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A `level.dat` with those values and nothing else.
    fn level(inside: &[Vec<u8>]) -> Vec<u8> {
        pack(&group("", &[group("Data", inside)]))
    }

    fn lines(world: &World) -> Vec<(&str, &str)> {
        world.lines.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    #[test]
    fn reads_what_a_world_says() {
        let list = [vec![8], 2i32.to_be_bytes().to_vec(), text("vanilla"), text("forge")].concat();
        let root = group(
            "",
            &[group(
                "Data",
                &[
                    named(11, "filling", &[2i32.to_be_bytes(), [1; 4], [2; 4]].concat()),
                    named(9, "ServerBrands", &list),
                    named(8, "LevelName", &text("Island of Ñandú")),
                    named(4, "LastPlayed", &1_766_000_000_000i64.to_be_bytes()),
                    group("Version", &[named(3, "Id", &[0, 0, 0, 1]), named(8, "Name", &text("1.21.11"))]),
                    named(1, "Difficulty", &[3]),
                    named(1, "hardcore", &[1]),
                    named(3, "GameType", &2i32.to_be_bytes()),
                    group("GameRules", &[named(8, "keepInventory", &text("true"))]),
                    group("game_rules", &[named(3, "minecraft:random_tick_speed", &9i32.to_be_bytes())]),
                ],
            )],
        );
        let dir = crate::tree::tests::temp("realm");
        std::fs::write(dir.join(LEVEL), pack(&root)).unwrap();
        let world = read(&dir).unwrap();
        assert_eq!((world.name.as_str(), world.last_played), ("Island of Ñandú", 1_766_000_000_000));
        assert_eq!((world.version.as_deref(), world.brand), (Some("1.21.11"), Some("Forge")));
        assert_eq!((world.rules["keepInventory"].as_str(), world.rules["random_tick_speed"].as_str()), ("true", "9"));
        assert_eq!(lines(&world), [("difficulty", "hard"), ("gamemode", "adventure"), ("hardcore", "true")]);
        assert!(world.fits("1.21.11") && world.fits("26.3") && !world.fits("1.21.10"));

        // A truncated file gives an error, not a hang or a panic.
        for cut in 1..root.len() - 1 {
            std::fs::write(dir.join(LEVEL), pack(&root[..cut])).unwrap();
            assert!(read(&dir).is_err(), "cortado en {cut}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn since_26_1_the_rules_go_separately() {
        let dir = crate::tree::tests::temp("world-26");
        let hard = [named(8, "difficulty", &text("easy")), named(1, "hardcore", &[0]), named(1, "locked", &[0])];
        let body = level(&[named(8, "LevelName", &text("New")), group("difficulty_settings", &hard)]);
        put(&dir, LEVEL, body);
        assert!(read(&dir).unwrap().rules.is_empty(), "without that file nothing happens");
        let rules = [named(1, "minecraft:keep_inventory", &[1]), named(3, "minecraft:random_tick_speed", &7i32.to_be_bytes())];
        let version = || named(3, "DataVersion", &4786i32.to_be_bytes());
        // It is not written anywhere at what level they go.
        for root in
            [group("", &[group("data", &rules), version()]), group("", &[version(), group("data", &[group("rules", &rules)])])]
        {
            put(&dir, RULES, pack(&root));
            let world = read(&dir).unwrap();
            let found: Vec<_> = world.rules.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            assert_eq!(found, [("keep_inventory", "true"), ("random_tick_speed", "7")]);
            assert_eq!(lines(&world), [("difficulty", "easy"), ("hardcore", "false")]);
        }
        put(&dir, RULES, "this is nothing");
        assert_eq!(read(&dir).unwrap().name, "New", "if it is not understood, the world goes on as it is");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What is left after copying a world, with what each file says.
    fn copied(from: &Path, to: &Path) -> Vec<(String, String)> {
        let world = open(from).unwrap();
        let parts = parts(&world.folder).unwrap();
        let done = std::cell::Cell::new(0);
        for part in &parts {
            assert!(part.copy(to, &|more| done.set(done.get() + more)).unwrap().is_empty());
        }
        assert_eq!(done.get(), parts.iter().map(Part::size).sum::<u64>());
        let tree = Tree::open(to).unwrap();
        let all = tree.files.keys().filter(|f| *f != LEVEL).map(|f| (f.clone(), tree.text(f).unwrap())).collect();
        std::fs::remove_dir_all(to).unwrap();
        all
    }

    #[test]
    fn a_world_arrives_whole_wherever_it_comes_from() {
        let dir = crate::tree::tests::temp("worlds");
        let named_world = level(&[named(8, "LevelName", &text("The castle"))]);
        let bare = level(&[]);
        // A Paper server: the Nether and the End go alongside.
        let paper: Vec<(&str, &[u8])> = vec![
            ("world/level.dat", &named_world),
            ("world/region/a.mca", b"floor"),
            ("world/session.lock", b"x"),
            ("world_nether/level.dat", &bare),
            ("world_nether/DIM-1/region/b.mca", b"lava"),
            ("world_nether/uid.dat", b"no"),
            ("world_the_end/level.dat", &bare),
            ("world_the_end/DIM1/region/c.mca", b"empty"),
        ];
        paper.iter().for_each(|(file, body)| put(&dir.join("paper"), file, body));
        put(&dir, "paper.zip", zip(&paper));
        let whole = [("DIM-1/region/b.mca", "lava"), ("DIM1/region/c.mca", "empty"), ("region/a.mca", "floor")];
        let whole = whole.map(|(file, body)| (file.to_string(), body.to_string()));
        for from in ["paper", "paper/world", "paper.zip"] {
            assert_eq!(open(&dir.join(from)).unwrap().name, "The castle", "{from}");
            assert_eq!(copied(&dir.join(from), &dir.join("out")), whole, "{from}");
        }

        // A map: with an extra folder, with a loose file next to it or with nothing.
        let map = |folder: &str, more: &[(&str, &[u8])]| {
            let files = [(format!("{folder}level.dat"), &bare[..]), (format!("{folder}region/a.mca"), b"floor")];
            let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), *b)).chain(more.iter().copied()).collect();
            put(&dir, "Tower v1.2.zip", zip(&files));
            dir.join("Tower v1.2.zip")
        };
        for (folder, more) in [("Tower/", &[][..]), ("", &[]), ("mapas/Tower/", &[("README.txt", b"hello".as_slice())])] {
            let file = map(folder, more);
            let world = open(&file).unwrap();
            assert_eq!((world.name.as_str(), &world.folder), ("Tower v1.2", &file), "without a name inside, the one of the file");
            assert_eq!(copied(&file, &dir.join("out")), [("region/a.mca".to_string(), "floor".to_string())], "{folder}");
        }

        let error = |path: &Path| open(path).unwrap_err().to_string();
        assert!(error(&map("Tower/", &[("Another/level.dat", &bare)])).contains("more than one world"));
        put(&dir, "nothing.zip", zip(&[("photos/a.png", b"1")]));
        assert!(error(&dir.join("nothing.zip")).contains("no Minecraft world"));
        put(&dir, "two/one/level.dat", &bare);
        put(&dir, "two/other/level.dat", &bare);
        assert!(error(&dir.join("two")).contains("more than one world"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
