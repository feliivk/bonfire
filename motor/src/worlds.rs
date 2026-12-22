//! Los mundos que ya están en el PC, para seguirlos con amigos: los de quien
//! juega solo, el de otro servidor o un mapa descargado.

use crate::tree::Tree;
use crate::version::Version;
use anyhow::{Context, Result, bail, ensure};
use flate2::read::GzDecoder;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    /// Su carpeta, o el .zip en el que viene.
    pub folder: PathBuf,
    pub name: String,
    /// De qué instancia o servidor es. Vacío si está donde siempre.
    pub place: String,
    pub version: Option<String>,
    /// Milisegundos desde 1970.
    pub last_played: i64,
    /// Con qué cargador de mods se jugó, si fue con alguno.
    pub brand: Option<&'static str>,
    /// Las reglas del juego con las que se guardó.
    pub rules: BTreeMap<String, String>,
    /// El modo, la dificultad y si hay una sola vida, como lo escribiría un
    /// servidor en su archivo de propiedades.
    pub lines: BTreeMap<String, String>,
}

const LEVEL: &str = "level.dat";
/// Desde la 26.1 las reglas del juego van en su propio archivo.
const RULES: &str = "data/minecraft/game_rules.dat";

/// Hasta la 26.1, Paper guarda el Nether y el End junto al mundo y no dentro.
const ASIDE: [&str; 2] = ["_nether", "_the_end"];
/// Lo que se lleva de esas carpetas: lo demás está repetido en la principal.
const SPACES: [&str; 3] = ["DIM-1", "DIM1", "dimensions"];

/// Con qué se jugó, según se presenta cada uno.
const BRANDS: [(&str, &str); 4] = [("fabric", "Fabric"), ("forge", "Forge"), ("neoforge", "NeoForge"), ("quilt", "Quilt")];
const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];
const MODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];

impl World {
    /// Un mundo no se puede abrir en una versión anterior a la suya.
    pub fn fits(&self, version: &str) -> bool {
        match (self.version.as_deref().and_then(Version::parse), Version::parse(version)) {
            (Some(world), Some(server)) => world <= server,
            _ => true,
        }
    }

    /// Apunta un valor de `level.dat`, si es de los que hacen falta.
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
            // Hasta la 26.1 va con un número; después, por su nombre.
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

    /// Hasta la 1.21.10 se guardaban todas como texto; después, cada una con su
    /// tipo y con `minecraft:` delante.
    fn rule(&mut self, name: &str, leaf: Leaf) {
        let value = match leaf {
            Leaf::Byte(on) => (on != 0).to_string(),
            Leaf::Int(many) => many.to_string(),
            Leaf::Text(text) => text,
            Leaf::Long(_) => return,
        };
        self.rules.insert(name.trim_start_matches("minecraft:").into(), value);
    }
}

/// Donde los guarda el launcher de siempre.
pub fn saves() -> Option<PathBuf> {
    if cfg!(windows) {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join(".minecraft").join("saves"))
    } else if cfg!(target_os = "macos") {
        Some(std::env::home_dir()?.join("Library/Application Support/minecraft/saves"))
    } else {
        Some(std::env::home_dir()?.join(".minecraft").join("saves"))
    }
}

/// Los de una carpeta, del jugado hace menos al más antiguo.
pub fn under(saves: &Path) -> Vec<World> {
    let entries = std::fs::read_dir(saves).into_iter().flatten().flatten();
    let mut worlds: Vec<World> = entries.filter_map(|e| read(&e.path()).ok()).collect();
    worlds.sort_by_key(|w| std::cmp::Reverse(w.last_played));
    worlds
}

/// Mientras lo tiene abierto, Minecraft bloquea ese archivo.
pub(crate) fn in_use(folder: &Path) -> bool {
    let lock = File::options().write(true).open(folder.join("session.lock"));
    lock.is_ok_and(|file| file.try_lock().is_err())
}

/// Copiado mientras se escribe, saldría con partes de dos momentos.
pub(crate) fn check_closed(world: &World) -> Result<()> {
    let open = in_use(&world.folder);
    ensure!(!open, "«{}» está abierto. Sal de ese mundo, o apaga su servidor, para poder copiarlo entero.", world.name);
    Ok(())
}

