//! Copias de seguridad: un zip por copia, con la fecha en el nombre.

use crate::files::{WRITING, check_room, discard, inside, relocate, same_name};
use crate::setup::is_world;
use crate::tree::DEEPEST;
use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, NaiveDateTime, TimeDelta};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};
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

/// De las que se hacen antes de un cambio se guardan al menos estas: solo se
/// buscan cuando algo salió mal.
const PRIOR: usize = 3;
/// Y los días que se guarda además la primera de cada uno. Quien prueba varias
/// copias seguidas quiere poder volver a cómo estaba antes de empezar.
const FIRSTS: i64 = 7;

/// Las que sobran si se guardan `keep` automáticas. Las manuales no sobran nunca,
/// y tampoco la última de cada versión de Minecraft: es la única forma de volver.
pub fn surplus(all: &[Backup], keep: usize, now: NaiveDateTime) -> Vec<&Backup> {
    // Una fecha que todavía no llega es de cuando el reloj del PC estaba mal. Por
    // delante de las de ahora, no sobraría nunca y echaría a las buenas.
    let when = |b: &Backup| if b.at > now + TimeDelta::days(1) { NaiveDateTime::MIN } else { b.at };
    let mut all: Vec<&Backup> = all.iter().collect();
    all.sort_by_key(|b| std::cmp::Reverse(when(b)));
    let of = |reason| all.iter().copied().filter(move |b| b.reason == reason);
    let first = |b: &Backup| of(Reason::Safety).filter(|o| o.at.date() == b.at.date()).all(|o| o.at >= b.at);
    let spare = |b: &&Backup| (now.date() - when(b).date()).num_days() >= FIRSTS || !first(b);
    let last = |b: &&Backup| all.iter().find(|o| o.version == b.version).is_some_and(|o| o.file == b.file);
    let extra = of(Reason::Automatic).skip(keep.max(1)).chain(of(Reason::Safety).skip(keep.max(PRIOR)).filter(spare));
    extra.filter(|b| !last(b)).collect()
}

/// Si se puede abrir. De una que alguien movió, o se cortó al pasarla a otro disco,
/// no se puede fiar nadie.
pub(crate) fn opens(archive: &Path) -> bool {
    let zip = File::open(archive).ok().and_then(|file| ZipArchive::new(BufReader::new(file)).ok());
    zip.is_some_and(|zip| !zip.is_empty())
}

/// `mods/*.jar` vale para los archivos de esa carpeta: el asterisco no pasa de
/// una carpeta a otra. Con `**/` delante, el nombre vale en cualquiera.
fn fits(pattern: &str, path: &str) -> bool {
    fn part(pattern: &str, text: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == text,
            Some((start, rest)) => text
                .strip_prefix(start)
                .is_some_and(|left| (0..=left.len()).any(|i| left.is_char_boundary(i) && part(rest, &left[i..]))),
        }
    }
    if let Some(name) = pattern.strip_prefix("**/") {
        return part(name, path.rsplit('/').next().unwrap_or_default());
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

/// Lo que hay en una carpeta, menos lo excluido.
#[derive(Default)]
pub(crate) struct Survey {
    /// Las rutas de los archivos, a partir de ella y con barras normales.
    pub files: Vec<String>,
    /// Donde no se puede entrar: un enlace a un disco sin conectar, o una carpeta que
    /// Windows no deja abrir. Desde aquí se ven igual que si no hubiera nada.
    pub broken: Vec<String>,
}

/// El sitio por el que no se llega a un mundo, o a parte de él.
pub(crate) fn cut_off<'a>(broken: &'a [String], world: &str) -> Option<&'a String> {
    broken.iter().find(|link| is_world(link, world) || is_world(world, link))
}

/// Que no falte nada por estar en un disco que ahora no se puede leer.
pub(crate) fn reachable(link: Option<&String>) -> Result<()> {
    match link {
        Some(link) => bail!(
            "No se puede entrar en «{link}». Si está en otro disco, conéctalo; si es un enlace a algo que ya no existe, bórralo."
        ),
        None => Ok(()),
    }
}

pub(crate) fn contents(root: &Path, exclude: &[String]) -> Result<Vec<String>> {
    Ok(survey(root, exclude)?.files)
}

