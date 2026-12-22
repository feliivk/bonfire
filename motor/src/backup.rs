//! Copias de seguridad: un zip por copia, con la fecha en el nombre.

use crate::files::copy_dir;
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDateTime;
use std::fs::File;
use std::io::{self, BufReader, BufWriter};
use std::path::{Component, Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    /// La pidió el usuario: nunca se borra sola.
    Manual,
    Automatic,
    /// Se hizo antes de restaurar otra o de cambiar de versión.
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

/// De la más nueva a la más vieja.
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

/// Las que sobran si solo se guardan `keep` de cada clase no manual.
pub fn surplus(all: &[Backup], keep: usize) -> Vec<&Backup> {
    let of = |reason| all.iter().filter(move |b| b.reason == reason).skip(keep.max(1));
    of(Reason::Automatic).chain(of(Reason::Safety)).collect()
}

fn excluded(relative: &Path, exclude: &[String]) -> bool {
    exclude.iter().any(|e| relative == Path::new(e))
}

/// Las rutas de los archivos que entran en la copia, relativas a `root`.
fn contents(root: &Path, dir: &Path, exclude: &[String], out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("No se pudo leer {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let relative = path.strip_prefix(root)?;
        if excluded(relative, exclude) {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            contents(root, &path, exclude, out)?;
        } else if kind.is_file() {
            out.push(relative.to_path_buf());
        }
    }
    Ok(())
}

pub fn create(
    root: &Path,
    dest: &Path,
    exclude: &[String],
    now: NaiveDateTime,
    reason: Reason,
    version: &str,
    progress: &dyn Fn(u64, u64),
) -> Result<()> {
    let mut files = vec![];
    contents(root, root, exclude, &mut files)?;
    files.sort();
    ensure!(!files.is_empty(), "Todavía no hay nada que copiar. Enciende el servidor al menos una vez.");
    let total = files.iter().filter_map(|f| root.join(f).metadata().ok()).map(|m| m.len()).sum();

    std::fs::create_dir_all(dest)?;
    let name = format!("{}_{}_{version}.zip", now.format(DATE), reason.word());
    let part = dest.join(format!("{name}.parte"));
    let result = (|| -> Result<()> {
        let mut zip = ZipWriter::new(BufWriter::new(File::create(&part)?));
        let mut done = 0;
        for file in &files {
            let path = root.join(file);
            let mut source = match File::open(&path) {
                Ok(f) => f,
                // El servidor puede borrar un temporal mientras se copia.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("No se pudo leer {}", file.display())),
            };
            // Los mundos y los jar ya vienen comprimidos.
            let packed = file.extension().is_some_and(|e| ["mca", "jar", "png", "zip", "gz", "dat"].iter().any(|p| e == *p));
            let method = if packed { CompressionMethod::Stored } else { CompressionMethod::Deflated };
            let options = SimpleFileOptions::default().compression_method(method).large_file(true);
            let inside = file.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            zip.start_file(inside, options)?;
            done += io::copy(&mut source, &mut zip).with_context(|| format!("No se pudo copiar {}", file.display()))?;
            progress(done, total);
        }
        zip.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e.context("No se pudo hacer la copia. ¿Queda espacio en el disco?"));
    }
    std::fs::rename(&part, dest.join(name))?;
    Ok(())
}

/// Cambia el contenido del servidor por el de la copia. Lo que las copias no
/// incluyen se queda como está. Si algo falla, se vuelve al estado anterior.
pub fn restore(archive: &Path, root: &Path, exclude: &[String]) -> Result<()> {
    let side = |name: &str| root.with_added_extension(name);
    let (fresh, old) = (side("restaurando"), side("anterior"));
    if fresh.exists() {
        std::fs::remove_dir_all(&fresh)?;
    }
    // Si quedó de un corte a mitad, ahí está lo único bueno: no se toca.
    if old.exists() {
        bail!("Quedó una restauración a medias en {}. Revísala antes de seguir.", old.display());
    }
    let mut zip = ZipArchive::new(BufReader::new(File::open(archive)?)).context("La copia está dañada")?;
    // `extract` rechaza las rutas que intentan salir de la carpeta.
    if let Err(e) = zip.extract(&fresh) {
        let _ = std::fs::remove_dir_all(&fresh);
        return Err(e).context("La copia está dañada. Tu mundo actual no se tocó.");
    }

    std::fs::create_dir_all(&old)?;
    let swap = (|| -> Result<()> {
        move_all(root, &old, &|name| excluded(name, exclude))?;
        move_all(&fresh, root, &|_| false)
    })();
    if let Err(e) = swap {
        let _ = move_all(root, &fresh, &|name| excluded(name, exclude));
        move_all(&old, root, &|_| false)
            .with_context(|| format!("No se pudo restaurar ni volver atrás. Tu mundo está entero en {}", old.display()))?;
        let _ = std::fs::remove_dir_all(&old);
        let _ = std::fs::remove_dir_all(&fresh);
        return Err(e.context("No se pudo restaurar. Todo quedó como estaba."));
    }
    // Un corte aquí solo deja basura; el mundo restaurado ya está en su sitio.
    std::fs::remove_dir_all(&fresh)?;
    std::fs::remove_dir_all(&old)?;
    Ok(())
}

fn move_all(from: &Path, to: &Path, skip: &dyn Fn(&Path) -> bool) -> Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = PathBuf::from(entry.file_name());
        if skip(&name) {
            continue;
        }
        let target = to.join(&name);
        if target.is_dir() {
            // Quedó una carpeta con algo excluido dentro, como session.lock.
            copy_dir(&entry.path(), &target, &|_| false)?;
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::rename(entry.path(), &target)
                .with_context(|| format!("Otro programa está usando {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Comprueba que el nombre sea de una copia y no una ruta cualquiera.
pub fn path(dir: &Path, file: &str) -> Result<PathBuf> {
    let single = matches!(Path::new(file).components().collect::<Vec<_>>()[..], [Component::Normal(_)]);
    ensure!(single && parse(file, 0).is_some(), "Esa copia no existe.");
    Ok(dir.join(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fogata-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 21).unwrap().and_hms_opt(21, 46, 5).unwrap()
    }

    #[test]
    fn copia_y_restaura_sin_tocar_lo_excluido() {
        let dir = temp("copias");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        let exclude = ["server.jar".to_string(), "logs".into(), "world/session.lock".into()];
        write(&root, "server.jar", "jar");
        write(&root, "logs/latest.log", "log");
        write(&root, "world/session.lock", "x");
        write(&root, "world/level.dat", "mundo bueno");
        write(&root, "world/región/r.0.0.mca", &"trozo".repeat(5000));
        write(&root, "ops.json", "[]");
        create(&root, &dest, &exclude, now(), Reason::Manual, "1.21.11", &|_, _| {}).unwrap();

        let all = list(&dest);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].file, "2026-12-21_21-46-05_manual_1.21.11.zip");
        assert_eq!((all[0].at, all[0].reason, all[0].version.as_str()), (now(), Reason::Manual, "1.21.11"));

        write(&root, "world/level.dat", "mundo roto");
        write(&root, "world/nuevo.dat", "sobra");
        write(&root, "plugins/raro.jar", "sobra");
        std::fs::remove_file(root.join("ops.json")).unwrap();
        restore(&path(&dest, &all[0].file).unwrap(), &root, &exclude).unwrap();
        let read = |f: &str| std::fs::read_to_string(root.join(f)).ok();
        assert_eq!(read("world/level.dat").as_deref(), Some("mundo bueno"));
        assert_eq!(read("world/región/r.0.0.mca").map(|t| t.len()), Some(25_000));
        assert_eq!(read("ops.json").as_deref(), Some("[]"));
        assert_eq!((read("world/nuevo.dat"), read("plugins/raro.jar")), (None, None));
        assert_eq!((read("server.jar").as_deref(), read("logs/latest.log").as_deref()), (Some("jar"), Some("log")));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "no deja carpetas a medias");

        // Con la copia dañada no se toca nada.
        let raw = std::fs::read(dest.join(&all[0].file)).unwrap();
        std::fs::write(dest.join(&all[0].file), &raw[..raw.len() / 2]).unwrap();
        assert!(restore(&dest.join(&all[0].file), &root, &exclude).is_err());
        assert_eq!(read("world/level.dat").as_deref(), Some("mundo bueno"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Un archivo abierto por otro programa impide moverlo en Windows.
    #[cfg(windows)]
    #[test]
    fn si_no_puede_restaurar_vuelve_atras() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp("bloqueo");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "a.txt", "viejo");
        write(&root, "world/level.dat", "viejo");
        create(&root, &dest, &[], now(), Reason::Manual, "1.21.11", &|_, _| {}).unwrap();
        write(&root, "a.txt", "actual");
        write(&root, "world/level.dat", "actual");
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(root.join("world/level.dat")).unwrap();
        let error = restore(&dest.join(&list(&dest)[0].file), &root, &[]).unwrap_err();
        assert!(format!("{error:#}").contains("Todo quedó como estaba"), "{error:#}");
        drop(lock);
        for file in ["a.txt", "world/level.dat"] {
            assert_eq!(std::fs::read_to_string(root.join(file)).unwrap(), "actual", "{file}");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn las_manuales_no_se_borran_solas() {
        let make = |minute: u32, reason| {
            let at = now().date().and_hms_opt(10, minute, 0).unwrap();
            Backup { file: format!("{minute}"), at, reason, version: "1.21.11".into(), size: 1 }
        };
        let mut all: Vec<Backup> = (0..6).map(|m| make(m, Reason::Automatic)).collect();
        all.extend((10..14).map(|m| make(m, Reason::Manual)));
        all.sort_by(|a, b| b.at.cmp(&a.at));
        let gone: Vec<&str> = surplus(&all, 4).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["1", "0"]);
        assert_eq!(surplus(&all, 0).len(), 5, "siempre queda al menos una");
    }

    #[test]
    fn solo_acepta_nombres_de_copias() {
        let dir = Path::new("copias");
        assert!(path(dir, "2026-12-21_21-46-05_manual_1.21.11.zip").is_ok());
        for malo in
            ["../x.zip", "..\\2026-12-21_21-46-05_manual_1.zip", "otro.zip", "", "C:\\x.zip", "ñandúes-muy-largos-x_y_z.zip"]
        {
            assert!(path(dir, malo).is_err(), "{malo}");
        }
    }
}
