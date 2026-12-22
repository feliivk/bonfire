//! Las instancias de otros launchers: el Minecraft con el que ya se juega, con
//! sus mods puestos. De ahí sale un servidor igual sin descargarlos otra vez, y
//! lo que el launcher apuntó de cada uno sirve para ponerles nombre.

use crate::addons::{self, Installed};
use crate::detect::{self, Found, Shape, pretty};
use crate::engine::Engine;
use crate::files;
use crate::packs::{self, Target};
use crate::profile::{Profile, Source};
use crate::programs::{Program, Run};
use crate::providers::{Provider, is_picture};
use crate::server::{Advanced, PackInfo, Server, usual_world};
use crate::setup::{Place, adding};
use crate::tree::Tree;
use crate::worlds::{self, World};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, NaiveDateTime, Utc};
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, de};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// La ficha de una instancia de Prism Launcher, MultiMC o PolyMC.
const PRISM: &str = "mmc-pack.json";
/// La de la aplicación de CurseForge.
const CURSE: &str = "minecraftinstance.json";

/// Prism Launcher y sus parientes: su carpeta de datos, el archivo de sus ajustes
/// y cómo se llaman. Son los que saben abrir una instancia ya dentro de un servidor.
const FAMILY: [(&str, &str, &str); 3] = [
    ("PrismLauncher", "prismlauncher.cfg", "Prism Launcher"),
    ("PolyMC", "polymc.cfg", "PolyMC"),
    ("multimc", "multimc.cfg", "MultiMC"),
];

/// Cómo llama Prism Launcher a la carpeta del juego.
const GAMES: [&str; 2] = ["minecraft", ".minecraft"];

/// Lo que cada pieza de Prism Launcher significa aquí.
const PIECES: [(&str, Source); 3] =
    [("net.neoforged", Source::NeoForge), ("net.minecraftforge", Source::Forge), ("net.fabricmc.fabric-loader", Source::Fabric)];

/// Lo que un servidor siempre usa.
const OURS: [&str; 5] = ["mods", "config", "defaultconfigs", "kubejs", "scripts"];

/// Lo que es de quien juega, o lo que el juego vuelve a crear.
const THEIRS: [&str; 24] = [
    "assets",
    "backups",
    "bin",
    "crash-reports",
    "downloads",
    "emotes",
    "essential",
    "journeymap",
    "libraries",
    "local",
    "logs",
    "natives",
    "resourcepacks",
    "runtime",
    "saves",
    "schematics",
    "screenshots",
    "server-resource-packs",
    "shaderpacks",
    "simplebackups",
    "stats",
    "texturepacks",
    "versions",
    "voicechat_recordings",
];
const THEIRS_TOO: [&str; 5] = [".", "distant_horizons", "fancymenu", "replay", "xaero"];

/// Una carpeta que nadie conoce y pesa más que esto no es configuración.
const HEAVY: u64 = 256 << 20;

/// Una instancia ya leída.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Instance {
    name: String,
    target: Target,
    /// Dónde está el juego dentro de la instancia, con su barra al final. Vacío
    /// si es la misma carpeta.
    game: String,
    icon: Option<Vec<u8>>,
    pack: Option<PackInfo>,
    /// Las carpetas que se copian además de las de siempre.
    more: HashSet<String>,
    /// Lo que el launcher apuntó de cada mod, por su archivo.
    cards: HashMap<String, Card>,
}

/// Un mod, según el launcher que lo instaló.
#[derive(Clone, Debug, PartialEq)]
struct Card {
    record: Installed,
    /// La huella SHA-1, si la apuntó.
    sha1: String,
}

pub(crate) fn read(tree: &Tree) -> Result<Option<Instance>> {
    if tree.has(PRISM) && tree.has("instance.cfg") {
        return prism(tree).map(Some);
    }
    if tree.has(CURSE) { curse(tree).map(Some) } else { Ok(None) }
}

/// Si esa carpeta es la del juego de una instancia, la de la instancia entera.
pub(crate) fn whole(path: &Path) -> Option<&Path> {
    path.parent().filter(|up| up.join(PRISM).is_file() && !path.join(PRISM).exists())
}

// ── Prism Launcher y parientes ────────────────────────────────

/// Las líneas `clave=valor` de su configuración.
fn ini(text: &str) -> HashMap<String, String> {
    let pair = |line: &str| {
        let (key, value) = line.split_once('=')?;
        Some((key.trim().to_string(), unquote(value.trim())))
    };
    text.lines().filter(|l| !l.starts_with(['[', '#', ';'])).filter_map(pair).collect()
}

/// Lo que va entre comillas trae escrito con barras lo que no es texto simple.
fn unquote(value: &str) -> String {
    let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
    let (mut out, mut rest) = (String::new(), value.chars().peekable());
    while let Some(c) = rest.next() {
        match (c, if c == '\\' { rest.next() } else { None }) {
            ('\\', Some('x')) => {
                let mut code = 0;
                for _ in 0..4 {
                    let Some(digit) = rest.peek().and_then(|c| c.to_digit(16)) else { break };
                    code = code * 16 + digit;
                    rest.next();
                }
                out.extend(char::from_u32(code));
            }
            ('\\', Some('n' | 'r' | 't')) => out.push(' '),
            ('\\', Some(other)) => out.push(other),
            _ => out.push(c),
        }
    }
    out
}

