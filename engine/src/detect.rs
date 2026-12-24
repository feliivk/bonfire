//! Works out what a folder or file brought by the user is: a server that already worked, a modpack,
//! another launcher's instance or something exported from bonfire.

use crate::addons::safe_name;
use crate::art::Icon;
use crate::backup::cut_off;
use crate::command::{line, split_memory, words};
use crate::launchers;
use crate::loaders::{ARGS_FILE, HOMES};
use crate::packs;
use crate::profile::{Profile, Said, Source, Value};
use crate::properties::WORLD;
use crate::providers::is_picture;
use crate::renew::{pack_order, version_in};
use crate::server::{Access, Advanced, BackupPlan, BuildInfo, PackInfo, Record, usual_world};
use crate::sources::neoforge_game;
use crate::text::once;
use crate::tree::Tree;
use crate::version::Version;
use crate::worlds::{self, World};
use crate::{java, properties};
use anyhow::{Context, Result, bail, ensure};
use i18n::t;
use regex_lite::{Captures, Regex};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};
use zip::ZipArchive;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// A server's files, as they are.
    Server,
    /// Came out of "Export".
    Export,
    /// A list of mods to download.
    Pack,
    /// Another launcher's modded Minecraft.
    Instance,
}

/// What was found out before bringing it over.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub shape: Shape,
    pub name: String,
    pub kind: String,
    /// Empty if there was no way to know it.
    pub version: String,
    pub loader: Option<String>,
    /// It is already set up: copying it is enough.
    pub build: Option<BuildInfo>,
    pub advanced: Advanced,
    pub memory: Option<u32>,
    pub world: String,
    pub has_world: bool,
    /// Where it really is, if not inside its folder.
    pub away: Option<PathBuf>,
    /// What it said about itself, if it is not there.
    pub lost: Option<String>,
    pub settings: BTreeMap<String, Value>,
    /// Those already installed in the world.
    pub applied: BTreeMap<String, Value>,
    pub port: Option<u16>,
    pub lan: bool,
    pub icon: Option<Vec<u8>>,
    pub mods: usize,
    /// How many of those come inside, without a page to get them from.
    pub own: usize,
    /// The names of a server's ones, which say which modpack it came from.
    pub(crate) files: Vec<String>,
    pub size: u64,
    /// Someone has it on right now.
    pub running: bool,
    /// The game's terms had already been accepted on this PC.
    pub accepted: bool,
    /// The modpack it follows, if known.
    pub pack: Option<PackInfo>,
    /// A player's worlds it could start with.
    pub saves: Vec<World>,
    /// The one of those the user picked.
    pub follow: Option<PathBuf>,
    pub(crate) record: Option<Box<Record>>,
}

/// What is not brought over: it gets created again, or they are backups that stay where they are.
const LEFT: [&str; 4] = ["logs", "crash-reports", "backups", "simplebackups"];

impl Shape {
    /// Where each file goes on bringing it over, or nowhere if it stays.
    pub(crate) fn place(self, name: &str) -> Option<String> {
        let name = match self {
            Shape::Export => name.strip_prefix("servidor/")?,
            Shape::Server => name,
            Shape::Pack | Shape::Instance => return None,
        };
        let first = name.split('/').next().unwrap_or_default();
        let left = name.contains('/') && LEFT.contains(&first) || name.ends_with("/session.lock");
        (!left).then(|| name.to_string())
    }
}

pub fn inspect(path: &Path, game: &Profile) -> Result<Found> {
    let path = launchers::whole(path).unwrap_or(path);
    let tree = Tree::open(path)?;
    if tree.has("bonfire.json") && tree.under("servidor").next().is_some() {
        return exported(path, &tree, game);
    }
    if !tree.has("server.properties")
        && let Some(instance) = launchers::read(&tree)?
    {
        return instance.found(path, &tree, game);
    }
    if let Some(pack) = packs::read(&tree)? {
        return pack.found(path, &tree, game);
    }
    if let Some(found) = server(path, &tree, game)? {
        return Ok(found);
    }
    // Perhaps the folder above was picked.
    let mut inside: Vec<&str> =
        tree.files.keys().filter_map(|f| f.strip_suffix("/server.properties")).filter(|f| f.matches('/').count() < 2).collect();
    inside.truncate(6);
    match (tree.folder(), &inside[..]) {
        (Some(root), [one]) => inspect(&root.join(one), game),
        (Some(_), [_, ..]) => {
            bail!(t!("There is more than one server there. Choose the folder of one: {names}.", names = inside.join(", ")))
        }
        _ if worlds::open(path).is_ok() => {
            bail!(t!("That is a world, not a server. Choose it in “From scratch”, under World."))
        }
        _ => bail!(t!("There is no {name} server there. Choose the folder that has server.properties.", name = game.name)),
    }
}

/// What another bonfire recorded, which can be anyone's: nothing it says may lead outside its
/// folder, to elsewhere on the network or to the console.
fn tame(mut record: Record, game: &Profile) -> Record {
    record.world = properties::folder(&record.world).unwrap_or_else(|_| usual_world());
    if !record.icon.exists() {
        record.icon = Icon::Fire;
    }
    record.addons.retain(|addon| safe_name(&addon.file));
    once(&mut record.addons, |addon| &addon.file);
    for addon in &mut record.addons {
        addon.icon = addon.icon.take().filter(|url| is_picture(url));
        if !addon.page.starts_with("https://") {
            addon.page.clear();
        }
    }
    if let Some(pack) = &mut record.pack {
        pack.icon = pack.icon.take().filter(|url| is_picture(url));
    }
    record.from_pack.retain(|file| safe_name(file));
    record.strangers.retain(|file| safe_name(file));
    let fits = |key: &String, value: &mut Value| game.setting(key).is_some_and(|s| s.check(value).is_ok());
    record.settings.retain(fits);
    record.applied.retain(fits);
    let BackupPlan { hours, keep } = record.backups;
    record.backups = BackupPlan { hours: hours.map(|h| h.max(1)), keep: keep.max(1) };
    // Whoever imports it is in charge of it, not whoever made it.
    record.owner = Access { operator: true, ..Access::default() };
    record.advanced.args = line(&game.launch.ours.part(words(&record.advanced.args)).0);
    record.advanced.properties.retain(|key, value| key != WORLD || properties::folder(value).is_ok());
    if let Some(build) = &mut record.build {
        // What gets opened. The rest are options, and bonfire sets those.
        build.start.truncate(if build.start.first().is_some_and(|word| word == "-jar") { 2 } else { 1 });
    }
    record
}

