//! Copias de seguridad: un zip por copia, con la fecha en el nombre.

use crate::files::{WRITING, check_room, discard, flush, relocate};
use anyhow::{Context, Result, ensure};
use chrono::{NaiveDateTime, TimeDelta};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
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

/// `mods/*.jar` vale para los archivos de esa carpeta: el asterisco no pasa de
/// una carpeta a otra.
fn fits(pattern: &str, path: &str) -> bool {
    fn part(pattern: &str, text: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == text,
            Some((start, rest)) => text
                .strip_prefix(start)
                .is_some_and(|left| (0..=left.len()).any(|i| left.is_char_boundary(i) && part(rest, &left[i..]))),
        }
    }
    let (mut patterns, mut parts) = (pattern.split('/'), path.split('/'));
    loop {
        match (patterns.next(), parts.next()) {
            (None, None) => return true,
            (Some(pattern), Some(text)) if part(pattern, text) => {}
            _ => return false,
        }
    }
}

pub(crate) fn excluded(relative: &str, exclude: &[String]) -> bool {
    exclude.iter().any(|e| fits(e, relative))
}

/// Las rutas de los archivos que no están excluidos, relativas a `root` y con
/// barras normales.
pub(crate) fn contents(root: &Path, exclude: &[String]) -> Result<Vec<String>> {
    fn walk(dir: &Path, at: &str, exclude: &[String], out: &mut Vec<String>) -> Result<()> {
        for entry in std::fs::read_dir(dir).with_context(|| format!("No se pudo leer {}", dir.display()))? {
            let entry = entry?;
            let name = format!("{at}{}", entry.file_name().to_string_lossy());
            if excluded(&name, exclude) {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), &format!("{name}/"), exclude, out)?;
            } else if kind.is_file() {
                out.push(name);
            }
        }
        Ok(())
    }
    let mut out = vec![];
    walk(root, "", exclude, &mut out)?;
    out.sort();
    Ok(out)
}

/// Un zip a medio escribir.
pub(crate) struct Zip(ZipWriter<BufWriter<File>>);

impl Zip {
    /// Lo escribe al lado y le pone su nombre cuando está completo.
    pub fn write(dest: &Path, fill: impl FnOnce(&mut Zip) -> Result<()>) -> Result<()> {
        let part = dest.with_added_extension(WRITING);
        let work = || -> Result<()> {
            let mut zip = Zip(ZipWriter::new(BufWriter::new(File::create(&part)?)));
            fill(&mut zip)?;
            Ok(zip.0.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?)
        };
        if let Err(e) = work() {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        Ok(std::fs::rename(&part, dest)?)
    }

    fn start(&mut self, name: &str) -> Result<()> {
        // Los mundos y los jar ya vienen comprimidos.
        let end = name.rsplit('.').next().unwrap_or_default();
        let packed = ["mca", "jar", "png", "zip", "gz", "dat", "ogg"].contains(&end);
        let method = if packed { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        let options = SimpleFileOptions::default().compression_method(method).large_file(true);
        Ok(self.0.start_file(name, options)?)
    }

    pub fn bytes(&mut self, name: &str, raw: &[u8]) -> Result<()> {
        self.start(name)?;
        Ok(self.0.write_all(raw)?)
    }

    /// Devuelve cuánto ocupaba. El servidor puede borrar un temporal mientras
    /// se copia, y eso no es un fallo.
    pub fn file(&mut self, name: &str, path: &Path) -> Result<u64> {
        let mut source = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e).with_context(|| format!("No se pudo leer {name}")),
        };
        self.start(name)?;
        io::copy(&mut source, &mut self.0).with_context(|| format!("No se pudo copiar {name}"))
    }
}

pub(crate) fn weigh(root: &Path, files: &[String]) -> u64 {
    files.iter().filter_map(|f| root.join(f).metadata().ok()).map(|m| m.len()).sum()
}