pub(crate) fn survey(root: &Path, exclude: &[String]) -> Result<Survey> {
    fn walk(dir: &Path, at: &str, depth: usize, exclude: &[String], out: &mut Survey) -> Result<()> {
        ensure!(depth < DEEPEST, "{} tiene demasiadas carpetas unas dentro de otras.", dir.display());
        for entry in std::fs::read_dir(dir).with_context(|| format!("No se pudo leer {}", dir.display()))? {
            let entry = entry?;
            let name = format!("{at}{}", entry.file_name().to_string_lossy());
            if excluded(&name, exclude) {
                continue;
            }
            let kind = entry.file_type()?;
            // Un enlace a otro disco cuenta como lo que hay al otro lado: el mundo
            // puede estar ahí.
            let folder = match kind.is_symlink() {
                true => std::fs::metadata(entry.path()).ok().map(|there| there.is_dir()),
                false => Some(kind.is_dir()),
            };
            match folder {
                Some(true) if std::fs::read_dir(entry.path()).is_err() => out.broken.push(name),
                Some(true) => walk(&entry.path(), &format!("{name}/"), depth + 1, exclude, out)?,
                Some(false) => out.files.push(name),
                None => out.broken.push(name),
            }
        }
        Ok(())
    }
    let mut out = Survey::default();
    walk(root, "", 0, exclude, &mut out)?;
    out.files.sort();
    Ok(out)
}

/// Un zip a medio escribir.
pub(crate) struct Zip {
    out: ZipWriter<BufWriter<File>>,
    /// Por donde pasa cada archivo.
    chunk: Vec<u8>,
}

impl Zip {
    /// Lo escribe al lado y le pone su nombre cuando está completo.
    pub fn write(dest: &Path, fill: impl FnOnce(&mut Zip) -> Result<()>) -> Result<()> {
        let part = dest.with_added_extension(WRITING);
        let work = || -> Result<()> {
            let mut zip = Zip { out: ZipWriter::new(BufWriter::new(File::create(&part)?)), chunk: vec![0; 1 << 20] };
            fill(&mut zip)?;
            Ok(zip.out.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?)
        };
        if let Err(e) = work().and_then(|()| relocate(&part, dest)) {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        Ok(())
    }

    fn start(&mut self, name: &str) -> Result<()> {
        // Los mundos y los jar ya vienen comprimidos.
        let end = name.rsplit('.').next().unwrap_or_default();
        let packed = ["mca", "jar", "png", "zip", "gz", "dat", "ogg"].contains(&end);
        let method = if packed { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        let options = SimpleFileOptions::default().compression_method(method).large_file(true);
        Ok(self.out.start_file(name, options)?)
    }

    pub fn bytes(&mut self, name: &str, raw: &[u8]) -> Result<()> {
        self.start(name)?;
        Ok(self.out.write_all(raw)?)
    }

    /// Mete un archivo, y si no se deja leer dice por qué. Entonces no queda nada de
    /// él, y se puede intentar otra vez.
    ///
    /// `on` recibe los bytes de cada trozo, y puede parar.
    fn take(&mut self, name: &str, path: &Path, on: &dyn Fn(u64) -> Result<()>) -> Result<Option<io::Error>> {
        // Uno que otro programa bloqueó se abre igual, pero no se deja leer: hay que
        // saberlo antes de empezar su parte.
        let opened = File::open(path).and_then(|mut source| Ok((source.read(&mut self.chunk)?, source)));
        let (mut read, mut source) = match opened {
            Ok(opened) => opened,
            Err(e) => return Ok(Some(e)),
        };
        self.start(name)?;
        while read > 0 {
            self.out.write_all(&self.chunk[..read])?;
            on(read as u64)?;
            read = match source.read(&mut self.chunk) {
                Ok(read) => read,
                Err(e) => {
                    self.out.abort_file()?;
                    return Ok(Some(e));
                }
            };
        }
        Ok(None)
    }

    /// Mete varios, y devuelve los que no se dejaron leer.
    fn take_all<'a>(
        &mut self,
        root: &Path,
        files: impl Iterator<Item = &'a String>,
        on: &dyn Fn(u64) -> Result<()>,
    ) -> Result<Vec<(&'a String, io::Error)>> {
        let mut left = vec![];
        for file in files {
            left.extend(self.take(file, &root.join(file), on)?.map(|e| (file, e)));
        }
        Ok(left)
    }

    /// Mete un archivo que no puede faltar.
    pub fn file(&mut self, name: &str, path: &Path, on: &dyn Fn(u64) -> Result<()>) -> Result<()> {
        self.take(name, path, on)?.map_or(Ok(()), Err).with_context(|| format!("No se pudo leer {name}"))
    }
}

pub(crate) fn weigh(root: &Path, files: &[String]) -> u64 {
    files.iter().filter_map(|f| root.join(f).metadata().ok()).map(|m| m.len()).sum()
}

/// Dice si un archivo es de algún mundo. Los complementos los hacen en carpetas con
/// cualquier nombre.
fn of_worlds<'a>(files: &'a [String], world: &'a str) -> impl Fn(&str) -> bool + 'a {
    let homes: Vec<&str> = files.iter().filter_map(|f| f.strip_suffix(HEART)).filter(|home| home.ends_with('/')).collect();
    move |file| is_world(file, world) || homes.iter().any(|home| file.starts_with(home))
}

/// Una huella de lo que se copiaría, sin leerlo: con la misma, una copia de ahora
/// sería igual que la de entonces.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Print {
    pub all: String,
    /// Solo la de los mundos, sin la configuración.
    pub worlds: String,
}

