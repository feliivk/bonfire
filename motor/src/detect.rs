//! Averigua qué es una carpeta o un archivo que trae el usuario: un servidor
//! que ya funcionaba, un modpack, la instancia de otro launcher o algo exportado
//! desde bonfire.

use crate::command::{line, split_memory, words};
use crate::launchers;
use crate::loaders::{ARGS_FILE, HOMES};
use crate::packs;
use crate::profile::{Profile, Source, Value};
use crate::renew::{pack_order, version_in};
use crate::server::{Advanced, BuildInfo, PackInfo, Record, usual_world};
use crate::sources::neoforge_game;
use crate::tree::Tree;
use crate::version::Version;
use crate::worlds::{self, World};
use crate::{java, properties};
use anyhow::{Context, Result, bail, ensure};
use regex_lite::{Captures, Regex};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};
use zip::ZipArchive;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// Los archivos de un servidor, tal cual.
    Server,
    /// Salió de «Exportar».
    Export,
    /// Una lista de mods para descargar.
    Pack,
    /// El Minecraft con mods de otro launcher.
    Instance,
}

/// Lo que se averiguó antes de traerlo.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub shape: Shape,
    pub name: String,
    pub kind: String,
    /// Vacía si no hubo forma de saberla.
    pub version: String,
    pub loader: Option<String>,
    /// Ya está montado: basta con copiarlo.
    pub build: Option<BuildInfo>,
    pub advanced: Advanced,
    pub memory: Option<u32>,
    pub world: String,
    pub has_world: bool,
    pub settings: BTreeMap<String, Value>,
    /// Los que ya estaban puestos en el mundo.
    pub applied: BTreeMap<String, Value>,
    pub port: Option<u16>,
    pub lan: bool,
    pub icon: Option<Vec<u8>>,
    pub mods: usize,
    /// Los nombres de los de un servidor, que dicen de qué modpack salió.
    pub(crate) files: Vec<String>,
    pub size: u64,
    /// Alguien lo tiene encendido ahora mismo.
    pub running: bool,
    /// Ya se habían aceptado las condiciones del juego en este PC.
    pub accepted: bool,
    /// El modpack que sigue, si se sabe.
    pub pack: Option<PackInfo>,
    /// Los mundos de un jugador con los que se podría empezar.
    pub saves: Vec<World>,
    /// El que eligió el usuario de esos.
    pub follow: Option<PathBuf>,
    pub(crate) record: Option<Box<Record>>,
}

/// Lo que no se trae: se vuelve a crear, o son copias que siguen en su sitio.
const LEFT: [&str; 4] = ["logs", "crash-reports", "backups", "simplebackups"];

impl Shape {
    /// Dónde va cada archivo al traerlo, o nada si se queda.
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
    // Quizá se eligió la carpeta de encima.
    let mut inside: Vec<&str> =
        tree.files.keys().filter_map(|f| f.strip_suffix("/server.properties")).filter(|f| f.matches('/').count() < 2).collect();
    inside.truncate(6);
    match (tree.folder(), &inside[..]) {
        (Some(root), [one]) => inspect(&root.join(one), game),
        (Some(_), [_, ..]) => bail!("Ahí hay más de un servidor. Elige la carpeta de uno: {}.", inside.join(", ")),
        _ if worlds::open(path).is_ok() => bail!("Eso es un mundo, no un servidor. Elígelo en «De cero», en el apartado Mundo."),
        _ => bail!("Ahí no hay ningún servidor de {}. Elige la carpeta donde está server.properties.", game.name),
    }
}