/// Devuelve el nombre del archivo.
pub fn create(
    root: &Path,
    dest: &Path,
    exclude: &[String],
    now: NaiveDateTime,
    reason: Reason,
    version: &str,
    progress: &dyn Fn(u64, u64),
) -> Result<String> {
    let files = contents(root, exclude)?;
    ensure!(!files.is_empty(), "Todavía no hay nada que copiar. Enciende el servidor al menos una vez.");
    let total = weigh(root, &files);
    // Con el disco lleno, quien está jugando se queda sin guardar.
    check_room(dest, total).context("No se pudo hacer la copia")?;
    std::fs::create_dir_all(dest)?;
    // Dos copias en el mismo segundo no se pisan.
    let named = |late| format!("{}_{}_{version}.zip", (now + TimeDelta::seconds(late)).format(DATE), reason.word());
    let name = (0..).map(named).find(|name| !dest.join(name).exists()).unwrap_or_default();
    let fill = |zip: &mut Zip| {
        let mut done = 0;
        for file in &files {
            done += zip.file(file, &root.join(file))?;
            progress(done, total);
        }
        Ok(())
    };
    Zip::write(&dest.join(&name), fill).context("No se pudo hacer la copia. ¿Queda espacio en el disco?")?;
    Ok(name)
}

/// Las carpetas de paso de una restauración, al lado de la del servidor. Cuáles
/// hay dice por dónde iba, y así se puede seguir aunque se corte.
struct Steps {
    root: PathBuf,
    /// Lo que trae la copia.
    fresh: PathBuf,
    /// Lo de ahora mientras sale. Si se corta, vuelve a su sitio.
    leaving: PathBuf,
    /// Lo de antes, cuando ya salió todo. Si se corta, se termina de poner lo nuevo.
    old: PathBuf,
}

const TRASH: &str = "sobra";

impl Steps {
    fn of(root: &Path) -> Steps {
        let side = |name: &str| root.with_added_extension(name);
        Steps { root: root.into(), fresh: side("restaurando"), leaving: side("saliendo"), old: side("cambiado") }
    }

    fn enter(&self) -> Result<()> {
        move_all(&self.fresh, &self.root, "", &|_| false)
    }

    fn come_back(&self) -> Result<()> {
        move_all(&self.leaving, &self.root, "", &|_| false)?;
        let _ = discard(&self.leaving);
        Ok(())
    }

    /// Deja todo como antes de empezar.
    fn undo(&self, stays: &dyn Fn(&str) -> bool) -> Result<()> {
        if self.old.exists() {
            // Sale primero lo nuevo: mezclado, no se sabría de quién es cada archivo.
            move_all(&self.root, &self.fresh, "", stays)?;
            relocate(&self.old, &self.leaving)?;
        }
        self.come_back()?;
        let _ = discard(&self.fresh);
        Ok(())
    }

    /// Borra lo que ya no hace falta. Primero le cambia el nombre, para que no
    /// estorbe aunque Windows no lo deje borrar hasta otro día.
    fn sweep(&self) {
        let _ = discard(&self.fresh);
        let mut names = (0..).map(|n| self.root.with_added_extension(format!("{TRASH}{n}")));
        if self.old.exists()
            && let Some(aside) = names.find(|name| !name.exists())
        {
            let _ = std::fs::rename(&self.old, aside);
        }
        let start = format!("{}.{TRASH}", self.root.file_name().unwrap_or_default().to_string_lossy());
        for entry in self.root.parent().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(&start) {
                let _ = discard(&entry.path());
            }
        }
    }
}

/// Termina o deshace una restauración que se cortó, aunque fuera por un corte de
/// luz. Dice si el servidor acabó con lo de la copia.
pub fn recover(root: &Path) -> Result<bool> {
    let at = Steps::of(root);
    let half = at.old.exists() && at.fresh.exists();
    if half {
        at.enter()?;
    } else if at.leaving.exists() {
        at.come_back()?;
    }
    at.sweep();
    Ok(half)
}