fn exported(path: &Path, tree: &Tree, game: &Profile) -> Result<Found> {
    let raw = tree.bytes("bonfire.json", 8 << 20).context(t!("bonfire.json is missing"))?;
    let record: Record =
        serde_json::from_slice(&raw).context(t!("That file was made by a newer version of bonfire, or it is damaged."))?;
    ensure!(record.game == game.id, t!("It is from a game that bonfire doesn't know yet."));
    let record = tame(record, game);
    let kind = game.kind(&record.kind)?;
    let folder = kind.addons.as_ref().map(|a| format!("servidor/{}", a.folder)).unwrap_or_default();
    let mods = jars(tree, &folder).len();
    let inside = format!("servidor/{}", record.world);
    Ok(Found {
        path: path.into(),
        shape: Shape::Export,
        name: record.name.clone(),
        kind: record.kind.clone(),
        version: record.version.clone(),
        loader: record.loader.clone().or_else(|| record.build.as_ref().map(|b| b.label.clone()).filter(|l| !l.is_empty())),
        build: record.build.clone().filter(|b| kind.source == Source::Own || mounted(tree, "servidor/", &b.start)),
        // It is a path on the PC where it was made.
        advanced: Advanced { java: None, ..record.advanced.clone() },
        memory: Some(record.memory),
        world: record.world.clone(),
        has_world: has_world(tree, &inside),
        away: None,
        lost: cut_off(&tree.broken, &inside).cloned(),
        settings: record.settings.clone(),
        applied: record.applied.clone(),
        port: Some(record.port),
        // In another home, whether it opens to the network is up to whoever lives there.
        lan: false,
        icon: tree.bytes("icono.png", 4 << 20),
        mods,
        own: mods,
        files: vec![],
        size: weigh(tree, Shape::Export),
        running: record.process.is_some() && in_use(tree, &inside),
        accepted: false,
        pack: record.pack.clone(),
        saves: vec![],
        follow: None,
        record: Some(Box::new(record)),
    })
}

fn weigh(tree: &Tree, shape: Shape) -> u64 {
    tree.weigh(&|name| shape.place(name).is_some())
}

pub(crate) fn jars(tree: &Tree, folder: &str) -> Vec<String> {
    tree.under(folder).filter(|f| !f.contains('/') && f.ends_with(".jar")).map(String::from).collect()
}

/// How many programs there are among what `place` takes, wherever it takes them: to Windows `Mods`
/// is `mods`, and some loaders also open other names and folders.
pub(crate) fn programs(tree: &Tree, place: &dyn Fn(&str) -> Option<String>) -> usize {
    let all = tree.files.keys().filter_map(|name| place(name)).map(|to| to.to_lowercase());
    all.filter(|to| to.ends_with(".jar")).collect::<BTreeSet<String>>().len()
}

impl Found {
    /// If on this PC a modpack with those same mods is played, it is that one.
    pub(crate) fn recognize(mut self, launchers: &[PathBuf]) -> Found {
        if self.pack.is_none()
            && let Some((mut pack, _)) = launchers::pack_of(launchers, &self.files)
        {
            // The name of a download gives its version, which may not be the one played here.
            // Without knowing its Minecraft, the two would be confused.
            let named = self.path.is_file() && !self.version.is_empty();
            let told = version_in(&self.path, &self.version).filter(|v| named && self.loader.as_ref() != Some(v));
            if let Some(told) = told.filter(|told| pack_order(told, &pack.version) != Some(Ordering::Equal)) {
                (pack.version, pack.upload) = (told, String::new());
            }
            self.pack = Some(pack);
        }
        self
    }
}

fn has_world(tree: &Tree, at: &str) -> bool {
    tree.real(&format!("{at}/level.dat")).is_some() && cut_off(&tree.broken, at).is_none()
}

fn in_use(tree: &Tree, world: &str) -> bool {
    tree.folder().is_some_and(|root| worlds::in_use(&root.join(world)))
}

/// Whether what has to be opened is really there.
fn mounted(tree: &Tree, at: &str, start: &[String]) -> bool {
    match start {
        [jar, file, ..] if jar == "-jar" => tree.has(&format!("{at}{file}")),
        [args, ..] if args.starts_with('@') => tree.has(&format!("{at}{}", &args[1..])),
        _ => false,
    }
}

/// What it runs with, going by what is in the folder.
#[derive(Clone, Debug, Default, PartialEq)]
struct Program {
    source: Option<Source>,
    version: Option<String>,
    loader: Option<String>,
    /// It is already set up and turns on like this.
    start: Option<Vec<String>>,
}

/// Where it has its world.
#[derive(Default)]
struct Home {
    /// Its folder, inside the server's.
    world: String,
    away: Option<PathBuf>,
    lost: Option<String>,
}

/// Playing with what is outside its folder would mean playing with the original, and no backup
/// would include it. So it is looked for, to bring it inside.
fn home(tree: &Tree, lines: &[(String, String)], said: &Said, version: Option<&str>) -> Home {
    // What is said on opening it counts for more than the file.
    let name = said.world.clone().or_else(|| properties::told(lines, WORLD).map(|name| name.trim().to_string()));
    let name = name.unwrap_or_else(usual_world);
    let worlds = said.worlds.clone().or_else(|| container(tree, &name, version));
    let whole = worlds.as_ref().map_or_else(|| name.clone(), |base| format!("{base}/{name}"));
    let inside = |world: String| {
        // Windows finds `world` even if `World` is asked for, and inside a zip it does not.
        let real = tree.real(&format!("{world}/level.dat")).and_then(|file| file.strip_suffix("/level.dat"));
        let world = real.map_or(world, String::from);
        Home { lost: cut_off(&tree.broken, &world).cloned(), world, ..Home::default() }
    };
    let told = match properties::folder(&whole) {
        Ok(world) => return inside(world),
        Err(told) => told,
    };
    let root = tree.folder();
    let there = root.map(|root| root.join(worlds.as_deref().unwrap_or_default()).join(&name)).filter(|p| !elsewhere(p));
    // Outside Windows, `absolute` leaves the ".." as they are.
    let straight = |path: PathBuf| if cfg!(windows) { path } else { path.canonicalize().unwrap_or(path) };
    let there = there.and_then(|path| std::path::absolute(path).ok()).map(straight);
    let around = || {
        let (root, there) = (root?.canonicalize().ok()?, there.as_ref()?.canonicalize().ok()?);
        properties::folder(&there.strip_prefix(root).ok()?.to_string_lossy()).ok()
    };
    if let Some(world) = around() {
        return inside(world);
    }
    let last = name.rsplit(['/', '\\']).find(|part| !part.is_empty()).and_then(|part| properties::folder(part).ok());
    let away = there.filter(|p| p.join("level.dat").is_file());
    // Written for another PC, and it got here with everything else.
    if let Some(world) = last.clone().filter(|world| away.is_none() && tree.has(&format!("{world}/level.dat"))) {
        return inside(world);
    }
    let mut names = last.into_iter().chain([usual_world()]).chain((2..).map(|n| format!("{}-{n}", usual_world())));
    let world = names.find(|world| tree.under(world).next().is_none()).unwrap_or_default();
    Home { world, lost: away.is_none().then_some(told), away }
}