/// `None` si no hay nada que copiar.
pub(crate) fn print(root: &Path, exclude: &[String], world: &str) -> Result<Option<Print>> {
    let Survey { files, broken } = survey(root, exclude)?;
    reachable(cut_off(&broken, world))?;
    let of_world = of_worlds(&files, world);
    let (mut all, mut worlds) = (Sha1::new(), Sha1::new());
    for file in &files {
        let info = root.join(file).metadata().and_then(|info| Ok((info.len(), info.modified()?)));
        // De uno que no se deja mirar no se sabe, así que cuenta como recién cambiado.
        let (size, at) = info.unwrap_or((0, SystemTime::now()));
        let at = at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let line = format!("{file}\n{size} {at}\n");
        all.update(&line);
        if of_world(file) {
            worlds.update(&line);
        }
    }
    let hex = |sum: Sha1| sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    Ok((!files.is_empty()).then(|| Print { all: hex(all), worlds: hex(worlds) }))
}

/// Qué lleva una copia.
pub struct Plan<'a> {
    /// La carpeta del mundo.
    pub world: &'a str,
    pub exclude: &'a [String],
    /// Lo que no puede faltar, dentro de cualquier mundo.
    pub vital: &'a [String],
}

#[derive(Clone, PartialEq, Debug)]
pub struct Made {
    /// El nombre del archivo.
    pub file: String,
    /// Los que no se dejaron leer. Ninguno es de los que no pueden faltar.
    pub missed: Vec<String>,
}

/// Las vueltas que se dan por los que no se dejaron leer: el antivirus los suelta
/// enseguida. Se dan al final y con todos a la vez, porque quien juega está
/// esperando a que el mundo se vuelva a guardar.
const TRIES: usize = 12;
/// Y las que se dan si no falta nada importante.
const BRIEF: usize = 2;
const PAUSE: Duration = Duration::from_millis(250);

const HEART: &str = "level.dat";

/// Si a un archivo no se llega porque está en un disco que se desconectó, y no
/// porque alguien lo haya borrado.
fn unplugged(root: &Path, file: &str) -> bool {
    let mut at = root.to_path_buf();
    if !at.is_dir() {
        return true;
    }
    for part in file.split('/') {
        at.push(part);
        if at.symlink_metadata().is_err() {
            return false;
        }
        if at.metadata().is_err() {
            return true;
        }
    }
    false
}

/// `progress` recibe lo que lleva y el total, y puede parar.
pub fn create(
    root: &Path,
    dest: &Path,
    plan: &Plan,
    now: NaiveDateTime,
    reason: Reason,
    version: &str,
    progress: &dyn Fn(u64, u64) -> Result<()>,
) -> Result<Made> {
    let Survey { files, broken } = survey(root, plan.exclude)?;
    // Una copia sin el mundo parecería buena hasta el día que hiciera falta.
    reachable(cut_off(&broken, plan.world))?;
    ensure!(!files.is_empty(), "Todavía no hay nada que copiar. Enciende el servidor al menos una vez.");
    let heart = format!("{}/{HEART}", plan.world);
    ensure!(
        files.iter().any(|file| same_name(file, &heart)) || !root.join(&heart).exists(),
        "La copia no llevaría el mundo, porque su carpeta se llama «{}». Cámbiale el nombre.",
        plan.world
    );
    let total = weigh(root, &files);
    // Con el disco lleno, quien está jugando se queda sin guardar.
    check_room(dest, total).context("No se pudo hacer la copia")?;
    std::fs::create_dir_all(dest)?;
    // Dos copias en el mismo segundo no se pisan.
    let named = |late| format!("{}_{}_{version}.zip", (now + TimeDelta::seconds(late)).format(DATE), reason.word());
    let name = (0..).map(named).find(|name| !dest.join(name).exists()).unwrap_or_default();
    let of_world = of_worlds(&files, plan.world);
    let vital = |file: &str| of_world(file) && excluded(file, plan.vital);
    let (done, missed) = (Cell::new(0), RefCell::new(broken));
    let on = |more: u64| {
        done.set(done.get() + more);
        progress(done.get(), total)
    };
    let fill = |zip: &mut Zip| {
        let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
        let mut left = zip.take_all(root, files.iter(), &on)?;
        for turn in 0..TRIES {
            if left.is_empty() || turn >= BRIEF && !left.iter().any(|(file, e)| vital(file) && !gone(e)) {
                break;
            }
            std::thread::sleep(PAUSE);
            left = zip.take_all(root, left.into_iter().map(|(file, _)| file), &on)?;
        }
        for (file, e) in left {
            // Los temporales se borran mientras se copia, y hay complementos que hacen y
            // deshacen mundos enteros. Eso no es un fallo.
            if gone(&e) && !same_name(file, &heart) && !unplugged(root, file) {
                continue;
            }
            if vital(file) {
                return Err(e).with_context(|| format!("No se pudo leer {file}, que es parte del mundo"));
            }
            missed.borrow_mut().push(file.clone());
        }
        Ok(())
    };
    Zip::write(&dest.join(&name), fill).context("No se pudo hacer la copia")?;
    Ok(Made { file: name, missed: missed.into_inner() })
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
    /// Lo de antes no se borra al terminar.
    keep: bool,
}

