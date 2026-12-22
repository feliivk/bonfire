//! Lo que llega a la carpeta de Descargas. Hay páginas que no dejan descargar a
//! los programas: el usuario lo baja con su navegador y aquí se reconoce.

use crate::detect::{self, Found};
use crate::engine::Engine;
use crate::jar::{self, JarInfo};
use crate::packs::OnlyList;
use crate::worlds::{self, World};
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Cómo acaban los archivos que un navegador todavía está bajando.
const HALF: [&str; 4] = ["crdownload", "part", "download", "opdownload"];
/// Una descarga a medias que nadie toca desde hace esto ya no va a terminar.
const STALE: Duration = Duration::from_secs(60 * 60);
/// Un mod de otro día será para otra cosa.
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// Cuántos archivos se abren, de los más nuevos, y cuántos se enseñan.
const LOOK: usize = 40;
const SHOWN: usize = 8;

/// Algo descargado que sirve.
#[derive(Clone, PartialEq, Debug)]
pub struct Arrival {
    pub path: PathBuf,
    pub what: Arrived,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Arrived {
    /// Con esto ya se puede crear un servidor.
    Server(Box<Found>),
    /// Un modpack de los de jugar: el nombre, y nada que instalar.
    OnlyList(String),
    /// Un mapa: un mundo que hizo otra persona.
    World(Box<World>),
    /// Un mod, y el archivo al que pondría al día si ya había otra versión.
    Addon(Arc<JarInfo>, Option<String>),
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Arrivals {
    pub list: Vec<Arrival>,
    /// El navegador sigue bajando algo.
    pub busy: bool,
}

/// Lo que se supo de cada archivo, para no abrirlo otra vez si no cambió.
pub(crate) type Seen = HashMap<PathBuf, (u64, SystemTime, Option<Arrived>)>;

fn ending(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// Lo que sirve de una carpeta, de lo más nuevo a lo más viejo.
fn gather(dir: &Path, ends: &[&str], age: Duration, seen: &Mutex<Seen>, read: &dyn Fn(&Path) -> Option<Arrived>) -> Arrivals {
    let mut out = Arrivals::default();
    let mut files = vec![];
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(info) = entry.metadata().ok().filter(|m| m.is_file()) else { continue };
        let (path, changed) = (entry.path(), info.modified().unwrap_or(SystemTime::UNIX_EPOCH));
        // Un reloj cambiado puede dejar archivos del futuro: cuentan como de ahora.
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
        // Leer uno grande tarda, y mientras hay quien quiere mirar los demás.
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
            // De uno en uno: dos a la vez abrirían los mismos.
            let _one = engine.0.gathering.lock();
            gather(&dir, ends, age, &engine.0.arrived, &read)
        };
        tokio::task::spawn_blocking(look).await.unwrap_or_default()
    }

    /// Los servidores y modpacks que hay en Descargas.
    pub async fn arrivals(&self, game: &str) -> Arrivals {
        self.unzipped(game, |what| !matches!(what, Arrived::World(_))).await
    }

    /// Los mapas que hay en Descargas.
    pub async fn arrived_worlds(&self, game: &str) -> Arrivals {
        self.unzipped(game, |what| matches!(what, Arrived::World(_))).await
    }

    /// Cada archivo se abre una vez y se sabe qué es, lo pida quien lo pida.
    async fn unzipped(&self, game: &str, wanted: fn(&Arrived) -> bool) -> Arrivals {
        let Ok(game) = self.game(game).cloned() else { return Arrivals::default() };
        let homes = self.0.places.launchers.clone();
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

    /// El dibujo de un mod recién descargado, por el nombre de su archivo.
    pub fn arrived_picture(&self, file: &str) -> Result<Vec<u8>> {
        let path = self.0.places.downloads.as_ref().context("No se mira ninguna carpeta.")?.join(file);
        let known = self.0.arrived.lock().unwrap().get(&path).and_then(|(_, _, what)| what.clone());
        let Some(Arrived::Addon(info, _)) = known else { bail!("Ya no está.") };
        jar::picture_of(&path, info.icon.as_ref().context("No trae dibujo.")?)
    }

    /// Los mods recién descargados que le sirven a un servidor y no tiene.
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
            // De cada uno cuenta lo último que se bajó, aunque ya esté puesto: si
            // no, se ofrecería volver a uno más viejo.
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
    fn mira_lo_descargado_una_sola_vez() {
        let (dir, seen, reads) = (temp("descargas"), Mutex::new(Seen::new()), Cell::new(0));
        let read = |path: &Path| {
            reads.set(reads.get() + 1);
            let name = path.file_stem()?.to_string_lossy().into_owned();
            (name != "fotos").then_some(Arrived::OnlyList(name))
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
        at("viejo.zip", 90);
        at("fotos.zip", 2);
        at("nuevo.ZIP", 1);
        at("mod.jar", 1);
        put(&dir, "vacio.zip", "");
        put(&dir, "dentro/otro.zip", "123");
        assert_eq!(look(&["zip"], Duration::MAX), (vec!["nuevo.ZIP".into(), "viejo.zip".into()], false));
        assert_eq!(look(&["zip"], FRESH).0, ["nuevo.ZIP"]);
        assert_eq!(reads.get(), 3, "lo que no cambió no se vuelve a abrir");
        at("nuevo.ZIP", 3);
        at("pack.zip.crdownload", 0);
        assert_eq!(look(&["zip", "jar"], FRESH), (vec!["mod.jar".into(), "nuevo.ZIP".into()], true));
        assert_eq!(reads.get(), 5);
        // La que nadie toca desde hace horas ya no va a terminar.
        at("pack.zip.crdownload", 5);
        assert!(!look(&["zip"], FRESH).1);
        assert_eq!(gather(&dir.join("no existe"), &["zip"], FRESH, &seen, &read), Arrivals::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
