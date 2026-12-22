//! Los mundos de un jugador que ya están en el PC, para seguirlos con amigos.

use crate::version::Version;
use anyhow::{Context, Result, bail, ensure};
use flate2::read::GzDecoder;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct World {
    pub folder: PathBuf,
    pub name: String,
    pub version: Option<String>,
    /// Milisegundos desde 1970.
    pub last_played: i64,
    /// Las reglas del juego con las que se guardó.
    pub rules: BTreeMap<String, String>,
}

impl World {
    /// Un mundo no se puede abrir en una versión anterior a la suya.
    pub fn fits(&self, version: &str) -> bool {
        match (self.version.as_deref().and_then(Version::parse), Version::parse(version)) {
            (Some(world), Some(server)) => world <= server,
            _ => true,
        }
    }
}

fn saves() -> Option<PathBuf> {
    if cfg!(windows) {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join(".minecraft").join("saves"))
    } else if cfg!(target_os = "macos") {
        Some(std::env::home_dir()?.join("Library/Application Support/minecraft/saves"))
    } else {
        Some(std::env::home_dir()?.join(".minecraft").join("saves"))
    }
}

/// Los del launcher de siempre.
pub fn list() -> Vec<World> {
    saves().map(|dir| under(&dir)).unwrap_or_default()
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
    ensure!(!in_use(&world.folder), "«{}» está abierto en Minecraft. Sal de ese mundo para poder copiarlo entero.", world.name);
    Ok(())
}

pub fn read(folder: &Path) -> Result<World> {
    parse(folder, &std::fs::read(folder.join("level.dat"))?)
}

/// Lo que dice un `level.dat`. `folder` solo da el nombre si dentro no hay uno.
pub fn parse(folder: &Path, raw: &[u8]) -> Result<World> {
    let mut data = vec![];
    GzDecoder::new(raw).take(64 << 20).read_to_end(&mut data)?;
    let mut world = World {
        folder: folder.to_path_buf(),
        name: folder.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        version: None,
        last_played: 0,
        rules: BTreeMap::new(),
    };
    let mut nbt = Nbt { data: &data };
    ensure!(nbt.byte()? == COMPOUND, "level.dat no es válido");
    nbt.text()?;
    nbt.walk(COMPOUND, &mut vec![], &mut world)?;
    Ok(world)
}

const COMPOUND: u8 = 10;

/// El nombre de la regla si `path` es una. Hasta la 1.21.10 se guardaban como
/// texto; después, con su tipo y con `minecraft:` delante.
fn rule(path: &[String]) -> Option<&str> {
    match path {
        [data, rules, name] if data == "Data" && ["GameRules", "game_rules"].contains(&rules.as_str()) => {
            Some(name.trim_start_matches("minecraft:"))
        }
        _ => None,
    }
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

    fn walk(&mut self, tag: u8, path: &mut Vec<String>, out: &mut World) -> Result<()> {
        ensure!(path.len() < 64, "level.dat está dañado");
        match tag {
            1 => {
                let on = self.byte()? != 0;
                if let Some(name) = rule(path) {
                    out.rules.insert(name.into(), on.to_string());
                }
            }
            2 => _ = self.take(2)?,
            3 => {
                let value = i32::from_be_bytes(self.take(4)?.try_into()?);
                if let Some(name) = rule(path) {
                    out.rules.insert(name.into(), value.to_string());
                }
            }
            5 => _ = self.take(4)?,
            4 => {
                let value = i64::from_be_bytes(self.take(8)?.try_into()?);
                if *path == ["Data", "LastPlayed"] {
                    out.last_played = value;
                }
            }
            6 => _ = self.take(8)?,
            7 => self.skip(1)?,
            8 => {
                let value = self.text()?;
                if *path == ["Data", "LevelName"] && !value.trim().is_empty() {
                    out.name = value;
                } else if *path == ["Data", "Version", "Name"] {
                    out.version = Some(value);
                } else if let Some(name) = rule(path) {
                    out.rules.insert(name.into(), value);
                }
            }
            9 => {
                let (inner, many) = (self.byte()?, self.length()?);
                // Cada pieza ocupa algo; si no, unos pocos bytes darían mil vueltas.
                ensure!(inner != 0 || many == 0, "level.dat está dañado");
                for _ in 0..many {
                    path.push(String::new());
                    self.walk(inner, path, out)?;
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
                self.walk(inner, path, out)?;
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
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    #[test]
    fn sabe_si_minecraft_lo_tiene_abierto() {
        let dir = crate::tree::tests::temp("mundo-abierto");
        assert!(!in_use(&dir), "sin candado, nadie lo abrió nunca");
        crate::tree::tests::put(&dir, "session.lock", "x");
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

    #[test]
    fn lee_nombre_version_y_fecha() {
        let version = [named(3, "Id", &[0, 0, 0, 1]), named(8, "Name", &text("1.21.11")), vec![0]].concat();
        let list = [vec![8], 2i32.to_be_bytes().to_vec(), text("vanilla"), text("otro")].concat();
        let data = [
            named(11, "relleno", &[2i32.to_be_bytes(), [1; 4], [2; 4]].concat()),
            named(9, "Enabled", &list),
            named(8, "LevelName", &text("Isla de Ñandú")),
            named(4, "LastPlayed", &1_766_000_000_000i64.to_be_bytes()),
            named(10, "Version", &version),
            named(10, "GameRules", &[named(8, "keepInventory", &text("true")), vec![0]].concat()),
            named(10, "game_rules", &[named(3, "minecraft:random_tick_speed", &9i32.to_be_bytes()), vec![0]].concat()),
            vec![0],
        ]
        .concat();
        let root = [named(10, "", &named(10, "Data", &data)), vec![0]].concat();
        let dir = std::env::temp_dir().join(format!("bonfire-mundo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut gz = GzEncoder::new(vec![], Compression::fast());
        gz.write_all(&root).unwrap();
        let packed = gz.finish().unwrap();
        std::fs::write(dir.join("level.dat"), &packed).unwrap();

        let world = read(&dir).unwrap();
        assert_eq!((world.name.as_str(), world.last_played), ("Isla de Ñandú", 1_766_000_000_000));
        assert_eq!(world.version.as_deref(), Some("1.21.11"));
        assert_eq!((world.rules["keepInventory"].as_str(), world.rules["random_tick_speed"].as_str()), ("true", "9"));
        assert!(world.fits("1.21.11") && world.fits("26.3") && !world.fits("1.21.10"));

        // Una lista de dos mil millones de nadas ocupa cinco bytes.
        let endless = [named(10, "", &named(9, "x", &[0, 0x7f, 0xff, 0xff, 0xff])), vec![0]].concat();
        let mut gz = GzEncoder::new(vec![], Compression::fast());
        gz.write_all(&endless).unwrap();
        std::fs::write(dir.join("level.dat"), gz.finish().unwrap()).unwrap();
        assert!(read(&dir).unwrap_err().to_string().contains("dañado"));

        // Un archivo cortado da error, no un cuelgue ni un pánico.
        for cut in 1..root.len() - 1 {
            let mut gz = GzEncoder::new(vec![], Compression::fast());
            gz.write_all(&root[..cut]).unwrap();
            std::fs::write(dir.join("level.dat"), gz.finish().unwrap()).unwrap();
            assert!(read(&dir).is_err(), "cortado en {cut}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