/// Cambia el contenido del servidor por el de la copia. Lo que las copias no
/// incluyen se queda como está. Si algo falla, se vuelve al estado anterior.
pub fn restore(archive: &Path, root: &Path, exclude: &[String]) -> Result<()> {
    recover(root)?;
    let at = Steps::of(root);
    ensure!(!at.old.exists(), "Otro programa está usando {}. Ciérralo y prueba otra vez.", at.old.display());
    // Lo que quedara de otra vez se mezclaría con lo de esta.
    discard(&at.fresh)?;
    let mut zip = ZipArchive::new(BufReader::new(File::open(archive)?)).context("La copia está dañada")?;
    check_room(root, zip.decompressed_size().map_or(0, |size| size as u64)).context("No se pudo restaurar la copia")?;
    // `extract` rechaza las rutas que intentan salir de la carpeta.
    let out = zip.extract(&at.fresh).map_err(Into::into).and_then(|()| flush_all(&at.fresh));
    if let Err(e) = out {
        let _ = discard(&at.fresh);
        return Err(e).context("La copia está dañada. Tu mundo actual no se tocó.");
    }

    let stays = |name: &str| excluded(name, exclude);
    std::fs::create_dir_all(&at.leaving)?;
    let out = move_all(root, &at.leaving, "", &stays).and_then(|()| relocate(&at.leaving, &at.old));
    if let Err(e) = out.and_then(|()| at.enter()) {
        at.undo(&stays)
            .context("No se pudo restaurar ni volver atrás. No falta nada: se intenta otra vez al encender el servidor.")?;
        return Err(e.context("No se pudo restaurar. Todo quedó como estaba."));
    }
    at.sweep();
    Ok(())
}

/// Lo de antes se borra al terminar, así que lo nuevo tiene que estar ya en el
/// disco: con un corte de luz se perderían los dos.
fn flush_all(dir: &Path) -> Result<()> {
    contents(dir, &[])?.iter().try_for_each(|file| Ok(flush(&dir.join(file))?))
}

/// Mueve todo menos lo que diga `keep`, que se queda en su sitio.
fn move_all(from: &Path, to: &Path, at: &str, keep: &dyn Fn(&str) -> bool) -> Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = format!("{at}{}", entry.file_name().to_string_lossy());
        if keep(&name) {
            continue;
        }
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        // Una carpeta va de una vez, salvo que deje algo o ya haya otra igual.
        if entry.file_type()?.is_dir() && (target.is_dir() || holds(&path, &name, keep)?) {
            std::fs::create_dir_all(&target)?;
            move_all(&path, &target, &format!("{name}/"), keep)?;
            // Si quedó algo dentro, sigue ahí.
            let _ = std::fs::remove_dir(&path);
        } else {
            relocate(&path, &target)?;
        }
    }
    Ok(())
}