/// The other worlds folder, if this server's one is in it.
fn container(tree: &Tree, world: &str, version: Option<&str>) -> Option<String> {
    let yml = tree.text(properties::BUKKIT)?;
    let base = properties::container(&yml)?;
    let there = format!("{base}/{world}/level.dat");
    let outside = || tree.folder().map(|root| root.join(&there)).filter(|p| !elsewhere(p)).is_some_and(|p| p.is_file());
    let old = version.and_then(Version::parse).is_some_and(|v| Some(v) <= Version::parse(properties::BUKKIT_UNTIL));
    let only = tree.real(&format!("{world}/level.dat")).is_none();
    ((old || only) && (tree.has(&there) || outside())).then(|| base.to_string())
}

fn server(path: &Path, tree: &Tree, game: &Profile) -> Result<Option<Found>> {
    let Scripts { best: script, facts } = scripts(tree);
    let used = script.as_ref().map(|s| s.start.clone()).unwrap_or_default();
    let mut program = installed(tree, &used).or_else(|| jar_programs(tree, &used)).unwrap_or_default();
    if program.source.is_none() || program.source == Some(Source::Own) {
        let told = mentioned(tree, &facts);
        if told.source.is_some() {
            program = told;
        }
    }
    let known = ["server.properties", "eula.txt"].iter().any(|f| tree.has(f));
    if program.source.is_none() && script.is_none() && !known {
        return Ok(None);
    }

    let lines = properties::read(&tree.text("server.properties").unwrap_or_default());
    let line_of = |key: &str| properties::told(&lines, key).map(|value| value.trim().to_string());
    let (args, said) = game.launch.ours.part(script.as_ref().map(|s| s.args.clone()).unwrap_or_default());
    let Home { world, away, lost } = home(tree, &lines, &said, program.version.as_deref());
    let level = match &away {
        Some(folder) => worlds::read(folder),
        None => worlds::from(Path::new(&world), &world, &|file| tree.bytes(&format!("{world}/{file}"), 64 << 20)),
    };
    let level = level.ok();
    let version = program.version.clone().or_else(|| level.as_ref()?.version.clone());
    let version = version.filter(|v| Version::parse(v).is_some()).unwrap_or_default();

    let files = jars(tree, "mods");
    let modded = !files.is_empty();
    // On turning on, it leaves its log.
    let ran = tree.folder().is_some() && tree.has("logs/latest.log");
    let source = program.source.unwrap_or(Source::Own);
    if source == Source::Own && program.start.is_none() {
        program.start = Some(used).filter(|s| mounted(tree, "", s));
    }
    // Of an unknown one, only how to turn on what is already set up is known.
    ensure!(
        source != Source::Own || program.start.is_some(),
        t!("Couldn't find how that server is turned on. Its .bat file, or the .jar it opens, is missing.")
    );
    let of_source = game.kinds.iter().find(|k| k.source == source && (source != Source::Own || (k.id == "mixto") == modded));
    let kind = of_source.with_context(|| t!("That type of {name} server can't be run with bonfire.", name = game.name))?;
    let build = program.start.map(|start| BuildInfo {
        label: program.loader.clone().unwrap_or_default(),
        java: java::needed(&version),
        jvm: vec![],
        start,
    });

    let (mut settings, own) = game.adopt(&version, &lines);
    // The rules changed names: those of the version that saved it apply.
    let applied = level.as_ref().map(|l| game.adopt_rules(l.version.as_ref().unwrap_or(&version), &l.rules)).unwrap_or_default();
    settings.extend(applied.clone());
    // Forge leaves the Java options in this file even if there is no script.
    let options = script.as_ref().map(|s| s.jvm.clone()).unwrap_or_else(|| args_file(tree, "user_jvm_args.txt"));
    let (memory, options) = split_memory(options);
    let shape = Shape::Server;
    let mods = if modded { files.len() } else { jars(tree, "plugins").len() };
    Ok(Some(Found {
        name: pretty(path),
        shape,
        kind: kind.id.clone(),
        version,
        loader: program.loader,
        build,
        advanced: Advanced {
            java: script.as_ref().and_then(|s| s.java.clone()),
            jvm: (!options.is_empty()).then(|| line(&options)),
            start: None,
            args: line(&args),
            properties: own,
        },
        memory,
        has_world: away.is_some() || has_world(tree, &world),
        settings,
        applied,
        port: said.port.or_else(|| line_of("server-port")).and_then(|p| p.parse().ok()),
        // One that was already in use on this PC stays as it was. One that arrives in a file does
        // not open to the home network without anyone choosing it.
        lan: ran && line_of("server-ip").is_none_or(|ip| ip.is_empty() || ip == "0.0.0.0"),
        icon: tree.bytes("server-icon.png", 1 << 20),
        mods,
        own: mods,
        files,
        size: weigh(tree, shape).saturating_add(away.as_deref().map_or(0, worlds::size)),
        running: in_use(tree, &world) || away.as_deref().is_some_and(worlds::in_use),
        // Packs usually come with them already accepted by whoever made them.
        accepted: ran && tree.text("eula.txt").is_some_and(|t| accepted(&t)),
        world,
        away,
        lost,
        path: tree.folder().unwrap_or(path).into(),
        pack: None,
        saves: vec![],
        follow: None,
        record: None,
    }))
}

fn accepted(eula: &str) -> bool {
    eula.lines().any(|l| l.split_whitespace().collect::<String>().eq_ignore_ascii_case("eula=true"))
}

/// `cursed-walking-server-pack` → `Cursed walking`.
pub(crate) fn pretty(path: &Path) -> String {
    let name = if path.is_dir() { path.file_name() } else { path.file_stem() };
    let name = name.unwrap_or_default().to_string_lossy().replace(['_', '-', '+'], " ");
    let words: Vec<&str> = name.split_whitespace().collect();
    let extra =
        |w: &&&str| ["server", "serverpack", "serverfiles", "pack", "files", "servidor"].contains(&w.to_lowercase().as_str());
    let kept = words.len() - words.iter().rev().take_while(extra).count();
    let name = words[..if kept == 0 { words.len() } else { kept }].join(" ");
    let mut letters = name.chars();
    let name: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
    let name: String = name.chars().take(32).collect();
    if name.trim().is_empty() { t!("Server").into() } else { name.trim().into() }
}

// ── Forge, NeoForge and the jars ────────────────────────────────

