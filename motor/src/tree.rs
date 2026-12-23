//! Una carpeta o un zip vistos igual: archivos con su ruta, que se pueden leer
//! y copiar.

use crate::files::{self, inside, odd};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use zip::ZipArchive;

pub struct Tree {
    /// Rutas con `/` y lo que ocupa cada archivo.
    pub files: BTreeMap<String, u64>,
    /// Los enlaces a un sitio que ahora no está, como un disco sin conectar.
    pub broken: Vec<String>,
    from: From,
}

enum From {
    Folder(PathBuf),
    /// Con el sitio de cada archivo. Dentro puede llamarse de otra manera: algunos
    /// programas escriben las rutas con `\`, y muchos las meten todas en una carpeta.
    Zip(Mutex<ZipArchive<BufReader<File>>>, HashMap<String, usize>),
}

/// Con más que esto, seguro que se eligió la carpeta equivocada.
pub(crate) const MOST: usize = 1_000_000;
pub(crate) const DEEPEST: usize = 40;

/// Carpetas que son parte del contenido aunque vengan solas.
const OWN: [&str; 6] = ["mods", "plugins", "config", "world", "servidor", "overrides"];

fn walk(dir: &Path, at: &str, depth: usize, out: &mut BTreeMap<String, u64>, broken: &mut Vec<String>) -> Result<()> {
    ensure!(out.len() < MOST && depth < DEEPEST, "Ahí hay demasiados archivos. Elige la carpeta del servidor.");
    for entry in std::fs::read_dir(dir).with_context(|| format!("No se pudo leer {}", dir.display()))? {
        let entry = entry?;
        let name = format!("{at}{}", entry.file_name().to_string_lossy());
        // Un enlace a otro disco cuenta como lo que hay al otro lado.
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
        let file = File::open(path).with_context(|| format!("No se pudo abrir {}", path.display()))?;
        let mut zip = ZipArchive::new(BufReader::new(file)).context("Ese archivo no es un zip o está dañado.")?;
        ensure!(zip.len() < MOST, "Ese archivo trae demasiados archivos dentro.");
        let mut places = HashMap::new();
        for i in 0..zip.len() {
            let entry = zip.by_index_raw(i)?;
            let name = entry.name()?.replace('\\', "/");
            if !entry.is_dir() && !name.ends_with('/') && !name.starts_with("__MACOSX/") {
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

    /// Cómo se llama de verdad: Windows encuentra `Mundo` aunque se pida `mundo`.
    pub fn real(&self, file: &str) -> Option<&str> {
        let same = || self.files.keys().find(|name| cfg!(windows) && files::same_name(name, file));
        self.files.get_key_value(file).map(|(name, _)| name).or_else(same).map(String::as_str)
    }

    /// Lo que hay dentro de `folder/`, con la ruta a partir de ahí.
    pub fn under<'a>(&'a self, folder: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        let start = format!("{folder}/");
        let from = self.files.range(start.clone()..).map(|(name, _)| name.as_str());
        from.map_while(move |name| name.strip_prefix(start.as_str()))
    }

    /// Lo que pesa lo que `place` se lleve. Un archivo hecho con mala idea puede
    /// decir que pesa lo que sea.
    pub fn weigh(&self, place: &dyn Fn(&str) -> bool) -> u64 {
        let sizes = self.files.iter().filter(|(name, _)| place(name)).map(|(_, size)| *size);
        sizes.fold(0, u64::saturating_add)
    }

    /// `None` si no está o pesa más que `limit`.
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

    /// Copia lo que `place` diga y donde diga, con ruta relativa a `to`. `on`
    /// recibe los bytes de cada archivo. Devuelve los que Windows no deja crear.
    pub fn copy(&self, to: &Path, place: &dyn Fn(&str) -> Option<String>, on: &dyn Fn(u64)) -> Result<Vec<String>> {
        let (mut made, mut left) = (HashSet::new(), vec![]);
        for (name, size) in &self.files {
            let Some(target) = place(name) else { continue };
            if odd(&target) {
                left.push(target);
                continue;
            }
            let target = to.join(inside(&target).with_context(|| format!("Trae un archivo con una ruta rara: {name}"))?);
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
                        // Uno hecho con mala idea puede dar más de lo que dice. Y sin llegar
                        // al final no se comprueba que venga entero.
                        let done = io::copy(&mut entry.take(size.saturating_add(1)), &mut out)?;
                        ensure!(done == *size, "No mide lo que dice: ese archivo está dañado.");
                        out.into_inner().map_err(|e| e.into_error())?;
                        Ok(done)
                    }
                }
            };
            on(copy().with_context(|| format!("No se pudo copiar {name}"))?);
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
        // Con el mismo nombre en dos pruebas, una borraría lo que está usando la otra.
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
    fn un_zip_y_una_carpeta_dan_lo_mismo() {
        let dir = temp("arbol");
        let files: [(&str, &[u8]); 4] =
            [("server.properties", b"a=1"), ("mods/uno.jar", b"1"), ("mods/dos.jar", b"22"), ("mods-viejos/x.jar", b"3")];
        files.iter().for_each(|(name, body)| put(&dir.join("carpeta"), name, body));
        let nested: Vec<(String, &[u8])> = files.iter().map(|(n, b)| (format!("Mi Pack v1/{n}"), *b)).collect();
        let nested: Vec<(&str, &[u8])> = nested.iter().map(|(n, b)| (n.as_str(), *b)).collect();
        put(&dir, "pack.zip", zip(&nested));
        for path in [dir.join("carpeta"), dir.join("pack.zip")] {
            let tree = Tree::open(&path).unwrap();
            assert_eq!(tree.files.values().sum::<u64>(), 7);
            assert_eq!(tree.under("mods").collect::<Vec<_>>(), ["dos.jar", "uno.jar"]);
            assert_eq!((tree.text("server.properties").as_deref(), tree.has("nada")), (Some("a=1"), false));
            let out = dir.join("salida");
            tree.copy(&out, &|n| n.strip_prefix("mods/").map(|n| format!("m/{n}")), &|_| {}).unwrap();
            assert_eq!(std::fs::read(out.join("m/dos.jar")).unwrap(), b"22");
            assert!(!out.join("server.properties").exists());
            std::fs::remove_dir_all(&out).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows PowerShell escribe las rutas con `\`, y en Linux se puede llamar a un
    /// archivo como aquí no se deja.
    #[test]
    fn un_zip_de_otro_programa_se_abre_igual() {
        let dir = temp("otras-barras");
        put(&dir, "pack.zip", zip(&[("Mi Pack\\mods\\uno.jar", b"1"), ("Mi Pack\\config\\aux.toml", b"22")]));
        let tree = Tree::open(&dir.join("pack.zip")).unwrap();
        assert_eq!(tree.files.keys().collect::<Vec<_>>(), ["config/aux.toml", "mods/uno.jar"]);
        assert_eq!(tree.bytes("mods/uno.jar", 9).as_deref(), Some(&b"1"[..]));
        assert_eq!(tree.copy(&dir.join("salida"), &|n| Some(n.into()), &|_| {}).unwrap(), ["config/aux.toml"]);
        assert_eq!(std::fs::read(dir.join("salida/mods/uno.jar")).unwrap(), b"1");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lo_de_solo_lectura_y_lo_danado_no_pasan_igual() {
        let dir = temp("solo-lectura");
        put(&dir.join("de"), "world/level.dat", "mundo");
        let path = dir.join("de/world/level.dat");
        let mut rights = path.metadata().unwrap().permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&path, rights).unwrap();
        Tree::open(&dir.join("de")).unwrap().copy(&dir.join("a"), &|n| Some(n.into()), &|_| {}).unwrap();
        if cfg!(windows) {
            std::fs::write(dir.join("a/world/level.dat"), "se puede guardar").unwrap();
            assert!(path.metadata().unwrap().permissions().readonly(), "el original se queda como estaba");
            files::open_up(&path).unwrap();
        }

        // Con otra suma de comprobación, no es lo que se guardó.
        let mut raw = zip(&[("a.txt", b"hola hola hola")]);
        let list = raw.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        raw[list + 16] ^= 0xff;
        put(&dir, "roto.zip", raw);
        let error = Tree::open(&dir.join("roto.zip")).unwrap().copy(&dir.join("b"), &|n| Some(n.into()), &|_| {});
        assert!(format!("{:#}", error.unwrap_err()).contains("No se pudo copiar a.txt"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn un_zip_no_escribe_fuera_de_su_sitio() {
        let dir = temp("fuera");
        put(&dir, "malo.zip", zip(&[("a.txt", b"bien"), ("../../fuera.txt", b"mal")]));
        let tree = Tree::open(&dir.join("malo.zip")).unwrap();
        assert!(tree.copy(&dir.join("uno/dos"), &|n| Some(n.into()), &|_| {}).is_err());
        assert!(!dir.join("fuera.txt").exists());
        put(&dir, "nada.zip", "esto no es un zip");
        assert!(Tree::open(&dir.join("nada.zip")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