const TRASH: &str = "sobra";

impl Steps {
    fn of(root: &Path, keep: bool) -> Steps {
        let side = |name: &str| root.with_added_extension(name);
        let old = side(if keep { "antes" } else { "cambiado" });
        Steps { root: root.into(), fresh: side("restaurando"), leaving: side("saliendo"), old, keep }
    }

    fn both(root: &Path) -> [Steps; 2] {
        [false, true].map(|keep| Steps::of(root, keep))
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
    ///
    /// Si hay que guardarlo, dice en qué carpeta quedó.
    fn finish(&self) -> Option<PathBuf> {
        let _ = discard(&self.fresh);
        if self.keep {
            let mut names = (0..).map(|late| Local::now().naive_local() + TimeDelta::seconds(late));
            let aside =
                names.find_map(|at| Some(self.root.with_file_name(format!("antes-{}", at.format(DATE)))).filter(|p| !p.exists()));
            return aside.filter(|aside| self.old.exists() && relocate(&self.old, aside).is_ok());
        }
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
        None
    }
}

/// Termina o deshace una restauración que se cortó, aunque fuera por un corte de
/// luz. Dice si el servidor acabó con lo de la copia.
pub fn recover(root: &Path) -> Result<bool> {
    let all = Steps::both(root);
    let half = all.iter().find(|at| at.old.exists() && at.fresh.exists());
    match half {
        Some(at) => at.enter()?,
        None if all[0].leaving.exists() => all[0].come_back()?,
        None => {}
    }
    let half = half.is_some();
    all.iter().for_each(|at| _ = at.finish());
    Ok(half)
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Restored {
    /// Donde quedó lo de antes, si se pidió guardarlo.
    pub aside: Option<PathBuf>,
    /// Los que llevan un nombre que Windows no admite, y se quedaron fuera.
    pub odd: Vec<String>,
}

/// Cambia el contenido del servidor por el de la copia. Lo que diga `stays` se
/// queda como está. Si algo falla, se vuelve al estado anterior.
///
/// Con `keep`, lo de antes no se borra. `settle` va con lo de la copia ya puesto, y
/// si falla también se vuelve atrás.
pub fn restore(archive: &Path, root: &Path, stays: &[String], keep: bool, settle: &dyn Fn() -> Result<()>) -> Result<Restored> {
    recover(root)?;
    for at in Steps::both(root) {
        ensure!(!at.old.exists(), "Otro programa está usando {}. Ciérralo y prueba otra vez.", at.old.display());
    }
    let at = Steps::of(root, keep);
    // Lo que quedara de otra vez se mezclaría con lo de esta.
    discard(&at.fresh)?;
    let mut zip = ZipArchive::new(BufReader::new(File::open(archive)?)).context("La copia está dañada")?;
    check_room(root, zip.decompressed_size().map_or(0, |size| size as u64)).context("No se pudo restaurar la copia")?;
    let stays = |name: &str| excluded(name, stays);
    let odd = match unpack(&mut zip, &at.fresh, &stays) {
        Ok(odd) => odd,
        Err(e) => {
            let _ = discard(&at.fresh);
            return Err(e).context("La copia está dañada. Tu mundo actual no se tocó.");
        }
    };

    std::fs::create_dir_all(&at.leaving)?;
    let out = move_all(root, &at.leaving, "", &stays).and_then(|()| relocate(&at.leaving, &at.old));
    if let Err(e) = out.and_then(|()| at.enter()).and_then(|()| settle()) {
        at.undo(&stays)
            .context("No se pudo restaurar ni volver atrás. No falta nada: se intenta otra vez al encender el servidor.")?;
        return Err(e.context("No se pudo restaurar. Todo quedó como estaba."));
    }
    Ok(Restored { aside: at.finish(), odd })
}

/// Saca la copia a una carpeta, menos lo que diga `stays`: las de antes llevaban
/// también quién puede entrar. Devuelve los que no se pueden poner en Windows.
///
/// Lo de antes se borra al terminar, así que cada archivo tiene que estar ya en el
/// disco: con un corte de luz se perderían los dos.
fn unpack(zip: &mut ZipArchive<BufReader<File>>, to: &Path, stays: &dyn Fn(&str) -> bool) -> Result<Vec<String>> {
    std::fs::create_dir_all(to)?;
    let (mut odd, mut made) = (vec![], HashSet::new());
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name()?.to_string();
        if entry.is_dir() || stays(&name) {
            continue;
        }
        let Some(path) = inside(&name).map(|path| to.join(path)) else {
            odd.push(name);
            continue;
        };
        if let Some(dir) = path.parent()
            && made.insert(dir.to_path_buf())
        {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = File::create(&path)?;
        let (size, done) = (entry.size(), io::copy(&mut entry, &mut out)?);
        ensure!(done == size, "A {name} le falta una parte.");
        out.sync_all()?;
    }
    Ok(odd)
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
    let entries = match std::fs::read_dir(dir) {
        // Una que Windows no deja abrir sí se deja mover, y entera no pierde nada.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(false),
        entries => entries?,
    };
    for entry in entries {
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

    fn read(root: &Path, file: &str) -> Option<String> {
        std::fs::read_to_string(root.join(file)).ok()
    }

    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 21).unwrap().and_hms_opt(21, 46, 5).unwrap()
    }

    /// Una copia de un servidor con el mundo en `world`.
    fn copy(root: &Path, dest: &Path, exclude: &[String]) -> Result<Made> {
        let vital = ["**/*.mca", "**/*.mcc", "**/*.dat"].map(String::from);
        let plan = Plan { world: "world", exclude, vital: &vital };
        create(root, dest, &plan, now(), Reason::Manual, "1.21.11", &|_, _| Ok(()))
    }

    /// Vuelve a la última.
    fn back(dest: &Path, root: &Path, stays: &[String]) -> Result<Restored> {
        restore(&dest.join(&list(dest)[0].file), root, stays, false, &|| Ok(()))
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
        copy(&root, &dest, &exclude).unwrap();

        let all = list(&dest);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].file, "2026-12-21_21-46-05_manual_1.21.11.zip");
        assert_eq!((all[0].at, all[0].reason, all[0].version.as_str()), (now(), Reason::Manual, "1.21.11"));