fn exported(path: &Path, tree: &Tree, game: &Profile) -> Result<Found> {
    let raw = tree.bytes("bonfire.json", 8 << 20).context("Falta bonfire.json")?;
    let record: Record =
        serde_json::from_slice(&raw).context("Ese archivo lo hizo una versión de bonfire más nueva o está dañado.")?;
    ensure!(record.game == game.id, "Es de un juego que bonfire todavía no conoce.");
    let kind = game.kind(&record.kind)?;
    let folder = kind.addons.as_ref().map(|a| format!("servidor/{}", a.folder)).unwrap_or_default();
    Ok(Found {
        path: path.into(),
        shape: Shape::Export,
        name: record.name.clone(),
        kind: record.kind.clone(),
        version: record.version.clone(),
        loader: record.loader.clone().or_else(|| record.build.as_ref().map(|b| b.label.clone()).filter(|l| !l.is_empty())),
        build: record.build.clone().filter(|b| kind.source == Source::Own || mounted(tree, "servidor/", &b.start)),
        // Es una ruta del PC donde se hizo.
        advanced: Advanced { java: None, ..record.advanced.clone() },
        memory: Some(record.memory),
        world: record.world.clone(),
        has_world: tree.has(&format!("servidor/{}/level.dat", record.world)),
        settings: record.settings.clone(),
        applied: record.applied.clone(),
        port: Some(record.port),
        lan: record.lan,
        icon: tree.bytes("icono.png", 4 << 20),
        mods: jars(tree, &folder).len(),
        files: vec![],
        size: weigh(tree, Shape::Export),
        running: record.process.is_some() && in_use(tree, &format!("servidor/{}", record.world)),
        accepted: false,
        pack: record.pack.clone(),
        saves: vec![],
        follow: None,
        record: Some(Box::new(record)),
    })
}

fn weigh(tree: &Tree, shape: Shape) -> u64 {
    tree.files.iter().filter(|(name, _)| shape.place(name).is_some()).map(|(_, size)| size).sum()
}

pub(crate) fn jars(tree: &Tree, folder: &str) -> Vec<String> {
    tree.under(folder).filter(|f| !f.contains('/') && f.ends_with(".jar")).map(String::from).collect()
}