/// Si dentro de una carpeta hay algo que se queda.
fn holds(dir: &Path, at: &str, keep: &dyn Fn(&str) -> bool) -> Result<bool> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = format!("{at}/{}", entry.file_name().to_string_lossy());
        if keep(&name) || entry.file_type()?.is_dir() && holds(&entry.path(), &name, keep)? {
            return Ok(true);
        }
    }
    Ok(false)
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
        let dir = std::env::temp_dir().join(format!("bonfire-{name}-{}", std::process::id()));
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
        let files = ["a.txt", "world/data/a.dat", "world/level.dat", "world/region/r.mca", "z.txt"];
        files.iter().for_each(|file| write(&root, file, "viejo"));
        create(&root, &dest, &[], now(), Reason::Manual, "1.21.11", &|_, _| {}).unwrap();
        files.iter().for_each(|file| write(&root, file, "actual"));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(root.join("world/level.dat")).unwrap();
        let error = restore(&dest.join(&list(&dest)[0].file), &root, &[]).unwrap_err();
        assert!(format!("{error:#}").contains("Todo quedó como estaba"), "{error:#}");
        drop(lock);
        for file in files {
            assert_eq!(std::fs::read_to_string(root.join(file)).unwrap(), "actual", "{file}");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Cada fila es cómo quedan las carpetas si el PC se apaga en ese momento.
    #[test]
    fn una_restauracion_cortada_se_termina_o_se_deshace() {
        let dir = temp("corte");
        let root = dir.join("servidor");
        for (when, folders, expected, finished) in [
            ("sacando la copia del zip", &[("servidor", "ab"), ("servidor.restaurando", "a")][..], "actual", false),
            (
                "sacando lo de ahora",
                &[("servidor", "b"), ("servidor.saliendo", "a"), ("servidor.restaurando", "ab")],
                "actual",
                false,
            ),
            (
                "poniendo lo de la copia",
                &[("servidor", "a"), ("servidor.cambiado", "ab"), ("servidor.restaurando", "b")],
                "copia",
                true,
            ),
            ("borrando lo que sobra", &[("servidor", "ab"), ("servidor.cambiado", "b")], "copia", false),
        ] {
            std::fs::remove_dir_all(&dir).unwrap();
            for (folder, files) in folders {
                // La carpeta del servidor lleva lo que ya le tocaba en ese paso.
                let from_copy = *folder == "servidor.restaurando" || *folder == "servidor" && expected == "copia";
                for file in files.chars() {
                    write(&dir.join(folder), &format!("world/{file}.dat"), if from_copy { "copia" } else { "actual" });
                }
            }
            assert_eq!(recover(&root).unwrap(), finished, "{when}");
            for file in ["a", "b"] {
                assert_eq!(std::fs::read_to_string(root.join(format!("world/{file}.dat"))).unwrap(), expected, "{when}");
            }
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "{when}: no deja carpetas a medias");
        }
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
        all.sort_by_key(|b| std::cmp::Reverse(b.at));
        let gone: Vec<&str> = surplus(&all, 4).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["1", "0"]);
        assert_eq!(surplus(&all, 0).len(), 5, "siempre queda al menos una");
    }

    #[test]
    fn los_mods_y_los_candados_se_quedan_en_su_sitio() {
        let dir = temp("patrones");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        let exclude: Vec<String> = ["libraries", "*.jar", "mods/*.jar", "*/session.lock"].map(String::from).into();
        write(&root, "mods/tacz.jar", "mod");
        write(&root, "mods/notas/leeme.txt", "bueno");
        write(&root, "config/mod/dentro.jar", "bueno");
        write(&root, "libraries/a/b.jar", "librería");
        write(&root, "forge-1.20.1.jar", "jar");
        write(&root, "mundo/session.lock", "x");
        write(&root, "mundo/data/session.lock", "bueno");
        create(&root, &dest, &exclude, now(), Reason::Manual, "1.20.1", &|_, _| {}).unwrap();
        assert_eq!(
            contents(&root, &exclude).unwrap(),
            ["config/mod/dentro.jar", "mods/notas/leeme.txt", "mundo/data/session.lock"]
        );

        write(&root, "mods/notas/leeme.txt", "roto");
        write(&root, "mods/nuevo.jar", "otro mod");
        write(&root, "mods/suelto.toml", "sobra");
        restore(&dest.join(&list(&dest)[0].file), &root, &exclude).unwrap();
        let read = |f: &str| std::fs::read_to_string(root.join(f)).ok();
        assert_eq!(read("mods/notas/leeme.txt").as_deref(), Some("bueno"));
        assert_eq!((read("mods/tacz.jar").as_deref(), read("mods/nuevo.jar").as_deref()), (Some("mod"), Some("otro mod")));
        assert_eq!((read("mundo/session.lock").as_deref(), read("mods/suelto.toml")), (Some("x"), None));
        assert_eq!(read("libraries/a/b.jar").as_deref(), Some("librería"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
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