pub fn read(folder: &Path) -> Result<World> {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    from(folder, &name, &|file| std::fs::read(folder.join(file)).ok())
}

/// `name` es el que lleva si dentro no hay otro, y `file` da lo que hay en un
/// archivo del mundo.
pub(crate) fn from(folder: &Path, name: &str, file: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<World> {
    let mut world = World { folder: folder.into(), name: name.into(), ..World::default() };
    let level = file(LEVEL).context("No se pudo leer level.dat")?;
    leaves(&level, &mut |path, leaf| world.learn(path, leaf))?;
    if let Some(raw) = file(RULES) {
        // Los nombres de las reglas no se confunden con nada, estén a la altura
        // que estén. Y si no se entiende, el mundo se puede seguir igual.
        let _ = leaves(&raw, &mut |path, leaf| match path.last() {
            Some(name) if name != "DataVersion" => world.rule(name, leaf),
            _ => {}
        });
    }
    Ok(world)
}

/// Un mundo elegido a mano: su carpeta, la que la contiene o un mapa en .zip.
pub fn open(path: &Path) -> Result<World> {
    if path.join(LEVEL).is_file() {
        return read(path);
    }
    if path.is_dir() {
        let inside = std::fs::read_dir(path).with_context(|| format!("No se pudo leer {}", path.display()))?.flatten();
        let inside = inside.filter(|e| e.path().join(LEVEL).is_file());
        let names = inside.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        return read(&path.join(only(names, "Elige")?));
    }
    let tree = Tree::open(path)?;
    let home = home(&tree)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    from(path, &name, &|file| tree.bytes(&format!("{home}{file}"), 64 << 20))
}

/// De varias carpetas con mundos, la única que lo es de verdad: con Paper, el
/// Nether y el End también lo parecen.
fn only(found: Vec<String>, how: &str) -> Result<String> {
    let aside = |name: &str| ASIDE.iter().any(|end| name.strip_suffix(end).is_some_and(|main| found.iter().any(|f| f == main)));
    let main: Vec<&String> = found.iter().filter(|name| !aside(name)).collect();
    match &main[..] {
        [one] => Ok(one.to_string()),
        [] => bail!("Ahí no hay ningún mundo de Minecraft: falta su archivo level.dat."),
        many => {
            let names: Vec<&str> = many.iter().take(6).map(|n| n.as_str()).collect();
            bail!("Ahí hay más de un mundo. {how} la carpeta de uno: {}.", names.join(", "))
        }
    }
}

/// En qué carpeta de un archivo está el mundo, con la barra al final. Vacía si
/// está suelto.
fn home(tree: &Tree) -> Result<String> {
    if tree.has(LEVEL) {
        return Ok(String::new());
    }
    let homes: Vec<&str> = tree.files.keys().filter_map(|f| f.strip_suffix(LEVEL)?.strip_suffix('/')).collect();
    let depth = |f: &str| f.matches('/').count();
    let least = homes.iter().map(|f| depth(f)).min();
    let near = homes.iter().filter(|f| Some(depth(f)) == least).map(|f| f.to_string()).collect();
    Ok(only(near, "Descomprímelo y elige")? + "/")
}

/// Un trozo de un mundo: de qué carpeta sale, y si va entera.
pub(crate) struct Part {
    tree: Arc<Tree>,
    at: String,
    whole: bool,
}

/// Todo lo que hay que copiar para tener el mundo entero.
pub(crate) fn parts(world: &World) -> Result<Vec<Part>> {
    let from = &world.folder;
    if from.is_file() {
        let tree = Arc::new(Tree::open(from)?);
        let home = home(&tree)?;
        let part = |end: &str| Part { tree: tree.clone(), at: format!("{}{end}/", home.trim_end_matches('/')), whole: false };
        let main = Part { tree: tree.clone(), at: home.clone(), whole: true };
        return Ok([main].into_iter().chain(ASIDE.map(part)).collect());
    }
    let mut all = vec![Part { tree: Tree::open(from)?.into(), at: String::new(), whole: true }];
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

impl Part {
    /// Dónde va cada archivo dentro del mundo nuevo, si va.
    fn place(&self, file: &str) -> Option<String> {
        let name = file.strip_prefix(&self.at)?;
        // El candado es de quien lo tenía abierto.
        let goes =
            if self.whole { name != "session.lock" } else { name.split_once('/').is_some_and(|(top, _)| SPACES.contains(&top)) };
        goes.then(|| name.to_string())
    }

    pub fn size(&self) -> u64 {
        self.tree.files.iter().filter(|(file, _)| self.place(file).is_some()).map(|(_, size)| size).sum()
    }

    pub fn copy(&self, to: &Path, on: &dyn Fn(u64)) -> Result<()> {
        self.tree.copy(to, &|file| self.place(file), on)
    }
}

const COMPOUND: u8 = 10;

/// Un valor suelto, de las clases que interesan aquí.
enum Leaf {
    Byte(u8),
    Int(i32),
    Long(i64),
    Text(String),
}

/// Recorre un archivo NBT y da cada valor con los nombres que llevan a él.
fn leaves(raw: &[u8], on: &mut dyn FnMut(&[String], Leaf)) -> Result<()> {
    let mut data = vec![];
    GzDecoder::new(raw).take(64 << 20).read_to_end(&mut data)?;
    let mut nbt = Nbt { data: &data };
    ensure!(nbt.byte()? == COMPOUND, "level.dat no es válido");
    nbt.text()?;
    nbt.walk(COMPOUND, &mut vec![], on)
}

/// Lo justo del formato NBT para leer unos pocos datos y saltarse el resto.
struct Nbt<'a> {
    data: &'a [u8],
}

impl Nbt<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let (head, rest) = self.data.split_at_checked(n).context("level.dat está cortado")?;
        self.data = rest;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn length(&mut self) -> Result<usize> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into()?).max(0) as usize)
    }

    /// Pasa de largo una lista de números, de `size` bytes cada uno.
    fn skip(&mut self, size: usize) -> Result<()> {
        let many = self.length()?;
        self.take(many * size)?;
        Ok(())
    }

    fn text(&mut self) -> Result<String> {
        let size = u16::from_be_bytes(self.take(2)?.try_into()?);
        Ok(String::from_utf8_lossy(self.take(size.into())?).into_owned())
    }

    fn walk(&mut self, tag: u8, path: &mut Vec<String>, on: &mut dyn FnMut(&[String], Leaf)) -> Result<()> {
        ensure!(path.len() < 64, "level.dat está dañado");
        match tag {
            1 => on(path, Leaf::Byte(self.byte()?)),
            2 => _ = self.take(2)?,
            3 => on(path, Leaf::Int(i32::from_be_bytes(self.take(4)?.try_into()?))),
            4 => on(path, Leaf::Long(i64::from_be_bytes(self.take(8)?.try_into()?))),
            5 => _ = self.take(4)?,
            6 => _ = self.take(8)?,
            7 => self.skip(1)?,
            8 => on(path, Leaf::Text(self.text()?)),
            9 => {
                let (inner, many) = (self.byte()?, self.length()?);
                // Cada pieza ocupa algo; si no, unos pocos bytes darían mil vueltas.
                ensure!(inner != 0 || many == 0, "level.dat está dañado");
                for _ in 0..many {
                    path.push(String::new());
                    self.walk(inner, path, on)?;
                    path.pop();
                }
            }
            COMPOUND => loop {
                let inner = self.byte()?;
                if inner == 0 {
                    break;
                }
                let name = self.text()?;
                path.push(name);
                self.walk(inner, path, on)?;
                path.pop();
            },
            11 => self.skip(4)?,
            12 => self.skip(8)?,
            0 => {}
            _ => bail!("level.dat está dañado"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::{put, zip};
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    #[test]
    fn sabe_si_minecraft_lo_tiene_abierto() {
        let dir = crate::tree::tests::temp("mundo-abierto");
        assert!(!in_use(&dir), "sin candado, nadie lo abrió nunca");
        put(&dir, "session.lock", "x");
        assert!(!in_use(&dir), "el candado se queda al cerrar");
        let game = File::options().write(true).open(dir.join("session.lock")).unwrap();
        game.lock().unwrap();
        assert!(in_use(&dir));
        drop(game);
        assert!(!in_use(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn named(tag: u8, name: &str, body: &[u8]) -> Vec<u8> {
        [&[tag], &(name.len() as u16).to_be_bytes()[..], name.as_bytes(), body].concat()
    }

    fn text(value: &str) -> Vec<u8> {
        [&(value.len() as u16).to_be_bytes()[..], value.as_bytes()].concat()
    }

    fn pack(root: &[u8]) -> Vec<u8> {
        let mut gz = GzEncoder::new(vec![], Compression::fast());
        gz.write_all(root).unwrap();
        gz.finish().unwrap()
    }

    /// Un grupo de valores, con su nombre y el cero que lo cierra.
    fn group(name: &str, inside: &[Vec<u8>]) -> Vec<u8> {
        named(COMPOUND, name, &[inside.concat(), vec![0]].concat())
    }

    /// Un `level.dat` con esos valores y nada más.
    fn level(inside: &[Vec<u8>]) -> Vec<u8> {
        pack(&group("", &[group("Data", inside)]))
    }

    fn lines(world: &World) -> Vec<(&str, &str)> {
        world.lines.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    #[test]
    fn lee_lo_que_dice_un_mundo() {
        let list = [vec![8], 2i32.to_be_bytes().to_vec(), text("vanilla"), text("forge")].concat();
        let root = group(
            "",
            &[group(
                "Data",
                &[
                    named(11, "relleno", &[2i32.to_be_bytes(), [1; 4], [2; 4]].concat()),
                    named(9, "ServerBrands", &list),
                    named(8, "LevelName", &text("Isla de Ñandú")),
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
        let dir = crate::tree::tests::temp("mundo");
        std::fs::write(dir.join(LEVEL), pack(&root)).unwrap();
        let world = read(&dir).unwrap();
        assert_eq!((world.name.as_str(), world.last_played), ("Isla de Ñandú", 1_766_000_000_000));
        assert_eq!((world.version.as_deref(), world.brand), (Some("1.21.11"), Some("Forge")));
        assert_eq!((world.rules["keepInventory"].as_str(), world.rules["random_tick_speed"].as_str()), ("true", "9"));
        assert_eq!(lines(&world), [("difficulty", "hard"), ("gamemode", "adventure"), ("hardcore", "true")]);
        assert!(world.fits("1.21.11") && world.fits("26.3") && !world.fits("1.21.10"));

        // Una lista de dos mil millones de nadas ocupa cinco bytes.
        let endless = group("", &[named(9, "x", &[0, 0x7f, 0xff, 0xff, 0xff])]);
        std::fs::write(dir.join(LEVEL), pack(&endless)).unwrap();
        assert!(read(&dir).unwrap_err().to_string().contains("dañado"));

        // Un archivo cortado da error, no un cuelgue ni un pánico.
        for cut in 1..root.len() - 1 {
            std::fs::write(dir.join(LEVEL), pack(&root[..cut])).unwrap();
            assert!(read(&dir).is_err(), "cortado en {cut}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn desde_la_26_1_las_reglas_van_aparte() {
        let dir = crate::tree::tests::temp("mundo-26");
        let hard = [named(8, "difficulty", &text("easy")), named(1, "hardcore", &[0]), named(1, "locked", &[0])];
        let body = level(&[named(8, "LevelName", &text("Nuevo")), group("difficulty_settings", &hard)]);
        put(&dir, LEVEL, body);
        assert!(read(&dir).unwrap().rules.is_empty(), "sin ese archivo no pasa nada");
        let rules = [named(1, "minecraft:keep_inventory", &[1]), named(3, "minecraft:random_tick_speed", &7i32.to_be_bytes())];
        let version = || named(3, "DataVersion", &4786i32.to_be_bytes());
        // No está escrito en ningún sitio a qué altura van.
        for root in
            [group("", &[group("data", &rules), version()]), group("", &[version(), group("data", &[group("rules", &rules)])])]
        {
            put(&dir, RULES, pack(&root));
            let world = read(&dir).unwrap();
            let found: Vec<_> = world.rules.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            assert_eq!(found, [("keep_inventory", "true"), ("random_tick_speed", "7")]);
            assert_eq!(lines(&world), [("difficulty", "easy"), ("hardcore", "false")]);
        }
        put(&dir, RULES, "esto no es nada");
        assert_eq!(read(&dir).unwrap().name, "Nuevo", "si no se entiende, el mundo se sigue igual");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Lo que queda al copiar un mundo, con lo que dice cada archivo.
    fn copied(from: &Path, to: &Path) -> Vec<(String, String)> {
        let world = open(from).unwrap();
        let parts = parts(&world).unwrap();
        let done = std::cell::Cell::new(0);
        parts.iter().try_for_each(|p| p.copy(to, &|more| done.set(done.get() + more))).unwrap();
        assert_eq!(done.get(), parts.iter().map(Part::size).sum::<u64>());
        let tree = Tree::open(to).unwrap();
        let all = tree.files.keys().filter(|f| *f != LEVEL).map(|f| (f.clone(), tree.text(f).unwrap())).collect();
        std::fs::remove_dir_all(to).unwrap();
        all
    }

    #[test]
    fn un_mundo_llega_entero_venga_de_donde_venga() {
        let dir = crate::tree::tests::temp("mundos");
        let named_world = level(&[named(8, "LevelName", &text("El castillo"))]);
        let bare = level(&[]);
        // Un servidor de Paper: el Nether y el End van al lado.
        let paper: Vec<(&str, &[u8])> = vec![
            ("world/level.dat", &named_world),
            ("world/region/a.mca", b"suelo"),
            ("world/session.lock", b"x"),
            ("world_nether/level.dat", &bare),
            ("world_nether/DIM-1/region/b.mca", b"lava"),
            ("world_nether/uid.dat", b"no"),
            ("world_the_end/level.dat", &bare),
            ("world_the_end/DIM1/region/c.mca", b"vacio"),
        ];
        paper.iter().for_each(|(file, body)| put(&dir.join("paper"), file, body));
        put(&dir, "paper.zip", zip(&paper));
        let whole = [("DIM-1/region/b.mca", "lava"), ("DIM1/region/c.mca", "vacio"), ("region/a.mca", "suelo")];
        let whole = whole.map(|(file, body)| (file.to_string(), body.to_string()));
        for from in ["paper", "paper/world", "paper.zip"] {
            assert_eq!(open(&dir.join(from)).unwrap().name, "El castillo", "{from}");
            assert_eq!(copied(&dir.join(from), &dir.join("salida")), whole, "{from}");
        }

        // Un mapa: con una carpeta de más, con un archivo suelto al lado o sin nada.
        let map = |folder: &str, more: &[(&str, &[u8])]| {
            let files = [(format!("{folder}level.dat"), &bare[..]), (format!("{folder}region/a.mca"), b"suelo")];
            let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), *b)).chain(more.iter().copied()).collect();
            put(&dir, "Torre v1.2.zip", zip(&files));
            dir.join("Torre v1.2.zip")
        };
        for (folder, more) in [("Torre/", &[][..]), ("", &[]), ("mapas/Torre/", &[("LEEME.txt", b"hola".as_slice())])] {
            let file = map(folder, more);
            let world = open(&file).unwrap();
            assert_eq!((world.name.as_str(), &world.folder), ("Torre v1.2", &file), "sin nombre dentro, el del archivo");
            assert_eq!(copied(&file, &dir.join("salida")), [("region/a.mca".to_string(), "suelo".to_string())], "{folder}");
        }

        let error = |path: &Path| open(path).unwrap_err().to_string();
        assert!(error(&map("Torre/", &[("Otra/level.dat", &bare)])).contains("más de un mundo"));
        put(&dir, "nada.zip", zip(&[("fotos/a.png", b"1")]));
        assert!(error(&dir.join("nada.zip")).contains("ningún mundo"));
        put(&dir, "dos/uno/level.dat", &bare);
        put(&dir, "dos/otro/level.dat", &bare);
        assert!(error(&dir.join("dos")).contains("más de un mundo"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