        write(&root, "world/level.dat", "mundo roto");
        write(&root, "world/nuevo.dat", "sobra");
        write(&root, "plugins/raro.jar", "sobra");
        std::fs::remove_file(root.join("ops.json")).unwrap();
        back(&dest, &root, &exclude).unwrap();
        let read = |f: &str| read(&root, f);
        assert_eq!(read("world/level.dat").as_deref(), Some("mundo bueno"));
        assert_eq!(read("world/región/r.0.0.mca").map(|t| t.len()), Some(25_000));
        assert_eq!(read("ops.json").as_deref(), Some("[]"));
        assert_eq!((read("world/nuevo.dat"), read("plugins/raro.jar")), (None, None));
        assert_eq!((read("server.jar").as_deref(), read("logs/latest.log").as_deref()), (Some("jar"), Some("log")));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "no deja carpetas a medias");

        // Con la copia dañada no se toca nada.
        let raw = std::fs::read(dest.join(&all[0].file)).unwrap();
        std::fs::write(dest.join(&all[0].file), &raw[..raw.len() / 2]).unwrap();
        assert!(back(&dest, &root, &exclude).is_err());
        assert_eq!(read("world/level.dat").as_deref(), Some("mundo bueno"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn una_copia_vieja_no_devuelve_permisos_ni_nombres_imposibles() {
        let dir = temp("copia-vieja");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "hoy");
        write(&root, "ops.json", "nadie");
        write(&root, "banned-players.json", "Luis");
        // Las de antes llevaban también quién puede entrar.
        let name = "2026-12-01_10-00-00_manual_1.21.11.zip";
        let old = [
            ("world/level.dat", "ayer"),
            ("ops.json", "Luis"),
            ("banned-players.json", "nadie"),
            ("world/datapacks/x/aux.lua", "hecho en otro sistema"),
        ];
        std::fs::create_dir_all(&dest).unwrap();
        Zip::write(&dest.join(name), |zip| old.iter().try_for_each(|(file, text)| zip.bytes(file, text.as_bytes()))).unwrap();
        let stays = ["ops.json", "banned-players.json"].map(String::from);
        let done = back(&dest, &root, &stays).unwrap();
        assert_eq!(done, Restored { aside: None, odd: vec!["world/datapacks/x/aux.lua".into()] });
        let all = ["world/level.dat", "ops.json", "banned-players.json"].map(|f| read(&root, f).unwrap());
        assert_eq!(all, ["ayer", "nadie", "Luis"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lo_de_antes_se_puede_dejar_aparte_y_un_mal_final_se_deshace() {
        let dir = temp("aparte");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "ayer");
        copy(&root, &dest, &[]).unwrap();
        write(&root, "world/level.dat", "hoy");
        let archive = dest.join(&list(&dest)[0].file);
        let error = restore(&archive, &root, &[], false, &|| anyhow::bail!("No se pudo apuntar.")).unwrap_err();
        assert_eq!(crate::explain(&error), "No se pudo restaurar. Todo quedó como estaba. No se pudo apuntar.");
        assert_eq!(read(&root, "world/level.dat").as_deref(), Some("hoy"));

        let aside = restore(&archive, &root, &[], true, &|| Ok(())).unwrap().aside.unwrap();
        assert_eq!(read(&root, "world/level.dat").as_deref(), Some("ayer"));
        assert_eq!(read(&aside, "world/level.dat").as_deref(), Some("hoy"));
        assert!(aside.file_name().unwrap().to_string_lossy().starts_with("antes-"), "{aside:?}");
        // Nadie la borra después.
        back(&dest, &root, &[]).unwrap();
        assert!(aside.is_dir() && std::fs::read_dir(&dir).unwrap().count() == 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Al cambiar de modpack cambia la configuración, y el mundo ya está guardado.
    #[test]
    fn se_sabe_si_cambio_un_mundo_o_solo_la_configuracion() {
        let dir = temp("huella");
        let print = || print(&dir, &["mods".into()], "world").unwrap().unwrap();
        // El segundo es de un complemento, y al tercero le falta el archivo principal.
        for file in ["world/level.dat", "minas/level.dat", "world_nether/DIM-1/r.0.0.mca", "config/a.toml", "mods/a.jar"] {
            write(&dir, file, "1");
        }
        let first = print();
        write(&dir, "mods/a.jar", "otro mod");
        assert_eq!(print(), first);
        write(&dir, "config/a.toml", "otra configuración");
        let second = print();
        assert!(second.all != first.all && second.worlds == first.worlds);
        for file in ["world/r.0.0.mca", "minas/r.0.0.mca", "world_nether/DIM-1/r.0.0.mca"] {
            let before = print();
            write(&dir, file, "más bloques");
            assert!(print().worlds != before.worlds, "{file}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sin_su_mundo_no_hay_copia() {
        let dir = temp("sin-mundo");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "mundo");
        write(&root, "config/a.toml", "x");
        let error = copy(&root, &dest, &["world".into()]).unwrap_err();
        assert!(error.to_string().contains("no llevaría el mundo"), "{error}");
        assert!(list(&dest).is_empty());
        // Uno que todavía no tiene mundo sí se puede guardar.
        std::fs::remove_dir_all(root.join("world")).unwrap();
        copy(&root, &dest, &[]).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows no deja leer lo que otro programa bloqueó.
    #[cfg(windows)]
    #[test]
    fn un_archivo_ajeno_no_impide_la_copia_y_uno_del_mundo_si() {
        let dir = temp("bloqueados");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        for file in ["plugins/x.mv.db", "world/data/idle.lock", "world/region/r.0.0.mca", "world/level.dat"] {
            write(&root, file, "algo");
        }
        let hold = |file: &str| {
            let held = File::options().read(true).write(true).open(root.join(file)).unwrap();
            held.lock().unwrap();
            held
        };
        let others = ["plugins/x.mv.db", "world/data/idle.lock"].map(hold);
        // El antivirus lo suelta enseguida.
        let brief = hold("world/region/r.0.0.mca");
        let waiting = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            drop(brief);
        });
        assert_eq!(copy(&root, &dest, &[]).unwrap().missed, ["plugins/x.mv.db", "world/data/idle.lock"]);
        waiting.join().unwrap();
        let mut zip = ZipArchive::new(File::open(dest.join(&list(&dest)[0].file)).unwrap()).unwrap();
        let mut names: Vec<String> = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["world/level.dat", "world/region/r.0.0.mca"], "sin restos de los que no se leyeron");
        let mut text = String::new();
        zip.by_name("world/region/r.0.0.mca").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "algo");

        // Un trozo muy grande va en su propio archivo, y un complemento puede tener
        // más mundos.
        for file in ["world/region/c.1.1.mcc", "arena/level.dat", "arena/region/r.0.0.mca"] {
            write(&root, file, "algo");
        }
        let mut held = Vec::from(["arena/region/r.0.0.mca", "world/region/c.1.1.mcc"].map(hold));
        for file in ["arena/region/r.0.0.mca", "world/region/c.1.1.mcc"] {
            let error = format!("{:#}", copy(&root, &dest, &[]).unwrap_err());
            assert!(error.contains(&format!("{file}, que es parte del mundo")), "{error}");
            held.remove(0);
        }
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 1, "no deja una copia a medias");
        drop(others);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    fn link(at: &Path, to: &Path) {
        let mut link = std::process::Command::new("cmd");
        assert!(link.args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success());
    }

    /// Con el disco desconectado, su carpeta sigue ahí y no lleva a ninguna parte.
    #[cfg(windows)]
    fn unplug(at: &Path) {
        let _ = std::fs::remove_dir(at);
        let nowhere = at.with_extension("ninguna");
        std::fs::create_dir_all(&nowhere).unwrap();
        link(at, &nowhere);
        std::fs::remove_dir(&nowhere).unwrap();
    }

    /// Un enlace roto no siempre se deja borrar.
    #[cfg(windows)]
    fn unlink(at: &Path) {
        std::fs::create_dir_all(at.with_extension("ninguna")).unwrap();
        std::fs::remove_dir(at).unwrap();
        std::fs::remove_dir(at.with_extension("ninguna")).unwrap();
    }

    /// Una copia sin el mundo parecería buena hasta el día que hiciera falta.
    #[cfg(windows)]
    #[test]
    fn sin_el_disco_del_mundo_no_hay_copia() {
        let dir = temp("sin-disco");
        let (root, dest, far) = (dir.join("servidor"), dir.join("copias"), dir.join("otro-disco"));
        for file in ["level.dat", "region/r.0.0.mca", "region/r.1.0.mca"] {
            write(&far, file, "trozo");
        }
        write(&root, "a.txt", "algo");
        link(&root.join("world"), &far);
        let vital = ["**/*.mca", "**/*.dat"].map(String::from);
        let plan = Plan { world: "world", exclude: &[], vital: &vital };
        let first = Cell::new(true);
        let halfway = |_: u64, _: u64| {
            if first.replace(false) {
                unplug(&root.join("world"));
            }
            Ok(())
        };
        let error = format!("{:#}", create(&root, &dest, &plan, now(), Reason::Manual, "26.3", &halfway).unwrap_err());
        assert!(error.contains("world/level.dat, que es parte del mundo"), "{error}");
        let error = copy(&root, &dest, &[]).unwrap_err().to_string();
        assert!(error.contains("No se puede entrar en «world»"), "{error}");
        assert!(print(&root, &[], "world").is_err() && list(&dest).is_empty());

        // De lo que no es del mundo basta con saberlo.
        unlink(&root.join("world"));
        link(&root.join("world"), &far);
        unplug(&root.join("mapas"));
        assert_eq!(copy(&root, &dest, &[]).unwrap().missed, ["mapas"]);
        unlink(&root.join("mapas"));
        std::fs::remove_dir(root.join("world")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Una carpeta que Windows no deja ni abrir.
    #[cfg(windows)]
    #[test]
    fn lo_que_no_se_deja_abrir_queda_aparte_entero() {
        let dir = temp("cerrada");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        write(&root, "world/level.dat", "ayer");
        write(&root, "plugins/cerrada/datos.txt", "de alguien");
        let rights = |at: &Path, args: &[&str]| {
            assert!(std::process::Command::new("icacls").arg(at).args(args).output().unwrap().status.success());
        };
        rights(&root.join("plugins/cerrada"), &["/deny", "*S-1-1-0:(RD)"]);
        if std::fs::read_dir(root.join("plugins/cerrada")).is_ok() {
            // Un administrador la abre igual desde Git Bash, que le pone el permiso de
            // hacer copias de seguridad.
            rights(&root.join("plugins/cerrada"), &["/remove:d", "*S-1-1-0"]);
            return std::fs::remove_dir_all(&dir).unwrap();
        }
        assert_eq!(copy(&root, &dest, &[]).unwrap().missed, ["plugins/cerrada"]);
        write(&root, "world/level.dat", "hoy");
        let aside = restore(&dest.join(&list(&dest)[0].file), &root, &[], true, &|| Ok(())).unwrap().aside.unwrap();
        rights(&aside.join("plugins/cerrada"), &["/remove:d", "*S-1-1-0"]);
        assert_eq!(read(&aside, "plugins/cerrada/datos.txt").as_deref(), Some("de alguien"));
        assert_eq!(
            (read(&aside, "world/level.dat").as_deref(), read(&root, "world/level.dat").as_deref()),
            (Some("hoy"), Some("ayer"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Hay quien tiene el mundo en otro disco, con un enlace en su sitio.
    #[cfg(windows)]
    #[test]
    fn el_mundo_que_esta_en_otro_disco_tambien_se_guarda() {
        let dir = temp("enlace");
        let (root, dest, far) = (dir.join("servidor"), dir.join("copias"), dir.join("otro-disco"));
        write(&far, "level.dat", "ayer");
        write(&far, "region/r.0.0.mca", "trozo");
        write(&root, "server.properties", "level-name=world");
        link(&root.join("world"), &far);
        copy(&root, &dest, &[]).unwrap();
        write(&far, "level.dat", "hoy");
        back(&dest, &root, &[]).unwrap();
        assert_eq!(read(&root, "world/level.dat").as_deref(), Some("ayer"));
        assert_eq!(read(&root, "world/region/r.0.0.mca").as_deref(), Some("trozo"));
        assert_eq!(read(&far, "level.dat").as_deref(), Some("hoy"), "lo de fuera no se borra");
        assert!(far.join("region/r.0.0.mca").exists());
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
        copy(&root, &dest, &[]).unwrap();
        files.iter().for_each(|file| write(&root, file, "actual"));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(root.join("world/level.dat")).unwrap();
        let error = back(&dest, &root, &[]).unwrap_err();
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
        let gone: Vec<&str> = surplus(&all, 4, now()).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["1", "0"]);
        assert_eq!(surplus(&all, 0, now()).len(), 5, "siempre queda al menos una");
    }

    #[test]
    fn un_reloj_adelantado_no_echa_a_las_buenas() {
        let make = |days: i64, version: &str| {
            let at = now() - TimeDelta::days(days);
            Backup { file: format!("{days}"), at, reason: Reason::Automatic, version: version.into(), size: 1 }
        };
        // La lista llega con la del año que viene delante.
        let all: Vec<Backup> = [-365, 0, 1, 2, 3].map(|days| make(days, "1.21.11")).into();
        let gone: Vec<&str> = surplus(&all, 3, now()).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["3", "-365"]);
        // La última de cada versión es la única forma de volver a ella.
        let all: Vec<Backup> = [(0, "26.3"), (1, "26.3"), (8, "1.21.11"), (9, "1.21.11")].map(|(d, v)| make(d, v)).into();
        let gone: Vec<&str> = surplus(&all, 1, now()).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["1", "9"]);
    }

    #[test]
    fn tras_muchas_pruebas_queda_como_estaba_antes_de_empezar() {
        let make = |days: i64, minute: u32| {
            let at = (now() - TimeDelta::days(days)).date().and_hms_opt(10, minute, 0).unwrap();
            Backup { file: format!("{days}-{minute}"), at, reason: Reason::Safety, version: "1.21.11".into(), size: 1 }
        };
        let all: Vec<Backup> =
            [(0, 5), (0, 4), (0, 3), (0, 2), (0, 1), (3, 2), (3, 1), (9, 1)].map(|(days, minute)| make(days, minute)).into();
        let gone: Vec<&str> = surplus(&all, 1, now()).iter().map(|b| b.file.as_str()).collect();
        assert_eq!(gone, ["0-2", "3-2", "9-1"]);
    }

    #[test]
    fn los_mods_y_los_candados_se_quedan_en_su_sitio() {
        let dir = temp("patrones");
        let (root, dest) = (dir.join("servidor"), dir.join("copias"));
        let exclude: Vec<String> = ["libraries", "*.jar", "mods/*.jar", "**/session.lock"].map(String::from).into();
        write(&root, "mods/tacz.jar", "mod");
        write(&root, "mods/notas/leeme.txt", "bueno");
        write(&root, "config/mod/dentro.jar", "bueno");
        write(&root, "libraries/a/b.jar", "librería");
        write(&root, "forge-1.20.1.jar", "jar");
        write(&root, "mundo/session.lock", "x");
        write(&root, "mundos/isla/session.lock", "x");
        copy(&root, &dest, &exclude).unwrap();
        assert_eq!(contents(&root, &exclude).unwrap(), ["config/mod/dentro.jar", "mods/notas/leeme.txt"]);

        write(&root, "mods/notas/leeme.txt", "roto");
        write(&root, "mods/nuevo.jar", "otro mod");
        write(&root, "mods/suelto.toml", "sobra");
        back(&dest, &root, &exclude).unwrap();
        let read = |f: &str| read(&root, f);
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