#[derive(Deserialize)]
struct Pieces {
    components: Vec<Piece>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Piece {
    uid: String,
    version: Option<String>,
    cached_version: Option<String>,
}

/// Qué Minecraft usa, según su ficha.
fn prism_target(raw: &[u8]) -> Result<Target> {
    let list: Pieces = serde_json::from_slice(raw).context("La ficha de esa instancia está dañada.")?;
    let piece = |uid: &str| {
        let found = list.components.iter().find(|c| c.uid == uid)?;
        found.version.clone().or(found.cached_version.clone())
    };
    ensure!(piece("org.quiltmc.quilt-loader").is_none(), "Esa instancia usa Quilt, y bonfire todavía no sabe montarlo.");
    let version = piece("net.minecraft").context("Esa instancia no dice qué Minecraft usa.")?;
    let loader = PIECES.iter().find_map(|(uid, source)| Some((*source, piece(uid)?)));
    let (source, loader) = loader.map_or((Source::Mojang, None), |(source, loader)| (source, Some(loader)));
    Ok((source, version, loader))
}

fn prism(tree: &Tree) -> Result<Instance> {
    let target = prism_target(&tree.bytes(PRISM, 4 << 20).unwrap_or_default())?;
    let told = ini(&tree.text("instance.cfg").unwrap_or_default());
    let get = |key: &str| told.get(key).filter(|v| !v.trim().is_empty()).cloned();
    let game = GAMES.into_iter().find(|g| tree.under(g).next().is_some()).unwrap_or(GAMES[0]);
    // Al instalar un modpack, apunta lo que copió fuera de la lista de mods.
    let lists = ["flame/overrides.txt", "mrpack/overrides.txt", "mrpack/server-overrides.txt"];
    let brought: Vec<String> = lists.iter().filter_map(|f| tree.text(f)).flat_map(|t| folders(t.lines())).collect();
    let index = format!("{game}/mods/.index");
    let cards = tree.under(&index).filter_map(|file| prism_card(&tree.text(&format!("{index}/{file}"))?)).collect();
    Ok(Instance {
        name: get("name").unwrap_or_default(),
        target,
        icon: get("iconKey").and_then(|key| picture(tree, &key)),
        pack: prism_pack(&told),
        more: more(tree, game, brought),
        game: format!("{game}/"),
        cards,
    })
}

/// El modpack que sigue una instancia, según su configuración.
fn prism_pack(told: &HashMap<String, String>) -> Option<PackInfo> {
    let get = |key: &str| told.get(key).filter(|v| !v.trim().is_empty()).cloned();
    let provider = match get("ManagedPackType")?.as_str() {
        "flame" => Provider::CurseForge,
        "modrinth" => Provider::Modrinth,
        _ => return None,
    };
    let project = get("ManagedPackID").filter(|_| get("ManagedPack").as_deref() == Some("true"))?;
    Some(PackInfo {
        provider,
        slug: project.clone(),
        project,
        title: get("ManagedPackName").or(get("name")).unwrap_or_default(),
        upload: get("ManagedPackVersionID").unwrap_or_default(),
        version: get("ManagedPackVersionName").unwrap_or_default(),
        icon: None,
    })
}

/// Un archivo de los que Prism Launcher guarda por cada mod.
fn prism_card(text: &str) -> Option<(String, Card)> {
    let data: toml::Table = text.parse().ok()?;
    let word = |table: Option<&toml::Value>, key: &str| match table?.get(key)? {
        toml::Value::String(text) => Some(text.clone()),
        toml::Value::Integer(number) => Some(number.to_string()),
        _ => None,
    };
    let own = |key: &str| data.get(key).and_then(|v| v.as_str()).map(String::from);
    let (file, update, download) = (own("filename")?, data.get("update"), data.get("download"));
    let from = |site: &str| update.and_then(|u| u.get(site));
    let (provider, project, upload) = match (from("curseforge"), from("modrinth")) {
        (Some(site), _) => (Provider::CurseForge, word(Some(site), "project-id")?, word(Some(site), "file-id")),
        (None, Some(site)) => (Provider::Modrinth, word(Some(site), "mod-id")?, word(Some(site), "version")),
        _ => return None,
    };
    let side = own("side").unwrap_or_default();
    let sha1 = word(download, "hash").filter(|_| word(download, "hash-format").as_deref() == Some("sha1"));
    let record = Installed {
        provider,
        page: provider.mod_page(&project),
        project,
        title: own("name").unwrap_or_default(),
        upload: upload.unwrap_or_default(),
        version: own("x-prismlauncher-version-number").unwrap_or_default(),
        file: file.clone(),
        friends: side != "server" && side != "client",
        for_players: side == "client",
        ..Installed::default()
    };
    Some((file, Card { record, sha1: sha1.unwrap_or_default() }))
}

/// El dibujo de la instancia: Prism Launcher los guarda todos juntos, y al
/// exportar una pone el suyo dentro.
fn picture(tree: &Tree, key: &str) -> Option<Vec<u8>> {
    files::inside(key)?;
    let own = DRAWN.iter().find_map(|end| tree.bytes(&format!("{key}.{end}"), PICTURE));
    own.or_else(|| shared_picture(tree.folder()?, key))
}

const DRAWN: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
/// Ningún dibujo pesa más que esto.
const PICTURE: u64 = 8 << 20;

fn shared_picture(instance: &Path, key: &str) -> Option<Vec<u8>> {
    files::inside(key)?;
    let all = instance.parent()?.parent()?.join("icons");
    DRAWN.iter().find_map(|end| std::fs::read(all.join(format!("{key}.{end}"))).ok())
}

// ── La aplicación de CurseForge ───────────────────────────────

/// Un texto o un número de la ficha. De cualquier otra cosa no se guarda nada: son
/// archivos muy grandes, y uno puede estar escrito para llenar la memoria.
#[derive(Clone, Default)]
struct Word(Option<String>);

impl<'de> Deserialize<'de> for Word {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Word, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Word;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("un dato")
            }
            fn visit_str<E: de::Error>(self, text: &str) -> Result<Word, E> {
                Ok(Word(Some(text.trim().to_string()).filter(|t| !t.is_empty())))
            }
            // El cero es su manera de decir que no hay.
            fn visit_u64<E: de::Error>(self, number: u64) -> Result<Word, E> {
                Ok(Word((number != 0).then(|| number.to_string())))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Word, E> {
                Ok(Word(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Word, E> {
                Ok(Word(None))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Word, E> {
                Ok(Word(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Word, E> {
                Ok(Word(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Word, A::Error> {
                while list.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Word(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Word, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Word(None))
            }
        }
        from.deserialize_any(Any)
    }
}

/// `null` es como no estar.
fn maybe<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(from: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Curse {
    name: Word,
    game_version: Word,
    #[serde(rename = "projectID")]
    project: Word,
    #[serde(rename = "fileID")]
    file: Word,
    profile_image_path: Word,
    #[serde(deserialize_with = "maybe")]
    base_mod_loader: CurseLoader,
    #[serde(deserialize_with = "maybe")]
    installed_modpack: CursePack,
    #[serde(deserialize_with = "maybe")]
    manifest: CurseList,
    #[serde(deserialize_with = "maybe")]
    modpack_overrides: Vec<Word>,
    #[serde(deserialize_with = "maybe")]
    installed_addons: Vec<CurseAddon>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CurseLoader {
    name: Word,
    minecraft_version: Word,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CursePack {
    #[serde(rename = "addonID")]
    addon: Word,
    name: Word,
    #[serde(deserialize_with = "maybe")]
    installed_file: CurseFile,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CurseList {
    name: Word,
    version: Word,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CurseAddon {
    #[serde(rename = "addonID")]
    addon: Word,
    name: Word,
    primary_author: Word,
    thumbnail_url: Word,
    #[serde(rename = "webSiteURL")]
    site: Word,
    file_name_on_disk: Word,
    #[serde(deserialize_with = "maybe")]
    installed_file: CurseFile,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CurseFile {
    id: Word,
    file_name: Word,
    file_name_on_disk: Word,
    file_date: Word,
    #[serde(deserialize_with = "maybe")]
    game_version: Vec<Word>,
    #[serde(deserialize_with = "maybe")]
    hashes: Vec<CurseHash>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CurseHash {
    #[serde(rename = "type")]
    kind: Word,
    value: Word,
}

fn curse(tree: &Tree) -> Result<Instance> {
    let raw = tree.bytes(CURSE, 128 << 20).unwrap_or_default();
    let told: Curse = serde_json::from_slice(&raw).context("La ficha de esa instancia está dañada.")?;
    let loader = &told.base_mod_loader;
    let version = told.game_version.0.clone().or_else(|| loader.minecraft_version.0.clone());
    let version = version.context("Esa instancia no dice qué Minecraft usa.")?;
    let (source, loader) = match &loader.name.0 {
        Some(name) => packs::loader(name, &version)?,
        None => (Source::Mojang, None),
    };
    let brought = told.modpack_overrides.iter().filter_map(|o| o.0.as_deref());
    Ok(Instance {
        target: (source, version, loader),
        icon: told.profile_image_path.0.as_ref().filter(|_| tree.folder().is_some()).and_then(|p| drawn(Path::new(p))),
        pack: curse_pack(&told),
        more: more(tree, "", folders(brought)),
        game: String::new(),
        name: told.name.0.unwrap_or_default(),
        cards: told.installed_addons.into_iter().filter_map(curse_card).collect(),
    })
}

/// La imagen que hay en una ruta escrita en la ficha, que puede ser de cualquiera.
fn drawn(path: &Path) -> Option<Vec<u8>> {
    let near = !detect::elsewhere(path) && path.metadata().is_ok_and(|info| info.is_file() && info.len() <= PICTURE);
    std::fs::read(path).ok().filter(|_| near)
}

fn curse_pack(told: &Curse) -> Option<PackInfo> {
    let (pack, list) = (&told.installed_modpack, &told.manifest);
    let project = pack.addon.0.clone().or_else(|| told.project.0.clone())?;
    let first = |all: &[&Word]| all.iter().find_map(|word| word.0.clone()).unwrap_or_default();
    Some(PackInfo {
        provider: Provider::CurseForge,
        slug: project.clone(),
        project,
        title: first(&[&pack.name, &list.name, &told.name]),
        upload: first(&[&pack.installed_file.id, &told.file]),
        version: first(&[&list.version]),
        icon: None,
    })
}

fn curse_card(one: CurseAddon) -> Option<(String, Card)> {
    let upload = one.installed_file;
    let file = one.file_name_on_disk.0.or(upload.file_name_on_disk.0).or(upload.file_name.0)?;
    let file = file.strip_suffix(".disabled").unwrap_or(&file).to_string();
    let project = one.addon.0.filter(|_| file.ends_with(".jar"))?;
    let says = |side: &str| upload.game_version.iter().any(|v| v.0.as_deref() == Some(side));
    let for_players = says("Client") && !says("Server");
    // El tipo 1 es SHA-1.
    let sha1 = upload.hashes.into_iter().find(|hash| hash.kind.0.as_deref() == Some("1")).and_then(|hash| hash.value.0);
    let theirs = |url: &String| url.starts_with("https://www.curseforge.com/");
    let record = Installed {
        provider: Provider::CurseForge,
        page: one.site.0.filter(theirs).unwrap_or_else(|| Provider::CurseForge.mod_page(&project)),
        project,
        title: one.name.0.unwrap_or_default(),
        author: one.primary_author.0.unwrap_or_default(),
        icon: one.thumbnail_url.0.filter(|url| is_picture(url)),
        upload: upload.id.0.unwrap_or_default(),
        date: upload.file_date.0.and_then(|d| day(&d)),
        file: file.clone(),
        friends: !for_players,
        for_players,
        ..Installed::default()
    };
    Some((file, Card { record, sha1: sha1.unwrap_or_default() }))
}

fn day(text: &str) -> Option<NaiveDateTime> {
    text.parse::<DateTime<Utc>>().ok().map(|d| d.with_timezone(&Local).naive_local())
}

// ── Lo que se trae de una instancia ───────────────────────────

/// La primera carpeta de cada ruta.
fn folders<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<String> {
    paths.filter_map(|p| p.split_once(['/', '\\'])).map(|(top, _)| top.to_string()).collect()
}

fn theirs(folder: &str) -> bool {
    let folder = folder.to_lowercase();
    THEIRS.contains(&folder.as_str()) || THEIRS_TOO.iter().any(|start| folder.starts_with(start))
}

/// Qué carpetas hacen falta además de las de siempre: las que trajo el modpack
/// o, si no se sabe cuáles fueron, las que no son del jugador ni pesan mucho.
fn more(tree: &Tree, game: &str, brought: Vec<String>) -> HashSet<String> {
    let mut out: HashSet<String> = brought.into_iter().collect();
    if out.is_empty() {
        let mut sizes: HashMap<&str, u64> = HashMap::new();
        for (name, size) in &tree.files {
            let rest =
                if game.is_empty() { Some(name.as_str()) } else { name.strip_prefix(game).and_then(|r| r.strip_prefix('/')) };
            if let Some((top, _)) = rest.and_then(|r| r.split_once('/')) {
                let sum = sizes.entry(top).or_default();
                *sum = sum.saturating_add(*size);
            }
        }
        out.extend(sizes.into_iter().filter(|(_, size)| *size < HEAVY).map(|(top, _)| top.to_string()));
    }
    out.retain(|folder| !theirs(folder));
    out
}

impl Instance {
    /// Dónde va cada archivo en el servidor, o nada si es de quien juega.
    fn place(&self, name: &str) -> Option<String> {
        let rest = name.strip_prefix(self.game.as_str())?;
        // Los archivos sueltos son las opciones y las listas del jugador.
        let (top, inner) = rest.split_once('/')?;
        let ours = OURS.contains(&top) || self.more.contains(top);
        // Algunos mods guardan sus propias descargas entre los demás.
        let deep = top == "mods" && inner.split_once('/').is_some_and(|(folder, _)| folder != self.target.1);
        (ours && !deep).then(|| rest.to_string())
    }

    pub(crate) fn found(&self, path: &Path, tree: &Tree, game: &Profile) -> Result<Found> {
        let (source, version, loader) = &self.target;
        let kind = packs::kind_for(game, *source, version)?;
        let name = if self.name.is_empty() { pretty(path) } else { self.name.clone() };
        let saves = tree.folder().map(|root| worlds::under(&root.join(&self.game).join("saves")));
        let mods = detect::jars(tree, &format!("{}mods", self.game)).len();
        Ok(Found {
            path: path.into(),
            shape: Shape::Instance,
            name,
            kind: kind.id.clone(),
            version: version.clone(),
            loader: loader.clone(),
            build: None,
            advanced: Advanced::default(),
            memory: None,
            world: usual_world(),
            has_world: false,
            away: None,
            lost: None,
            settings: BTreeMap::new(),
            applied: BTreeMap::new(),
            port: None,
            lan: false,
            icon: self.icon.clone(),
            mods,
            own: mods,
            files: vec![],
            size: tree.weigh(&|name| self.place(name).is_some()),
            running: false,
            accepted: false,
            pack: self.pack.clone(),
            saves: saves.unwrap_or_default().into_iter().filter(|w| w.fits(version)).collect(),
            follow: None,
            record: None,
        })
    }
}

impl Engine {
    /// Copia de una instancia lo que le sirve a un servidor, y apaga lo que es
    /// solo para quien juega. Devuelve lo que se sabe de cada mod.
    pub(crate) async fn take_from(
        &self,
        server: &Arc<Server>,
        tree: Tree,
        instance: Instance,
        place: Place,
    ) -> Result<Vec<Installed>> {
        let Place { root: to, mods: folder, loaders } = place;
        let (progress, one) = (self.progress(server, "Copiando los mods y su configuración"), server.clone());
        let copy = move || -> Result<Vec<Installed>> {
            let place = |name: &str| instance.place(name);
            let total = tree.weigh(&|name| place(name).is_some());
            files::check_room(&to, total)?;
            one.left_out(&tree.copy(&to, &place, &adding(|done| progress(done, Some(total))))?);
            // El Minecraft original no lleva mods, y entonces ya está.
            let Some(folder) = folder else { return Ok(vec![]) };
            let mut records: Vec<Installed> = instance.cards.into_values().map(|c| c.record).collect();
            let known: HashSet<String> = records.iter().filter(|r| r.for_players).map(|r| r.file.clone()).collect();
            let all = addons::list(&folder, &[], &[]);
            let off = addons::only_for_players(&all, &loaders, &|file| known.contains(file));
            off.iter().try_for_each(|file| addons::enable(&folder, file, false))?;
            records.retain(|r| all.iter().any(|a| a.file == r.file));
            for record in &mut records {
                record.for_players = off.contains(&record.file);
                record.friends &= !record.for_players;
            }
            Ok(records)
        };
        tokio::task::spawn_blocking(copy).await?.context("No se pudieron copiar los mods")
    }

    /// Las instancias con mods que ya hay en los launchers de este PC.
    pub async fn instances(&self, game: &str) -> Vec<Found> {
        let Ok(game) = self.game(game).cloned() else { return vec![] };
        let homes = self.0.places.launchers.clone();
        let search = move || {
            let all = homes.iter().flat_map(|home| each(home)).filter_map(|dir| detect::inspect(&dir, &game).ok());
            all.filter(|f| f.shape == Shape::Instance && f.mods > 0).collect()
        };
        tokio::task::spawn_blocking(search).await.unwrap_or_default()
    }
}

// ── Dónde están ───────────────────────────────────────────────

/// Cada instancia de una carpeta de instancias, por orden.
fn each(home: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(home).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.retain(|dir| dir.join(PRISM).is_file() || dir.join(CURSE).is_file());
    all.sort();
    all
}

/// Lo justo de una instancia para saber si con ella se puede entrar en un sitio.
pub(crate) struct Brief {
    pub dir: PathBuf,
    pub name: String,
    pub source: Source,
    pub version: String,
    /// Los archivos de los que están encendidos.
    pub mods: HashSet<String>,
    /// Cuándo se jugó por última vez.
    pub played: u64,
    key: Option<String>,
}

impl Brief {
    pub(crate) fn icon(&self) -> Option<Vec<u8>> {
        shared_picture(&self.dir, self.key.as_ref()?)
    }
}

/// Las que puede abrir Prism Launcher. Solo lee su ficha: una instancia entera
/// son miles de archivos.
pub(crate) fn briefs(home: &Path) -> Vec<Brief> {
    let read = |dir: PathBuf| {
        let (source, version, _) = prism_target(&std::fs::read(dir.join(PRISM)).ok()?).ok()?;
        let mut told = ini(&std::fs::read_to_string(dir.join("instance.cfg")).ok()?);
        let mut get = |key: &str| told.remove(key).filter(|v| !v.trim().is_empty());
        let mods = GAMES.iter().filter_map(|game| std::fs::read_dir(dir.join(game).join("mods")).ok()).flatten().flatten();
        Some(Brief {
            name: get("name").unwrap_or_else(|| pretty(&dir)),
            source,
            version,
            mods: mods.filter_map(|e| e.file_name().into_string().ok()).filter(|name| name.ends_with(".jar")).collect(),
            played: get("lastLaunchTime").and_then(|t| t.parse().ok()).unwrap_or(0),
            key: get("iconKey"),
            dir,
        })
    };
    each(home).into_iter().filter_map(read).collect()
}

/// El programa que abre las instancias de esa carpeta. Si la carpeta está en otro
/// sitio, no dice de quién es, y sirve el primero que haya.
pub(crate) fn opener<'a>(home: &Path, programs: &'a [Program]) -> Option<&'a Program> {
    let installed = |name: &str| programs.iter().find(|p| p.is(name) && p.path.is_some());
    let beside = |settings: &str| home.parent().is_some_and(|up| up.join(settings).is_file());
    match FAMILY.iter().find(|(_, settings, _)| beside(settings)) {
        Some((.., name)) => installed(name),
        None => FAMILY.iter().find_map(|(.., name)| installed(name)),
    }
}

/// Los que instalan un paquete de mods si se les pasa. Primero el que después
/// entra directo; a los demás launchers hay que arrastrárselo.
pub(crate) fn installers(programs: &[Program], pack: &Path) -> Vec<(String, Run)> {
    let known: [(&str, &[&str]); 2] = [("Prism Launcher", &["--import"]), ("Modrinth App", &[])];
    let pack = pack.to_string_lossy();
    let mut out = vec![];
    for (name, before) in known {
        for program in programs.iter().filter(|p| p.is(name)) {
            let args = before.iter().copied().chain([&*pack]).map(String::from).collect();
            out.extend(program.with(args).map(|run| (program.name.clone(), run)));
        }
    }
    out
}

/// Los mundos de cada instancia, con el nombre de la suya.
pub(crate) fn worlds(homes: &[PathBuf]) -> Vec<World> {
    let of = |dir: PathBuf| {
        let told = std::fs::read_to_string(dir.join("instance.cfg")).ok().and_then(|text| ini(&text).remove("name"));
        let place = told.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| pretty(&dir));
        let saves = GAMES.iter().map(|game| dir.join(game)).chain([dir.clone()]).map(|game| game.join("saves"));
        saves.flat_map(|s| worlds::under(&s)).map(|w| World { place: place.clone(), ..w }).collect::<Vec<_>>()
    };
    homes.iter().flat_map(|home| each(home)).flat_map(of).collect()
}

/// Lo que los launchers saben de cada mod que instalaron, por su huella SHA-1.
pub(crate) fn known(homes: &[PathBuf]) -> HashMap<String, Installed> {
    let mut out = HashMap::new();
    for dir in homes.iter().flat_map(|home| each(home)) {
        let told = std::fs::read(dir.join(CURSE)).ok().and_then(|raw| serde_json::from_slice::<Curse>(&raw).ok());
        let cards = told.into_iter().flat_map(|told| told.installed_addons).filter_map(curse_card);
        let index = GAMES.map(|game| dir.join(game).join("mods").join(".index"));
        let files = index.iter().filter_map(|dir| std::fs::read_dir(dir).ok()).flatten().flatten();
        let more = files.filter_map(|e| prism_card(&std::fs::read_to_string(e.path()).ok()?));
        let all = cards.chain(more).map(|(_, card)| card);
        out.extend(all.filter(|c| !c.sha1.is_empty()).map(|c| (c.sha1.to_lowercase(), c.record)));
    }
    out
}

/// El modpack de una instancia y dónde tiene los mods, sin mirar nada más.
fn pack_in(dir: &Path) -> Option<(PackInfo, PathBuf)> {
    if let Ok(text) = std::fs::read_to_string(dir.join("instance.cfg")) {
        let game = GAMES.map(|game| dir.join(game)).into_iter().find(|game| game.is_dir())?;
        return Some((prism_pack(&ini(&text))?, game.join("mods")));
    }
    let raw = std::fs::read(dir.join(CURSE)).ok()?;
    Some((curse_pack(&serde_json::from_slice(&raw).ok()?)?, dir.join("mods")))
}

/// Con menos mods, dos servidores distintos se parecen por casualidad.
const ENOUGH: usize = 10;

/// Cómo empieza el nombre de un mod, que no cambia de una versión a otra:
/// `create-1.20.1-0.5.1.jar` → `create`.
fn stem(file: &str) -> String {
    let start = file.split(|c: char| c.is_ascii_digit()).next().unwrap_or(file);
    start.trim_end_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

/// El modpack con el que se juega en este PC y que lleva esos mismos mods, y
/// cuáles de ellos son suyos: un servidor suele tener alguno más.
pub(crate) fn pack_of(homes: &[PathBuf], files: &[String]) -> Option<(PackInfo, BTreeSet<String>)> {
    if files.len() < ENOUGH {
        return None;
    }
    let look = |dir: PathBuf| {
        let (pack, mods) = pack_in(&dir)?;
        let names = std::fs::read_dir(mods).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok());
        let theirs: HashSet<String> = names.map(|name| addons::bare(&name).to_string()).collect();
        let shared = files.iter().filter(|f| theirs.contains(*f)).count();
        Some((shared, pack, theirs))
    };
    let all = homes.iter().flat_map(|home| each(home)).filter_map(look);
    let (shared, mut pack, theirs) = all.max_by_key(|(shared, ..)| *shared)?;
    // Un servidor pequeño puede llevar solo mods que también están en un modpack
    // enorme, y no por eso es ese. Al suyo le faltan los que son solo para jugar.
    if shared * 100 < files.len() * 60 || shared * 3 < theirs.len() {
        return None;
    }
    // Si un mod está allí en otra versión, el modpack tampoco es la misma, y no
    // hay forma de saber cuál. Uno que no está lo añadió el usuario.
    let stems: HashSet<String> = theirs.iter().map(|f| stem(f)).collect();
    let moved = files.iter().filter(|f| !theirs.contains(*f) && stems.contains(&stem(f))).count();
    if moved > 0 {
        (pack.version, pack.upload) = Default::default();
    }
    Some((pack, files.iter().filter(|f| theirs.contains(*f) || stems.contains(&stem(f))).cloned().collect()))
}

/// Las carpetas donde guardan sus instancias los launchers de este PC.
pub(crate) fn homes() -> Vec<PathBuf> {
    let Some(home) = std::env::home_dir() else { return vec![] };
    let mut data = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).into_iter().collect()
    } else if cfg!(target_os = "macos") {
        vec![home.join("Library/Application Support")]
    } else {
        vec![home.join(".local/share"), home.join(".var/app/org.prismlauncher.PrismLauncher/data")]
    };
    data.dedup();
    let mut out: Vec<PathBuf> = vec![];
    for (name, settings, _) in FAMILY {
        for at in data.iter().map(|d| d.join(name)).filter(|d| d.is_dir()) {
            let told = std::fs::read_to_string(at.join(settings)).map(|t| ini(&t)).unwrap_or_default();
            // Una ruta entera sustituye a la de siempre.
            out.push(at.join(told.get("InstanceDir").map_or("instances", String::as_str)));
        }
    }
    let curse = ["curseforge/minecraft/Instances", "Documents/curseforge/minecraft/Instances"];
    out.extend(curse.map(|at| home.join(at)));
    out.retain(|dir| dir.is_dir());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::builtin;
    use crate::tree::tests::{put, temp};

    fn game() -> Profile {
        builtin().unwrap().remove(0)
    }

    fn pieces(list: &[(&str, &str)]) -> String {
        let one = |(uid, version): &(&str, &str)| format!("{{\"uid\":\"{uid}\",\"version\":\"{version}\"}}");
        format!("{{\"components\":[{}],\"formatVersion\":1}}", list.iter().map(one).collect::<Vec<_>>().join(","))
    }

    /// Una instancia de Prism Launcher con un modpack de CurseForge.
    pub(crate) fn walking(dir: &Path) {
        put(dir, PRISM, pieces(&[("org.lwjgl3", "3.3.1"), ("net.minecraft", "1.20.1"), ("net.minecraftforge", "47.4.0")]));
        put(
            dir,
            "instance.cfg",
            "[General]\nConfigVersion=1.2\nInstanceType=OneSix\niconKey=curseforge_1\nname=\"Cursed Walking, la de los \\x5a\\\"ombis\\\"\"\n\
             ManagedPack=true\nManagedPackType=flame\nManagedPackID=682001\nManagedPackName=Cursed Walking\n\
             ManagedPackVersionID=8603430\nManagedPackVersionName=v3.3 (patch)\n",
        );
        put(
            dir,
            "flame/overrides.txt",
            "config/a.toml\ntacz/pack/b.json\nshaderpacks/c.txt\nfancymenu_setups/d.txt\noptions.txt\n",
        );
        let card = |file: &str, name: &str, side: &str, id: u32, sha: &str| {
            format!(
                "filename = '{file}'\nname = '{name}'\nside = '{side}'\nx-prismlauncher-version-number = '1.0'\n\
                 [download]\nhash = '{sha}'\nhash-format = 'sha1'\nmode = 'metadata:curseforge'\n\
                 [update.curseforge]\nfile-id = {id}\nproject-id = {}\n",
                id + 1
            )
        };
        put(dir, "minecraft/mods/.index/jei.pw.toml", card("jei.jar", "Just Enough Items (JEI)", "", 10, "AA11"));
        put(dir, "minecraft/mods/.index/luces.pw.toml", card("luces.jar", "Luces", "client", 20, "bb22"));
        for file in [
            "mods/jei.jar",
            "mods/luces.jar",
            "mods/viejo.jar.disabled",
            "mods/navegador/enorme.jar",
            "config/a.toml",
            "tacz/pack/b.json",
            "mod_data/c.dat",
            "shaderpacks/c.txt",
            "fancymenu_setups/d.txt",
            "XaeroWaypoints/e.txt",
            "saves/Mi mundo/region/r.0.0.mca",
            "logs/latest.log",
            "options.txt",
        ] {
            put(dir, &format!("minecraft/{file}"), "1234");
        }
    }

    #[test]
    fn lee_una_instancia_de_prism() {
        let root = temp("prism");
        let dir = root.join("instances/walking");
        walking(&dir);
        put(&root, "icons/curseforge_1.png", "un dibujo");
        let tree = Tree::open(&dir).unwrap();
        let instance = read(&tree).unwrap().unwrap();
        let found = instance.found(&dir, &tree, &game()).unwrap();
        assert_eq!(found.name, "Cursed Walking, la de los Z\"ombis\"");
        assert_eq!((found.kind.as_str(), found.version.as_str(), found.loader.as_deref()), ("forge", "1.20.1", Some("47.4.0")));
        assert_eq!((found.shape, found.mods, found.has_world, found.accepted), (Shape::Instance, 2, false, false));
        assert_eq!(found.icon.as_deref(), Some(&b"un dibujo"[..]));
        let pack = found.pack.unwrap();
        assert_eq!(
            (pack.provider, pack.title.as_str(), pack.version.as_str()),
            (Provider::CurseForge, "Cursed Walking", "v3.3 (patch)")
        );
        // Va lo del modpack y se queda lo del jugador.
        let kept: Vec<String> = tree.files.keys().filter_map(|f| instance.place(f)).collect();
        assert_eq!(kept, ["config/a.toml", "mods/jei.jar", "mods/luces.jar", "mods/viejo.jar.disabled", "tacz/pack/b.json"]);
        assert_eq!(found.size, 20);
        let jei = &instance.cards["jei.jar"].record;
        assert_eq!(
            (jei.title.as_str(), jei.page.as_str()),
            ("Just Enough Items (JEI)", "https://www.curseforge.com/projects/11")
        );
        assert!(jei.friends && !jei.for_players && instance.cards["luces.jar"].record.for_players);
        assert_eq!(known(&[root.join("instances")])["aa11"].title, "Just Enough Items (JEI)");
        // Con la carpeta del juego también vale.
        assert_eq!(detect::inspect(&dir.join("minecraft"), &game()).unwrap().path, dir);
        // Sin la lista del modpack, va todo lo que no se sabe del jugador.
        std::fs::remove_file(dir.join("flame/overrides.txt")).unwrap();
        let tree = Tree::open(&dir).unwrap();
        let instance = read(&tree).unwrap().unwrap();
        assert!(instance.place("minecraft/mod_data/c.dat").is_some() && instance.place("minecraft/saves/x/y").is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn lee_las_demas_instancias() {
        let root = temp("instancias");
        let kind = |loader: &[(&str, &str)]| {
            let _ = std::fs::remove_dir_all(root.join("una"));
            put(&root, "una/instance.cfg", "name=Con amigos\n");
            put(&root, "una/mmc-pack.json", pieces(loader));
            put(&root, "una/.minecraft/mods/a.jar", "1");
            let found = detect::inspect(&root.join("una"), &game())?;
            anyhow::Ok((found.kind, found.version, found.loader.unwrap_or_default(), found.mods, found.pack))
        };
        let own = |k: &str, v: &str, l: &str| (k.to_string(), v.to_string(), l.to_string(), 1, None);
        let fabric = [("net.minecraft", "1.21.1"), ("net.fabricmc.fabric-loader", "0.16.10")];
        assert_eq!(kind(&fabric).unwrap(), own("fabric", "1.21.1", "0.16.10"));
        assert_eq!(
            kind(&[("net.minecraft", "1.21.1"), ("net.neoforged", "21.1.77")]).unwrap(),
            own("neoforge", "1.21.1", "21.1.77")
        );
        assert_eq!(kind(&[("net.minecraft", "26.3")]).unwrap(), own("vanilla", "26.3", ""));
        let quilt = kind(&[("net.minecraft", "1.21.1"), ("org.quiltmc.quilt-loader", "0.26.0")]);
        assert!(quilt.unwrap_err().to_string().contains("Quilt"));
        let old = kind(&[("net.minecraft", "1.7.10"), ("net.minecraftforge", "10.13.4.1614")]);
        assert!(old.unwrap_err().to_string().contains("empieza en la 1.12.2"));

        // La aplicación de CurseForge lo guarda todo en un solo archivo.
        put(
            &root,
            "app/minecraftinstance.json",
            r#"{"name":"Enigmatica","gameVersion":"1.21.1","baseModLoader":{"name":"fabric-0.16.10-1.21.1"},
                "installedModpack":{"addonID":99,"name":"Enigmatica 10","installedFile":{"id":5}},"manifest":{"version":"1.2"},
                "modpackOverrides":["config\\a.toml","kubejs\\x.js","resourcepacks\\r.zip"],
                "installedAddons":[
                  {"addonID":1,"name":"Deeper and Darker","primaryAuthor":"KyaniteMods","fileNameOnDisk":"a.jar",
                   "webSiteURL":"https://www.curseforge.com/minecraft/mc-mods/deeperdarker","thumbnailUrl":"https://media.forgecdn.net/a.png",
                   "installedFile":{"id":7,"fileDate":"2026-06-05T17:53:49.813Z","gameVersion":["1.21.1","Client","Server"],
                                    "hashes":[{"type":2,"value":"no"},{"type":1,"value":"CC33"}]}},
                  {"addonID":2,"name":"Luces","installedFile":{"fileName":"b.jar","gameVersion":["1.21.1","Client"]}},
                  {"addonID":3,"name":"Una textura","installedFile":{"fileName":"t.zip"}}]}"#,
        );
        for file in ["mods/a.jar", "mods/b.jar", "config/a.toml", "kubejs/x.js", "resourcepacks/r.zip", "saves/m/level.dat"] {
            put(&root.join("app"), file, "1");
        }
        let tree = Tree::open(&root.join("app")).unwrap();
        let instance = read(&tree).unwrap().unwrap();
        let found = instance.found(&root.join("app"), &tree, &game()).unwrap();
        assert_eq!((found.kind.as_str(), found.loader.as_deref(), found.mods), ("fabric", Some("0.16.10"), 2));
        let pack = found.pack.unwrap();
        assert_eq!((pack.project.as_str(), pack.title.as_str(), pack.version.as_str()), ("99", "Enigmatica 10", "1.2"));
        let kept: Vec<String> = tree.files.keys().filter_map(|f| instance.place(f)).collect();
        assert_eq!(kept, ["config/a.toml", "kubejs/x.js", "mods/a.jar", "mods/b.jar"]);
        let (deeper, lights) = (&instance.cards["a.jar"].record, &instance.cards["b.jar"].record);
        assert_eq!((deeper.author.as_str(), deeper.date.is_some(), deeper.for_players), ("KyaniteMods", true, false));
        assert!(lights.for_players && !lights.friends && instance.cards.len() == 2);
        assert_eq!(known(std::slice::from_ref(&root))["cc33"].title, "Deeper and Darker");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