fn numbers(text: &str) -> Vec<u32> {
    text.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

/// What an installer left. If there are several, the one the script uses.
fn installed(tree: &Tree, used: &[String]) -> Option<Program> {
    let mut all = vec![];
    for (source, home, prefixed) in HOMES {
        for path in tree.under(home) {
            let Some(folder) = path.strip_suffix(ARGS_FILE).and_then(|f| f.strip_suffix('/')) else { continue };
            let (version, loader) = match folder.split_once('-') {
                Some((version, loader)) if prefixed => (Some(version.to_string()), loader),
                _ => (neoforge_game(folder), folder),
            };
            let start = format!("@{home}/{path}");
            let rank = (used.contains(&start), numbers(folder));
            all.push((rank, Program { source: Some(source), version, loader: Some(loader.into()), start: Some(vec![start]) }));
        }
    }
    all.into_iter().max_by(|a, b| a.0.cmp(&b.0)).map(|(_, program)| program)
}

/// Reads small files from inside a jar.
fn peek<R: Read + Seek>(raw: R, names: &[&str]) -> HashMap<String, String> {
    let Ok(mut zip) = ZipArchive::new(raw) else { return HashMap::new() };
    let mut read = |name: &str| {
        let mut out = vec![];
        zip.by_name(name).ok()?.take(1 << 20).read_to_end(&mut out).ok()?;
        Some((name.to_string(), String::from_utf8_lossy(&out).into_owned()))
    };
    names.iter().filter_map(|n| read(n)).collect()
}

const CLUES: [&str; 4] = ["install.properties", "META-INF/versions.list", "patch.properties", "version.json"];

fn jar_programs(tree: &Tree, used: &[String]) -> Option<Program> {
    let mut names: Vec<&String> =
        tree.files.keys().filter(|f| !f.contains('/') && f.ends_with(".jar") && !f.contains("installer")).collect();
    // First the one the script opens and then the largest, which are whole servers.
    names.sort_by_key(|n| (!used.contains(n), std::cmp::Reverse(tree.files[*n])));
    let look = |name: &str| match tree.folder() {
        Some(root) => File::open(root.join(name)).map(|f| peek(BufReader::new(f), &CLUES)).unwrap_or_default(),
        None => tree.bytes(name, 120 << 20).map(|raw| peek(Cursor::new(raw), &CLUES)).unwrap_or_default(),
    };
    let found = names.iter().take(12).find_map(|name| jar_program(tree, name, &look(name)));
    found.map(|p| Program { start: p.start.filter(|s| mounted(tree, "", s)), ..p })
}

fn jar_program(tree: &Tree, name: &str, inside: &HashMap<String, String>) -> Option<Program> {
    let start = Some(vec!["-jar".to_string(), name.to_string()]);
    let made = |source, version: Option<&str>, loader: Option<&str>| {
        Some(Program {
            source: Some(source),
            version: version.map(Into::into),
            loader: loader.map(Into::into),
            start: start.clone(),
        })
    };
    if let Some(rest) = name.strip_prefix("forge-") {
        let rest = rest.trim_end_matches(".jar").trim_end_matches("-universal");
        if let Some((version, loader)) = rest.split_once('-').filter(|(v, _)| Version::parse(v).is_some()) {
            return made(Source::Forge, Some(version), Some(loader));
        }
    }
    let fabric = tree.under("libraries/net/fabricmc/fabric-loader").next().and_then(|p| p.split('/').next());
    if name == "fabric-server-launch.jar" {
        let games = tree.under(".fabric/server").filter_map(|f| f.strip_suffix("-server.jar"));
        let games = games.chain(tree.under("versions").filter_map(|f| f.split('/').next()));
        return made(Source::Fabric, games.into_iter().find(|v| Version::parse(v).is_some()), fabric);
    }
    let pairs = |file: &str| inside.get(file).map(|t| properties::read(t).into_iter().collect::<HashMap<_, _>>());
    if let Some(told) = pairs("install.properties") {
        let get = |k: &str| told.get(k).map(String::as_str);
        return made(Source::Fabric, get("game-version"), get("fabric-loader-version"));
    }
    if let Some(list) = inside.get("META-INF/versions.list") {
        // Fingerprint, version and path, separated by tabs.
        let mut parts = list.lines().next()?.split('\t').skip(1);
        let (version, file) = (parts.next()?, parts.next()?.rsplit('/').next()?);
        let source = match file {
            f if f.starts_with("paper-") => Source::Paper,
            f if f.starts_with("server-") => Source::Mojang,
            _ => Source::Own,
        };
        return made(source, Some(version.split('-').next()?), None);
    }
    if let Some(told) = pairs("patch.properties") {
        return made(Source::Paper, told.get("version").map(String::as_str), None);
    }
    let told: serde_json::Value = serde_json::from_str(inside.get("version.json")?).ok()?;
    let version = told["id"].as_str().map(|id| id.split_whitespace().next().unwrap_or_default());
    made(Source::Mojang, version, None)
}

/// A server that is not set up usually says in some file what has to be installed.
fn mentioned(tree: &Tree, facts: &HashMap<String, String>) -> Program {
    let mut facts = facts.clone();
    let pair = Regex::new(r##"^\s*([A-Za-z_]\w*)\s*[=:]\s*"?([^"#]*?)"?\s*$"##).unwrap();
    for file in ["forge-auto-install.txt", "variables.txt", "server-setup-config.yaml"] {
        for found in tree.text(file).unwrap_or_default().lines().filter_map(|l| pair.captures(l)) {
            facts.insert(found[1].to_lowercase(), found[2].into());
        }
    }
    let get = |names: &[&str]| names.iter().find_map(|n| facts.get(*n)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let mut out =
        Program { version: get(&["minecraftversion", "minecraft_version", "mcversion", "mc_version"]), ..Program::default() };
    let kinds = [("neoforge", Source::NeoForge), ("forge", Source::Forge), ("fabric", Source::Fabric)];
    let kind = get(&["loadertype", "modloader", "mod_loader", "modloader_type"]).map(|k| k.to_lowercase());
    for (word, source) in kinds {
        let version = get(&[&format!("{word}_version"), &format!("{word}version")]);
        if out.source.is_none() && (kind.as_deref() == Some(word) || kind.is_none() && version.is_some()) {
            out.source = Some(source);
            out.loader = version.or_else(|| get(&["loaderversion", "modloader_version", "loader_version", "modloaderversion"]));
        }
    }
    // The installer's name says it all: `forge-1.20.1-47.4.0-installer.jar`.
    let name = Regex::new(r"(neoforge|forge)-(\d[\w.]*(?:-[\w.]+)*?)-installer\.jar").unwrap();
    let root = tree.files.keys().filter(|f| !f.contains('/')).cloned();
    if let (None, Some((which, full))) = (
        &out.source,
        root.chain(facts.values().cloned()).find_map(|t| name.captures(&t).map(|f| (f[1].to_string(), f[2].to_string()))),
    ) {
        out.source = Some(if which == "forge" { Source::Forge } else { Source::NeoForge });
        out.loader = Some(full);
    }
    // With the Minecraft version in front, they are separated.
    if let Some((version, loader)) = out.loader.clone().as_deref().and_then(|l| l.split_once('-'))
        && Version::parse(version).is_some()
        && loader != "beta"
    {
        (out.version, out.loader) = (Some(version.into()), Some(loader.into()));
    }
    if out.source == Some(Source::NeoForge) && out.version.is_none() {
        out.version = out.loader.as_deref().and_then(neoforge_game);
    }
    if out.source.is_none()
        && let Some(pack) = packs::told(tree)
    {
        out = Program { source: Some(pack.0), version: Some(pack.1), loader: pack.2, start: None };
    }
    out
}

// ── The scripts ─────────────────────────────────────────────────

/// What a `.bat` or `.sh` that was opened to turn it on said.
#[derive(Clone, Debug, Default, PartialEq)]
struct Script {
    java: Option<PathBuf>,
    jvm: Vec<String>,
    start: Vec<String>,
    args: Vec<String>,
}

struct Scripts {
    best: Option<Script>,
    /// Everyone's variables, with the name in lowercase.
    facts: HashMap<String, String>,
}

fn scripts(tree: &Tree) -> Scripts {
    let (mut all, mut facts) = (vec![], HashMap::new());
    let ends = |f: &str, all: &[&str]| all.iter().any(|e| f.to_ascii_lowercase().ends_with(e));
    for name in tree.files.keys().filter(|f| !f.contains('/') && ends(f, &[".bat", ".cmd", ".sh"])).take(SCRIPTS) {
        let Some(text) = tree.text(name) else { continue };
        let (script, told) = understand(tree, &text);
        facts.extend(told);
        if let Some(script) = script {
            let changed = tree.folder().and_then(|root| root.join(name).metadata().ok()?.modified().ok());
            let native = ends(name, &[".sh"]) != cfg!(windows);
            // The one pointing to a Java that exists was set up by someone here.
            all.push(((script.java.is_some(), native, changed.unwrap_or(SystemTime::UNIX_EPOCH)), script));
        }
    }
    Scripts { best: all.into_iter().max_by_key(|(rank, _)| *rank).map(|(_, script)| script), facts }
}

/// How many are read from a folder. A real server has two or three.
const SCRIPTS: usize = 20;

/// How much all the variables of a file can take up together. Real ones do not go past a few KB,
/// and one can be written so they grow without end.
const ROOM: usize = 256 << 10;

/// Replaces the variables in a line with their values.
fn expand(text: &str, vars: &HashMap<String, String>, room: &mut usize) -> String {
    static RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%~dp0\\?|%(\w+)%|\$\{(\w+)(?::?-([^}]*))?\}|\$(\w+)").unwrap());
    let mut text = text.to_string();
    // Some may use others.
    for _ in 0..4 {
        let next = RULE.replace_all(&text, |found: &Captures| {
            if *room == 0 {
                return String::new();
            }
            if found[0].starts_with("%~") {
                return String::new();
            }
            let name = found.get(1).or(found.get(2)).or(found.get(4)).map_or("", |m| m.as_str());
            let other = found.get(3).map(|m| m.as_str().to_string());
            let value = vars.get(&name.to_lowercase()).cloned().or(other).unwrap_or_else(|| found[0].to_string());
            *room = room.saturating_sub(value.len());
            value
        });
        if next == text {
            break;
        }
        text = next.into_owned();
        if *room == 0 {
            break;
        }
    }
    text
}

fn understand(tree: &Tree, text: &str) -> (Option<Script>, HashMap<String, String>) {
    let set = Regex::new(r#"(?i)^(?:set|export|readonly|local)?\s*"?([a-z_]\w*)=(.*?)"?\s*$"#).unwrap();
    let (mut vars, mut room) = (HashMap::new(), ROOM);
    let mut found = None;
    let joined = text.replace("\r\n", "\n").replace("^\n", " ").replace("\\\n", " ");
    for line in joined.lines() {
        let line = line.trim().trim_start_matches('@').trim();
        let lower = line.to_ascii_lowercase();
        if line.is_empty() || line.starts_with(['#', ':']) || lower.starts_with("rem ") || lower.starts_with("echo ") {
            continue;
        }
        if let Some(pair) = set.captures(line).filter(|_| !lower.starts_with("java")) {
            let value = expand(pair[2].trim().trim_matches(['"', '\'']), &vars, &mut room);
            vars.insert(pair[1].to_lowercase(), value);
            continue;
        }
        if let Some(script) = java_line(tree, &expand(line, &vars, &mut room)) {
            found = found.or(Some(script));
        }
    }
    (found, vars)
}

/// A Java options file: separated by spaces, with comments.
fn args_file(tree: &Tree, name: &str) -> Vec<String> {
    let text = tree.text(name).unwrap_or_default();
    text.lines().filter(|l| !l.trim_start().starts_with('#')).flat_map(words).collect()
}

/// A path on another PC on the network. Just by checking whether it exists, Windows already sends
/// it the username and a proof of the password.
pub(crate) fn elsewhere(path: &Path) -> bool {
    match path.components().next() {
        Some(Component::Prefix(start)) => !matches!(start.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        // Another way of writing the same thing: `\\??\\UNC\\pc\\folder`.
        Some(Component::RootDir) => path.components().nth(1).is_some_and(|part| part.as_os_str() == "??"),
        _ => false,
    }
}

fn java_line(tree: &Tree, text: &str) -> Option<Script> {
    let all = words(text);
    let stem = |w: &str| w.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    let at = all.iter().position(|w| ["java", "java.exe", "javaw", "javaw.exe"].contains(&stem(w).as_str()))?;
    let mut out = Script::default();
    let program = PathBuf::from(&all[at]);
    if program.components().count() > 1
        && !elsewhere(&program)
        && let Some(root) = tree.folder()
    {
        let whole = root.join(&program);
        // On Linux it is written without `.exe`, and on Windows that works too.
        out.java = [whole.clone(), whole.with_extension("exe")].into_iter().find(|p| p.is_file());
    }
    let tidy = |file: &str| {
        let file = file.replace('\\', "/");
        let root = tree.folder().map(|r| format!("{}/", r.to_string_lossy().replace('\\', "/"))).unwrap_or_default();
        file.strip_prefix(root.as_str()).unwrap_or(&file).trim_start_matches("./").to_string()
    };
    let mut rest = all[at + 1..].iter();
    while let Some(word) = rest.next() {
        if let Some(file) = word.strip_prefix('@') {
            let file = tidy(file);
            match file.strip_suffix("win_args.txt").or(file.strip_suffix("unix_args.txt")) {
                Some(home) => out.start = vec![format!("@{home}{ARGS_FILE}")],
                None => out.jvm.extend(args_file(tree, &file)),
            }
        } else if word == "-jar" {
            out.start = vec!["-jar".into(), tidy(rest.next()?)];
        } else if ["-cp", "-classpath", "--class-path", "-p", "--module-path"].contains(&word.as_str()) {
            out.jvm.extend([word.clone(), rest.next()?.clone()]);
        } else if word.starts_with('-') {
            out.jvm.push(word.clone());
        } else {
            out.start = vec![word.clone()];
        }
        if !out.start.is_empty() {
            break;
        }
    }
    let end = |w: &&String| !["&", "&&", "|", "||", ">", ">>", "2>&1", ";", "<"].contains(&w.as_str());
    let extra = |w: &&String| !["nogui", "--nogui", "-nogui"].contains(&w.as_str()) && !w.starts_with(['%', '$']);
    out.args = rest.take_while(end).filter(extra).cloned().collect();
    let installer = out.start.iter().any(|w| w.contains("installer")) || out.args.iter().any(|w| w.starts_with("--install"));
    (!out.start.is_empty() && !installer).then_some(out)
}

// ── Those already on the PC ─────────────────────────────────────

/// Where there are no servers and a great many files.
const NOT_THERE: [&str; 14] = [
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "appdata",
    "node_modules",
    "recovery",
    "perflogs",
    "library",
    "proc",
    "sys",
    "dev",
    "usr",
    "bonfire",
];

/// Looks for server folders near where people usually put them. Gives up after a few seconds: it is
/// a help, not an inventory of the disk.
pub fn nearby(roots: &[PathBuf]) -> Vec<PathBuf> {
    let until = Instant::now() + Duration::from_secs(4);
    let mut pending: VecDeque<(PathBuf, u8)> = roots.iter().map(|r| (r.clone(), 3)).collect();
    let mut found = vec![];
    while let Some((dir, deep)) = pending.pop_front().filter(|_| Instant::now() < until && found.len() < 20) {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let entries: Vec<_> = entries.flatten().collect();
        if entries.iter().any(|e| e.file_name() == "server.properties") {
            found.push(dir);
            continue;
        }
        if deep == 0 {
            continue;
        }
        for entry in entries.iter().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if !name.starts_with(['.', '$']) && !NOT_THERE.contains(&name.as_str()) {
                pending.push_back((entry.path(), deep - 1));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// This PC's disks.
pub fn drives() -> Vec<PathBuf> {
    if cfg!(windows) {
        ('C'..='Z').map(|d| PathBuf::from(format!("{d}:\\"))).filter(|d| d.exists()).collect()
    } else {
        ["/srv", "/opt", "/mnt", "/media"].map(PathBuf::from).to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::builtin;
    use crate::tree::tests::{put, temp, zip};

    fn look(dir: &Path) -> Found {
        inspect(dir, &builtin().unwrap()[0]).unwrap()
    }

    #[test]
    fn recognizes_a_forge_that_already_worked() {
        let root = temp("forge");
        let dir = root.join("cursed-walking");
        let home = "libraries/net/minecraftforge/forge/1.20.1-47.4.0";
        put(&root, "java17/bin/java.exe", "x");
        put(&root, "java17/bin/java", "x");
        put(&dir, &format!("{home}/{ARGS_FILE}"), "--launchTarget forgeserver");
        put(&dir, "run.bat", format!("REM Forge\r\njava @user_jvm_args.txt @{home}/win_args.txt %*\r\npause\r\n"));
        put(
            &dir,
            "start.bat",
            format!(
                "@echo off\r\ncd /d \"%~dp0\"\r\nset \"JAVA={}\"\r\n\"%JAVA%\" @user_jvm_args.txt @{home}/win_args.txt nogui %*\r\n",
                root.join("java17/bin/java.exe").display()
            ),
        );
        put(&dir, "user_jvm_args.txt", "# Memory\n-Xms8G\n-Xmx8G\n-XX:+UseG1GC -Dx=y\n");
        put(&dir, "server.jar", "a starter that is not the server");
        put(
            &dir,
            "server.properties",
            "server-port=25570\nserver-ip=\nlevel-name=world\nwhite-list=true\nmax-players=6\ndifficulty=odd\n",
        );
        put(&dir, "eula.txt", "#comment\neula = true\n");
        for file in ["mods/a.jar", "mods/b.jar", "mods/inside/c.jar", "logs/latest.log", "world/session.lock"] {
            put(&dir, file, "12345");
        }
        let found = look(&dir);
        assert_eq!((found.name.as_str(), found.kind.as_str(), found.version.as_str()), ("Cursed walking", "forge", "1.20.1"));
        assert_eq!((found.shape, found.loader.as_deref(), found.mods), (Shape::Server, Some("47.4.0"), 2));
        let build = found.build.clone().unwrap();
        assert_eq!((build.start, build.java), (vec![format!("@{home}/{ARGS_FILE}")], 17));
        assert_eq!((found.memory, found.advanced.jvm.as_deref()), (Some(8192), Some("-XX:+UseG1GC -Dx=y")));
        assert_eq!(found.advanced.java, Some(root.join("java17/bin/java.exe")));
        assert_eq!((found.port, found.lan, found.accepted, found.running), (Some(25570), true, true, false));
        assert_eq!(found.settings["lista_blanca"], Value::Bool(true));
        assert_eq!(found.settings["jugadores"], Value::Int(6));
        assert_eq!(found.advanced.properties["difficulty"], "odd", "what does not fit is respected");
        let kept = |f: &str| found.shape.place(f).is_some();
        assert!(kept("mods/a.jar") && kept("world/level.dat") && !kept("logs/latest.log") && !kept("world/session.lock"));

        // The folder above also works, if there is only one.
        assert_eq!(look(&root).path, dir);
        put(&root, "other/server.properties", "");
        assert!(inspect(&root, &builtin().unwrap()[0]).unwrap_err().to_string().contains("more than one server"));
        assert_eq!(nearby(std::slice::from_ref(&root)), [dir.clone(), root.join("other")]);

        // While on, Minecraft keeps its world locked.
        let lock = File::options().write(true).open(dir.join("world/session.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(look(&dir).running);
        drop(lock);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Files in Downloads are looked at automatically, so looking at them must not be able to do
    /// harm.
    #[test]
    fn a_malicious_file_hangs_nothing_and_stays_off_the_network() {
        let dir = temp("malicious");
        put(&dir, "nothing.txt", "x");
        let tree = Tree::open(&dir).unwrap();
        let bomb = format!("set A=0123456789\r\n{}java -jar %A%\r\n", "set A=%A%%A%%A%\r\n".repeat(5000));
        let from = Instant::now();
        let (_, vars) = understand(&tree, &bomb);
        assert!(vars["a"].len() < 3 * ROOM);
        assert!(from.elapsed() < Duration::from_secs(5), "it took {:?}", from.elapsed());
        #[cfg(windows)]
        for (path, other) in
            [(r"\\another-pc\java\java.exe", true), ("//another-pc/java/java.exe", true), (r"C:\Java\java.exe", false)]
        {
            assert_eq!(elsewhere(Path::new(path)), other, "{path}");
        }
        assert!(!elsewhere(Path::new("java17/bin/java.exe")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recognizes_an_official_pack_not_set_up() {
        let dir = temp("official");
        let files: Vec<(&str, &[u8])> = vec![
            ("Cursed Walking v3/forge-auto-install.txt", b"minecraftVersion=1.20.1\nloaderType=Forge\nloaderVersion=47.4.0\n"),
            ("Cursed Walking v3/mods/a.jar", b"a"),
            ("Cursed Walking v3/server.jar", b"starter"),
            ("Cursed Walking v3/start_server.bat", b"java @user_jvm_args.txt -jar server.jar nogui\r\npause"),
            ("Cursed Walking v3/user_jvm_args.txt", b"-Xmx6G"),
            ("Cursed Walking v3/eula.txt", b"eula=true"),
        ];
        put(&dir, "cursed-walking-server-pack.zip", zip(&files));
        let found = look(&dir.join("cursed-walking-server-pack.zip"));
        assert_eq!((found.name.as_str(), found.kind.as_str(), found.version.as_str()), ("Cursed walking", "forge", "1.20.1"));
        assert_eq!((found.loader.as_deref(), &found.build, found.memory), (Some("47.4.0"), &None, Some(6144)));
        assert!(!found.accepted, "whoever made the pack accepted it, not the user");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A server turned on with `run.bat`, and the world wherever it says.
    fn plain(dir: &Path, script: &str, properties: &str) {
        put(dir, "paper-1.21.11-69.jar", zip(&[("META-INF/versions.list", b"abc\t1.21.11\t1.21.11/paper-1.21.11.jar\n")]));
        put(dir, "run.bat", format!("java -Xmx2G -jar paper-1.21.11-69.jar nogui {script}\r\n"));
        put(dir, "server.properties", properties);
    }

    #[test]
    fn finds_the_world_that_is_not_in_its_folder() {
        let root = temp("outside");
        let dir = root.join("servidor");
        for world in ["servidor/worlds/island", "outside/village", "servidor/world"] {
            put(&root, &format!("{world}/level.dat"), "realm");
        }
        put(&root, "outside/village/region/r.0.0.mca", [9; 3000]);
        let see = |script: &str, properties: &str| {
            plain(&dir, script, properties);
            let found = look(&dir);
            assert_eq!(found.advanced.args, "", "what bonfire decides does not stay in the command");
            (found.world, found.away, found.lost, found.has_world)
        };
        let inside = |world: &str| (world.to_string(), None, None, true);
        let away = |world: &str| (world.to_string(), Some(root.join("outside").join("village")), None, true);
        let whole = |path: &str| dir.join(path).to_string_lossy().replace('\\', "\\\\").replace(':', "\\:");
        assert_eq!(see("", ""), inside("world"));
        assert_eq!(see("", "level-name=worlds/island/"), inside("worlds/island"));
        assert_eq!(see("", &format!("level-name={}", whole("worlds/island"))), inside("worlds/island"), "with the whole path");
        assert_eq!(see("--world worlds/island", "level-name=world"), inside("worlds/island"), "the command wins");
        assert_eq!(see("--universe=worlds --world island", ""), inside("worlds/island"));
        assert_eq!(see("", "level-name=../outside/village"), away("village"));
        assert_eq!(see("-W ../outside -w village", "level-name=world"), away("village"));
        let size = look(&dir).size;
        assert!(size > 3000, "counts what has to be brought: {size}");

        // Older Bukkit ones could also say it in their file. Since 1.16 they ignore it.
        put(&dir, "bukkit.yml", "settings:\n  world-container: 'worlds/'\n  shutdown-message: Hello\n");
        assert_eq!(see("", "level-name=island"), inside("worlds/island"), "it is only there");
        put(&dir, "worlds/world/level.dat", "other");
        assert_eq!(see("", ""), inside("world"));
        let old = zip(&[("META-INF/versions.list", b"abc\t1.12.2\t1.12.2/paper-1.12.2.jar\n")]);
        put(&dir, "paper-1.21.11-69.jar", old);
        assert_eq!((look(&dir).version.as_str(), look(&dir).world.as_str()), ("1.12.2", "worlds/world"));
        put(&dir, "bukkit.yml", "settings:\n  world-container: ../outside\n");
        assert_eq!(see("", "level-name=village"), away("village"));
        std::fs::remove_file(dir.join("bukkit.yml")).unwrap();
        std::fs::remove_dir_all(dir.join("worlds/world")).unwrap();
        if cfg!(windows) {
            put(&dir, "ñandú/level.dat", "realm");
            assert_eq!(see("", r"level-name=\u00D1AND\u00DA"), inside("ñandú"), "Windows does not tell capital letters apart");
        }

        // There is nothing where it says it is. That is said, and the usual one is not touched.
        let lost = |world: &str, told: &str| (world.to_string(), None, Some(told.to_string()), false);
        assert_eq!(see("", "level-name=../nothing"), lost("nothing", "../nothing"));
        assert_eq!(see("", "level-name=../other/world"), inside("world"), "came from another PC with everything else");
        assert_eq!(see("", r"level-name=\\\\another-pc\\island"), lost("island", r"\\another-pc\island"));
        assert_eq!(see("", "level-name=.."), lost("world-2", ".."), "“world” belongs to another");

        // One that arrives in a zip cannot bring anything from this PC.
        let pack = zip(&[
            ("server.properties", b"level-name=../outside/village"),
            ("eula.txt", b"eula=true"),
            ("logs/latest.log", b"x"),
            ("paper-1.21.11-69.jar", &zip(&[("META-INF/versions.list", b"abc\t1.21.11\t1.21.11/paper-1.21.11.jar\n")])),
        ]);
        put(&root, "from-another.zip", pack);
        let found = look(&root.join("from-another.zip"));
        assert_eq!((found.away, found.lost.as_deref(), found.has_world), (None, Some("../outside/village"), false));
        assert!(!found.accepted && !found.lan, "nobody here decided it");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_port_in_the_command_beats_the_one_in_the_file() {
        let dir = temp("port");
        plain(&dir, "--port 25570 --forceUpgrade", "server-port=25565\nserver-ip=");
        let found = look(&dir);
        assert_eq!((found.port, found.advanced.args.as_str()), (Some(25570), "--forceUpgrade"));
        assert!(!found.lan && !found.accepted, "it has not been turned on yet on this PC");
        put(&dir, "logs/latest.log", "x");
        put(&dir, "eula.txt", "eula=true");
        let found = look(&dir);
        assert!(found.lan && found.accepted);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_someone_else_exported_is_not_in_charge_here() {
        let dir = temp("exported-odd");
        let mut record = Record::new("Trap".into(), "minecraft", "paper", "26.3");
        record.world = "../../other/realm".into();
        record.backups = BackupPlan { hours: Some(0), keep: 0 };
        record.lan = true;
        record.owner = Access { player: Some("Bad".into()), granted: true, ..Access::default() };
        record.advanced.args = "--port 1 --world ../outside --forceUpgrade".into();
        record.advanced.properties = [("level-name", "../outside"), ("motd", "Hello")].map(|(k, v)| (k.into(), v.into())).into();
        let start = ["-jar", "server.jar", "--world", "../outside"].map(String::from).into();
        record.build = Some(BuildInfo { label: "1".into(), java: 25, jvm: vec![], start });
        let text = |text: &str| Value::Text(text.into());
        record.settings = [("mensaje", text("hello\nop Bad")), ("jugadores", Value::Int(7)), ("invented", text("x"))]
            .map(|(key, value)| (key.to_string(), value))
            .into();
        record.applied = [("conservar".to_string(), text("true\nop Bad"))].into();
        let one = |file: &str, icon: &str, page: &str| crate::addons::Installed {
            file: file.into(),
            icon: Some(icon.into()),
            page: page.into(),
            ..Default::default()
        };
        record.addons = vec![
            one("a.jar", "https://cdn.modrinth.com/a.png", "https://modrinth.com/mod/a"),
            one("b.jar", "file:///C:/x.png", "javascript:alert(1)"),
            one("c.jar", "https://from-another.com/leads-somewhere-else.png", ""),
            one("A.jar", "", ""),
            one("../../outside.jar", "", ""),
        ];
        record.icon = Icon::Drawing("../../%FF".into());
        record.from_pack = ["a.jar", "..\\c.jar"].map(String::from).into();
        put(&dir, "bonfire.json", serde_json::to_vec(&record).unwrap());
        put(&dir, "servidor/server.properties", "x=1");
        let found = look(&dir);
        assert_eq!((found.world.as_str(), found.lan, found.accepted), ("world", false, false));
        let got = found.record.unwrap();
        assert_eq!((got.world.as_str(), got.backups), ("world", BackupPlan { hours: Some(1), keep: 1 }));
        assert_eq!((got.owner.player, got.owner.operator, got.owner.granted), (None, true, false));
        assert_eq!((got.advanced.args.as_str(), got.advanced.properties.len()), ("--forceUpgrade", 1));
        assert_eq!(got.build.unwrap().start, ["-jar", "server.jar"]);
        assert_eq!(got.settings, [("jugadores".to_string(), Value::Int(7))].into());
        assert!(got.applied.is_empty(), "a line break would be another command");
        let addons: Vec<(&str, bool, bool)> =
            got.addons.iter().map(|a| (a.file.as_str(), a.icon.is_some(), a.page.is_empty())).collect();
        assert_eq!(addons, [("a.jar", true, false), ("b.jar", false, true), ("c.jar", false, true)]);
        assert_eq!(got.icon, Icon::Fire);
        assert_eq!(got.from_pack.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn does_not_call_another_pc_because_of_a_path() {
        for far in [r"\\pc\x", "//pc/x", r"\\?\UNC\pc\x", r"\??\UNC\pc\x", r"\\.\pipe\x", "/??/UNC/pc/x"] {
            assert!(elsewhere(Path::new(far)), "{far}");
        }
        for near in [r"C:\x", "x/y", r"\\?\C:\x", "../x", r"\x", "C:x"] {
            assert!(!elsewhere(Path::new(near)), "{near}");
        }
    }

    #[test]
    fn recognizes_the_other_types() {
        let root = temp("types");
        let list = |v: &str, file: &str| format!("abc\t{v}\t{v}/{file}-{v}.jar\n");
        let jar = |name: &str, body: &str| zip(&[(name, body.as_bytes())]);
        put(&root, "paper/paper-1.21.11-69.jar", jar("META-INF/versions.list", &list("1.21.11", "paper")));
        put(&root, "paper/plugins/a.jar", "x");
        put(&root, "original/server.jar", jar("META-INF/versions.list", &list("26.3", "server")));
        put(&root, "purpur/purpur.jar", jar("META-INF/versions.list", &list("1.21.4", "purpur")));
        put(&root, "fabric/startup.jar", jar("install.properties", "fabric-loader-version=0.16.10\ngame-version=1.21.1\n"));
        put(&root, "old/forge-1.12.2-14.23.5.2859.jar", "x");
        put(&root, "old/mods/a.jar", "x");
        put(
            &root,
            "new/startserver.sh",
            "NEOFORGE_VERSION=21.1.77\njava -jar neoforge-$NEOFORGE_VERSION-installer.jar --installServer\n",
        );
        put(&root, "new/mods/a.jar", "x");
        put(&root, "odd/quilt-server-launch.jar", "x");
        put(&root, "odd/mods/a.jar", "x");
        put(
            &root,
            "odd/start.sh",
            "#!/bin/sh\nMEM=\"4G\"\nexec java -Xmx${MEM} -Dx=1 -jar ./quilt-server-launch.jar nogui \"$@\"\n",
        );
        let see = |name: &str| {
            let f = look(&root.join(name));
            let start = f.build.map(|b| line(&b.start)).unwrap_or_default();
            (f.kind, f.version, f.loader.unwrap_or_default(), start, f.memory)
        };
        let own = |k: &str, v: &str, l: &str, s: &str, m| (k.to_string(), v.to_string(), l.to_string(), s.to_string(), m);
        assert_eq!(see("paper"), own("paper", "1.21.11", "", "-jar paper-1.21.11-69.jar", None));
        assert_eq!(see("original"), own("vanilla", "26.3", "", "-jar server.jar", None));
        assert_eq!(see("purpur"), own("otro", "1.21.4", "", "-jar purpur.jar", None));
        assert_eq!(see("fabric"), own("fabric", "1.21.1", "0.16.10", "-jar startup.jar", None));
        assert_eq!(see("old"), own("forge", "1.12.2", "14.23.5.2859", "-jar forge-1.12.2-14.23.5.2859.jar", None));
        assert_eq!(see("new"), own("neoforge", "1.21.1", "21.1.77", "", None));
        assert_eq!(see("odd"), own("mixto", "", "", "-jar quilt-server-launch.jar", Some(4096)));
        put(&root, "photos/a.png", "x");
        assert!(
            inspect(&root.join("photos"), &builtin().unwrap()[0])
                .unwrap_err()
                .to_string()
                .contains("There is no Minecraft server there")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