impl Found {
    /// Si en este PC se juega con un modpack que lleva esos mismos mods, es ese.
    pub(crate) fn recognize(mut self, launchers: &[PathBuf]) -> Found {
        if self.pack.is_none()
            && let Some((mut pack, _)) = launchers::pack_of(launchers, &self.files)
        {
            // El nombre de lo que se descarga dice su versión, que puede no ser la
            // que se juega aquí. Sin saber su Minecraft, se confundiría con él.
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

fn in_use(tree: &Tree, world: &str) -> bool {
    tree.folder().is_some_and(|root| worlds::in_use(&root.join(world)))
}

/// Si lo que hay que abrir está de verdad ahí.
fn mounted(tree: &Tree, at: &str, start: &[String]) -> bool {
    match start {
        [jar, file, ..] if jar == "-jar" => tree.has(&format!("{at}{file}")),
        [args, ..] if args.starts_with('@') => tree.has(&format!("{at}{}", &args[1..])),
        _ => false,
    }
}

/// Con qué funciona, según lo que hay en la carpeta.
#[derive(Clone, Debug, Default, PartialEq)]
struct Program {
    source: Option<Source>,
    version: Option<String>,
    loader: Option<String>,
    /// Ya está montado y se enciende así.
    start: Option<Vec<String>>,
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
    let line_of = |key: &str| lines.iter().find(|(k, _)| k == key).map(|(_, v)| v.trim().to_string());
    let world = properties::world(&lines).unwrap_or_else(usual_world);
    let level = worlds::from(Path::new(&world), &world, &|file| tree.bytes(&format!("{world}/{file}"), 64 << 20)).ok();
    let version = program.version.clone().or_else(|| level.as_ref()?.version.clone());
    let version = version.filter(|v| Version::parse(v).is_some()).unwrap_or_default();

    let files = jars(tree, "mods");
    let modded = !files.is_empty();
    let source = program.source.unwrap_or(Source::Own);
    if source == Source::Own && program.start.is_none() {
        program.start = Some(used).filter(|s| mounted(tree, "", s));
    }
    // De uno desconocido solo se sabe encender lo que ya está montado.
    ensure!(
        source != Source::Own || program.start.is_some(),
        "No encontré cómo se enciende ese servidor. Falta su archivo .bat o el .jar que abre."
    );
    let of_source = game.kinds.iter().find(|k| k.source == source && (source != Source::Own || (k.id == "mixto") == modded));
    let kind = of_source.with_context(|| format!("Ese tipo de servidor de {} no se puede manejar con bonfire.", game.name))?;
    let build = program.start.map(|start| BuildInfo {
        label: program.loader.clone().unwrap_or_default(),
        java: java::needed(&version),
        jvm: vec![],
        start,
    });

    let (mut settings, own) = game.adopt(&version, &lines);
    // Las reglas cambiaron de nombre: valen los de la versión que lo guardó.
    let applied = level.as_ref().map(|l| game.adopt_rules(l.version.as_ref().unwrap_or(&version), &l.rules)).unwrap_or_default();
    settings.extend(applied.clone());
    // Forge deja las opciones de Java en este archivo aunque no haya script.
    let options = script.as_ref().map(|s| s.jvm.clone()).unwrap_or_else(|| args_file(tree, "user_jvm_args.txt"));
    let (memory, options) = split_memory(options);
    let shape = Shape::Server;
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
            args: line(&script.map(|s| s.args).unwrap_or_default()),
            properties: own,
        },
        memory,
        has_world: tree.has(&format!("{world}/level.dat")),
        settings,
        applied,
        port: line_of("server-port").and_then(|p| p.parse().ok()),
        lan: tree.has("server.properties") && line_of("server-ip").is_none_or(|ip| ip.is_empty() || ip == "0.0.0.0"),
        icon: tree.bytes("server-icon.png", 1 << 20),
        mods: if modded { files.len() } else { jars(tree, "plugins").len() },
        files,
        size: weigh(tree, shape),
        running: in_use(tree, &world),
        accepted: tree.folder().is_some() && tree.text("eula.txt").is_some_and(|t| accepted(&t)),
        world,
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
    if name.trim().is_empty() { "Servidor".into() } else { name.trim().into() }
}

// ── Forge, NeoForge y los jar ─────────────────────────────────

fn numbers(text: &str) -> Vec<u32> {
    text.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

/// Lo que dejó un instalador. Si hay varios, el que usa el script.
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

/// Lee archivos pequeños de dentro de un jar.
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
    // Primero el que abre el script y después los más grandes, que son
    // servidores enteros.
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
        // Huella, versión y ruta, separadas por tabuladores.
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

/// Un servidor sin montar suele decir en algún archivo qué hay que instalar.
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
    // El nombre del instalador lo dice todo: `forge-1.20.1-47.4.0-installer.jar`.
    let name = Regex::new(r"(neoforge|forge)-(\d[\w.]*(?:-[\w.]+)*?)-installer\.jar").unwrap();
    let root = tree.files.keys().filter(|f| !f.contains('/')).cloned();
    if let (None, Some((which, full))) = (
        &out.source,
        root.chain(facts.values().cloned()).find_map(|t| name.captures(&t).map(|f| (f[1].to_string(), f[2].to_string()))),
    ) {
        out.source = Some(if which == "forge" { Source::Forge } else { Source::NeoForge });
        out.loader = Some(full);
    }
    // Con la versión de Minecraft delante, se separan.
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

// ── Los scripts ───────────────────────────────────────────────

/// Lo que decía un `.bat` o un `.sh` que se abría para encenderlo.
#[derive(Clone, Debug, Default, PartialEq)]
struct Script {
    java: Option<PathBuf>,
    jvm: Vec<String>,
    start: Vec<String>,
    args: Vec<String>,
}

struct Scripts {
    best: Option<Script>,
    /// Las variables de todos, con el nombre en minúsculas.
    facts: HashMap<String, String>,
}

fn scripts(tree: &Tree) -> Scripts {
    let (mut all, mut facts) = (vec![], HashMap::new());
    let ends = |f: &str, all: &[&str]| all.iter().any(|e| f.to_ascii_lowercase().ends_with(e));
    for name in tree.files.keys().filter(|f| !f.contains('/') && ends(f, &[".bat", ".cmd", ".sh"])) {
        let Some(text) = tree.text(name) else { continue };
        let (script, told) = understand(tree, &text);
        facts.extend(told);
        if let Some(script) = script {
            let changed = tree.folder().and_then(|root| root.join(name).metadata().ok()?.modified().ok());
            let native = ends(name, &[".sh"]) != cfg!(windows);
            // El que apunta a un Java que existe lo preparó alguien aquí.
            all.push(((script.java.is_some(), native, changed.unwrap_or(SystemTime::UNIX_EPOCH)), script));
        }
    }
    Scripts { best: all.into_iter().max_by_key(|(rank, _)| *rank).map(|(_, script)| script), facts }
}

/// Lo que pueden ocupar entre todas las variables de un archivo. Los de verdad no
/// pasan de unos KB, y uno puede estar escrito para que crezcan sin fin.
const ROOM: usize = 256 << 10;

/// Cambia las variables de una línea por su valor.
fn expand(text: &str, vars: &HashMap<String, String>, room: &mut usize) -> String {
    static RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%~dp0\\?|%(\w+)%|\$\{(\w+)(?::?-([^}]*))?\}|\$(\w+)").unwrap());
    let mut text = text.to_string();
    // Unas pueden usar otras.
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

/// Un archivo de opciones de Java: separadas por espacios, con comentarios.
fn args_file(tree: &Tree, name: &str) -> Vec<String> {
    let text = tree.text(name).unwrap_or_default();
    text.lines().filter(|l| !l.trim_start().starts_with('#')).flat_map(words).collect()
}

/// Una ruta de otro PC de la red. Solo con mirar si existe, Windows ya le manda
/// el nombre de usuario y una prueba de la contraseña.
fn elsewhere(path: &Path) -> bool {
    match path.components().next() {
        Some(Component::Prefix(start)) => !matches!(start.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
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
        // En Linux se escribe sin `.exe`, y en Windows también funciona.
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

// ── Los que ya hay en el PC ───────────────────────────────────

/// Donde no hay servidores y sí muchísimos archivos.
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

/// Busca carpetas de servidores cerca de donde la gente suele ponerlos. Se
/// rinde a los pocos segundos: es una ayuda, no un registro del disco.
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

/// Los discos de este PC.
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
    fn reconoce_un_forge_que_ya_funcionaba() {
        let root = temp("forge");
        let dir = root.join("cursed-walking");
        let home = "libraries/net/minecraftforge/forge/1.20.1-47.4.0";
        put(&root, "java17/bin/java.exe", "x");
        put(&root, "java17/bin/java", "x");
        put(&dir, &format!("{home}/{ARGS_FILE}"), "--launchTarget forgeserver");
        put(&dir, "run.bat", format!("REM Forge\r\njava @user_jvm_args.txt @{home}/win_args.txt %*\r\npause\r\n"));
        put(
            &dir,
            "iniciar.bat",
            format!(
                "@echo off\r\ncd /d \"%~dp0\"\r\nset \"JAVA={}\"\r\n\"%JAVA%\" @user_jvm_args.txt @{home}/win_args.txt nogui %*\r\n",
                root.join("java17/bin/java.exe").display()
            ),
        );
        put(&dir, "user_jvm_args.txt", "# Memoria\n-Xms8G\n-Xmx8G\n-XX:+UseG1GC -Dx=y\n");
        put(&dir, "server.jar", "un arrancador que no es el servidor");
        put(
            &dir,
            "server.properties",
            "server-port=25570\nserver-ip=\nlevel-name=world\nwhite-list=true\nmax-players=6\ndifficulty=raro\n",
        );
        put(&dir, "eula.txt", "#comentario\neula = true\n");
        for file in ["mods/a.jar", "mods/b.jar", "mods/dentro/c.jar", "logs/latest.log", "world/session.lock"] {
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
        assert_eq!(found.advanced.properties["difficulty"], "raro", "lo que no encaja se respeta");
        let kept = |f: &str| found.shape.place(f).is_some();
        assert!(kept("mods/a.jar") && kept("world/level.dat") && !kept("logs/latest.log") && !kept("world/session.lock"));

        // Con la carpeta de encima también vale, si solo hay uno.
        assert_eq!(look(&root).path, dir);
        put(&root, "otro/server.properties", "");
        assert!(inspect(&root, &builtin().unwrap()[0]).unwrap_err().to_string().contains("más de un servidor"));
        assert_eq!(nearby(std::slice::from_ref(&root)), [dir.clone(), root.join("otro")]);

        // Encendido, Minecraft tiene bloqueado su mundo.
        let lock = File::options().write(true).open(dir.join("world/session.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(look(&dir).running);
        drop(lock);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Los archivos de Descargas se miran solos, así que mirarlos no puede hacer daño.
    #[test]
    fn un_archivo_malicioso_no_cuelga_nada_ni_sale_a_la_red() {
        let dir = temp("malicioso");
        put(&dir, "nada.txt", "x");
        let tree = Tree::open(&dir).unwrap();
        let bomb = format!("set A=0123456789\r\n{}java -jar %A%\r\n", "set A=%A%%A%%A%\r\n".repeat(5000));
        let from = Instant::now();
        let (_, vars) = understand(&tree, &bomb);
        assert!(vars["a"].len() < 3 * ROOM);
        assert!(from.elapsed() < Duration::from_secs(5), "tardó {:?}", from.elapsed());
        #[cfg(windows)]
        for (path, other) in [(r"\\otro-pc\java\java.exe", true), ("//otro-pc/java/java.exe", true), (r"C:\Java\java.exe", false)]
        {
            assert_eq!(elsewhere(Path::new(path)), other, "{path}");
        }
        assert!(!elsewhere(Path::new("java17/bin/java.exe")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reconoce_un_paquete_oficial_sin_montar() {
        let dir = temp("oficial");
        let files: Vec<(&str, &[u8])> = vec![
            ("Cursed Walking v3/forge-auto-install.txt", b"minecraftVersion=1.20.1\nloaderType=Forge\nloaderVersion=47.4.0\n"),
            ("Cursed Walking v3/mods/a.jar", b"a"),
            ("Cursed Walking v3/server.jar", b"arrancador"),
            ("Cursed Walking v3/start_server.bat", b"java @user_jvm_args.txt -jar server.jar nogui\r\npause"),
            ("Cursed Walking v3/user_jvm_args.txt", b"-Xmx6G"),
            ("Cursed Walking v3/eula.txt", b"eula=true"),
        ];
        put(&dir, "cursed-walking-server-pack.zip", zip(&files));
        let found = look(&dir.join("cursed-walking-server-pack.zip"));
        assert_eq!((found.name.as_str(), found.kind.as_str(), found.version.as_str()), ("Cursed walking", "forge", "1.20.1"));
        assert_eq!((found.loader.as_deref(), &found.build, found.memory), (Some("47.4.0"), &None, Some(6144)));
        assert!(!found.accepted, "lo aceptó quien hizo el paquete, no el usuario");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reconoce_los_demas_tipos() {
        let root = temp("tipos");
        let list = |v: &str, file: &str| format!("abc\t{v}\t{v}/{file}-{v}.jar\n");
        let jar = |name: &str, body: &str| zip(&[(name, body.as_bytes())]);
        put(&root, "paper/paper-1.21.11-69.jar", jar("META-INF/versions.list", &list("1.21.11", "paper")));
        put(&root, "paper/plugins/a.jar", "x");
        put(&root, "original/server.jar", jar("META-INF/versions.list", &list("26.3", "server")));
        put(&root, "purpur/purpur.jar", jar("META-INF/versions.list", &list("1.21.4", "purpur")));
        put(&root, "fabric/arranque.jar", jar("install.properties", "fabric-loader-version=0.16.10\ngame-version=1.21.1\n"));
        put(&root, "viejo/forge-1.12.2-14.23.5.2859.jar", "x");
        put(&root, "viejo/mods/a.jar", "x");
        put(
            &root,
            "nuevo/startserver.sh",
            "NEOFORGE_VERSION=21.1.77\njava -jar neoforge-$NEOFORGE_VERSION-installer.jar --installServer\n",
        );
        put(&root, "nuevo/mods/a.jar", "x");
        put(&root, "raro/quilt-server-launch.jar", "x");
        put(&root, "raro/mods/a.jar", "x");
        put(
            &root,
            "raro/start.sh",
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
        assert_eq!(see("fabric"), own("fabric", "1.21.1", "0.16.10", "-jar arranque.jar", None));
        assert_eq!(see("viejo"), own("forge", "1.12.2", "14.23.5.2859", "-jar forge-1.12.2-14.23.5.2859.jar", None));
        assert_eq!(see("nuevo"), own("neoforge", "1.21.1", "21.1.77", "", None));
        assert_eq!(see("raro"), own("mixto", "", "", "-jar quilt-server-launch.jar", Some(4096)));
        put(&root, "fotos/a.png", "x");
        assert!(inspect(&root.join("fotos"), &builtin().unwrap()[0]).unwrap_err().to_string().contains("no hay ningún servidor"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
