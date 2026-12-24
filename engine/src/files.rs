//! The bonfire folder and how files are saved in it.

use anyhow::{Context, Result, bail, ensure};
use i18n::t;
use serde::{Serialize, de::DeserializeOwned};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// What is added to a file name while it is being written.
pub(crate) const WRITING: &str = "parte";

/// Where the programs of Linux keep the things of each user, and so their launchers and menu.
/// `told` is what `XDG_DATA_HOME` says.
pub(crate) fn user_data(told: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    // Empty or halfway it says nothing: <https://specifications.freedesktop.org/basedir-spec/latest/>
    let told = told.map(PathBuf::from).filter(|at| at.has_root());
    told.or_else(|| Some(home?.join(".local/share")))
}

#[derive(Clone, Debug)]
pub struct Dirs {
    pub root: PathBuf,
}

impl Dirs {
    /// A folder in plain view, in the user's: Documents is usually in the cloud, and an open world
    /// must not be synced while being played.
    pub fn usual() -> PathBuf {
        std::env::var_os("BONFIRE_CARPETA")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join("bonfire")))
            .unwrap_or_else(|| "bonfire".into())
    }

    pub fn servers(&self) -> PathBuf {
        self.root.join("servidores")
    }

    pub fn backups(&self, id: &str) -> PathBuf {
        self.all_backups().join(id)
    }

    pub fn all_backups(&self) -> PathBuf {
        self.root.join("copias")
    }

    pub fn java(&self) -> PathBuf {
        self.root.join("java")
    }

    pub fn downloads(&self) -> PathBuf {
        self.root.join("descargas")
    }

    /// Java's temporary files.
    pub fn temp(&self) -> PathBuf {
        self.root.join("temporal")
    }

    pub fn templates(&self) -> PathBuf {
        self.root.join("plantillas")
    }

    pub fn profiles(&self) -> PathBuf {
        self.root.join("perfiles")
    }

    /// The mod packs for the player's launcher.
    pub fn kits(&self) -> PathBuf {
        self.root.join("paquetes")
    }

    /// The program's preferences, which belong to no server.
    pub fn prefs(&self) -> PathBuf {
        self.root.join("ajustes.json")
    }
}

/// Up to 0.1 the program was called Fogata. If its folder is still there and the new one does not
/// exist yet, it is renamed and nothing is lost.
pub fn adopt_old(root: &Path) -> Result<()> {
    let Some(old) = root.parent().map(|home| home.join("Fogata")) else { return Ok(()) };
    if root.exists() || !old.is_dir() {
        return Ok(());
    }
    let lock = old.join("fogata.lock");
    if File::options().write(true).open(&lock).is_ok_and(|f| f.try_lock().is_err()) {
        bail!(t!("The previous version is still open (it was called Fogata). Close it and open this one again."));
    }
    let _ = std::fs::remove_file(&lock);
    std::fs::rename(&old, root)
        .with_context(|| t!("Couldn't rename the folder {path}. Close whatever has it open.", path = old.display()))
}

/// Another program has it open, and that is usually a matter of a moment.
fn taken(e: &io::Error) -> bool {
    // With a folder, Windows says there is no permission; with a file, that someone else has it,
    // and Rust has no name for that.
    e.kind() == io::ErrorKind::PermissionDenied || cfg!(windows) && e.raw_os_error() == Some(32)
}

/// Writes to another file and swaps it in at the end: a power cut leaves the old file or the new
/// one, never half of one.
pub fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let write = || {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_added_extension("tmp");
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        // Without this, Windows may record the rename before the text.
        file.sync_all()?;
        drop(file);
        let _ = open_up(path);
        for _ in 0..5 {
            match std::fs::rename(&tmp, path) {
                Err(e) if taken(&e) => std::thread::sleep(Duration::from_millis(40)),
                other => return other,
            }
        }
        std::fs::rename(&tmp, path)
    };
    write().with_context(|| t!("Couldn't save {path}", path = path.display()))
}

/// Removes the read-only mark from a file. Copies inherit it, and with it the server could not
/// save.
#[cfg(windows)]
#[expect(clippy::permissions_set_readonly_false, reason = "on Windows it does not touch anybody's permissions")]
pub(crate) fn open_up(path: &Path) -> io::Result<()> {
    let mut rights = path.metadata()?.permissions();
    if rights.readonly() {
        rights.set_readonly(false);
        std::fs::set_permissions(path, rights)?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn open_up(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = path.metadata()?.permissions().mode();
    // Only for its owner: who else can write is not up to bonfire.
    if mode & 0o200 == 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o200))?;
    }
    Ok(())
}

/// A power cut leaves half done whatever backup or download was being written. Nobody is going to
/// finish it, and it can take as much space as the world.
pub fn drop_halves(dir: &Path) {
    for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()) {
        if path.extension().is_some_and(|end| end == WRITING) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Moves something. The antivirus may hold what was just copied open for a moment, so it keeps
/// trying before giving up.
pub fn relocate(from: &Path, to: &Path) -> Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    for _ in 0..12 {
        match std::fs::rename(from, to) {
            Err(e) if taken(&e) => std::thread::sleep(Duration::from_millis(250)),
            other => return other.with_context(|| t!("Couldn't move {path}", path = from.display())),
        }
    }
    bail!(t!("Another program is using {path}. Close it and try again.", path = from.display()))
}

/// Waits for a file to really be on disk. Until then, a power cut can leave it with its size and
/// full of zeros.
pub fn flush(path: &Path) -> io::Result<()> {
    match File::options().write(true).open(path) {
        // One that is read-only, or that the antivirus is looking at, cannot be waited for.
        Err(e) if taken(&e) => Ok(()),
        file => file?.sync_all(),
    }
}

/// Whether two paths are the same to Windows, which does not tell uppercase from lowercase even in
/// accented letters.
pub(crate) fn same_name(one: &str, other: &str) -> bool {
    one == other || one.to_lowercase() == other.to_lowercase()
}

/// Deletes a whole folder, if it is there.
pub fn discard(dir: &Path) -> Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(e).with_context(|| t!("Couldn't delete {path}", path = dir.display()))
        }
        _ => Ok(()),
    }
}

/// The text of a file. Those not in UTF-8 are usually from when Minecraft wrote them in Latin-1,
/// and there each byte is a letter.
pub fn text(raw: &[u8]) -> String {
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    std::str::from_utf8(raw).map_or_else(|_| raw.iter().map(|b| char::from(*b)).collect(), String::from)
}

pub fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    save(path, &serde_json::to_vec_pretty(value)?)
}

/// `None` if it does not exist yet.
pub fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| t!("Couldn't read {path}", path = path.display())),
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let Some(raw) = read(path)? else { return Ok(None) };
    serde_json::from_slice(&raw).map(Some).with_context(|| t!("{path} is damaged", path = path.display()))
}

/// A name that works as a folder on any system.
pub fn slug(name: &str) -> String {
    let plain = |c: char| match c.to_ascii_lowercase() {
        c @ ('a'..='z' | '0'..='9') => c,
        _ => match c.to_lowercase().next().unwrap_or(' ') {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            _ => '-',
        },
    };
    let text: String = name.chars().map(plain).collect();
    let text = text.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    let short = text.chars().take(32).collect::<String>().trim_end_matches('-').to_string();
    match short.as_str() {
        "" => "servidor".into(),
        name if reserved(name) => format!("servidor-{name}"),
        _ => short,
    }
}

/// The names Windows keeps for its devices, with an extension too: `con.txt` is the console.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    let digit = |n: &str| matches!(n, "¹" | "²" | "³") || n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9');
    let numbered = |kind: &str| stem.strip_prefix(kind).is_some_and(digit);
    ["con", "prn", "aux", "nul", "conin$", "conout$"].contains(&stem.as_str()) || numbered("com") || numbered("lpt")
}

/// A path that comes from outside, if it stays inside the folder it is going to be put in. Works
/// for `mods/a.jar`; not for `../a`, `C:\a` or `/a`.
pub fn inside(relative: &str) -> Option<PathBuf> {
    checked(relative, true)
}

/// The same for what comes from a backup, a folder or a zip. Only on Windows does it have to have a
/// name Windows allows: elsewhere it is a file like any other, and it would be lost.
pub(crate) fn local(relative: &str) -> Option<PathBuf> {
    checked(relative, cfg!(windows))
}

fn checked(relative: &str, windows: bool) -> Option<PathBuf> {
    let path = PathBuf::from(relative.replace('\\', "/"));
    let plain = |c: Component| match c {
        // On Windows, "a:b" writes somewhere else and "a." loses the dot.
        Component::Normal(part) => {
            let part = part.to_string_lossy();
            let odd = |c: char| c.is_control() || windows && ":<>|?*\"".contains(c);
            !part.contains(odd) && !(windows && (part.ends_with(['.', ' ']) || reserved(&part)))
        }
        _ => false,
    };
    (path.components().next().is_some() && path.components().all(plain)).then_some(path)
}

/// A path that does not leave its folder, but with a name this system does not allow, such as
/// `aux.lua` on Windows. There is no ill intent: it comes from another system.
pub(crate) fn odd(relative: &str) -> bool {
    let within = |path: &Path| path.components().all(|c| matches!(c, Component::Normal(_)));
    local(relative).is_none() && within(Path::new(&relative.replace('\\', "/")))
}

/// What is left free on a folder's disk, if it can be known.
#[cfg(windows)]
pub(crate) fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: the text ends in zero and Windows only writes to `free`.
    let done = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (done != 0).then_some(free)
}

#[cfg(target_os = "linux")]
pub(crate) fn free_space(dir: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(dir).ok()?;
    // There is a little more, but only the administrator can use it.
    disk.f_bavail.checked_mul(disk.f_frsize)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn free_space(_: &Path) -> Option<u64> {
    None
}

/// What is always left free: with the disk full, the server does not save.
const MARGIN: u64 = 1 << 30;

/// Complains before starting if something is not going to fit on the disk of `dir`.
pub fn check_room(dir: &Path, needed: u64) -> Result<()> {
    let there = dir.ancestors().find(|d| d.is_dir()).unwrap_or(dir);
    let Some(free) = free_space(there) else { return Ok(()) };
    let gigas = |bytes: u64| format!("{:.1} GB", bytes as f64 / 1e9).replace('.', ",");
    ensure!(
        needed.saturating_add(MARGIN) <= free,
        t!("It doesn't fit: it takes {needed} and the drive has {free} left.", needed = gigas(needed), free = gigas(free))
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_data_of_the_user_where_linux_says() {
        let at = |told: Option<&str>, home: Option<&str>| {
            user_data(told.map(Into::into), home.map(Into::into)).map(|at| at.to_string_lossy().replace('\\', "/"))
        };
        let usual = Some("/home/ana/.local/share".to_string());
        assert_eq!(at(None, Some("/home/ana")), usual);
        assert_eq!(at(Some("/data/ana"), Some("/home/ana")).as_deref(), Some("/data/ana"));
        assert_eq!(at(Some("/data/ana"), None).as_deref(), Some("/data/ana"));
        // Neither of these says anything.
        assert_eq!(at(Some(""), Some("/home/ana")), usual);
        assert_eq!(at(Some("data"), Some("/home/ana")), usual);
        assert_eq!(at(None, None), None);
    }

    #[test]
    fn names_work_as_folders() {
        assert_eq!(slug("Survival de Ñandú"), "survival-de-nandu");
        assert_eq!(slug("  ../..\\CON: *?  "), "servidor-con");
        assert_eq!(slug("🔥🔥"), "servidor");
        assert_eq!(slug("日本"), "servidor");
        assert!(slug(&"long ".repeat(40)).len() <= 32);
    }

    #[test]
    fn outside_paths_do_not_leave_their_folder() {
        assert_eq!(inside("mods/a b-1.0+x.jar"), Some("mods/a b-1.0+x.jar".into()));
        assert_eq!(inside("config\\mod\\one.toml"), Some("config/mod/one.toml".into()));
        for bad in ["", "../a", "mods/../../a", "/etc/a", "C:\\a", "C:/a", "\\\\pc\\a", "mods/a.jar:hidden", "mods/a. ", "."] {
            assert_eq!(inside(bad), None, "{bad}");
        }
        // Windows does not let them be created, or writes somewhere else.
        for bad in ["aux", "world/x/aux.lua", "mods/NUL", "con.tar.gz", "COM1", "lpt9.txt", "com²", "a\nb", "conin$"] {
            assert_eq!(inside(bad), None, "{bad}");
        }
        for good in ["auxiliary.lua", "console/con-earth.json", "com10", "com0", "com", "lpt.txt", "nulled"] {
            assert!(inside(good).is_some(), "{good}");
        }
    }

    #[test]
    fn a_name_is_only_odd_where_it_cannot_be_written() {
        for name in ["world/x/aux.lua", "a?.txt", "plugins/x/10:00.yml", "ends with a dot."] {
            assert_eq!((checked(name, true), checked(name, false)), (None, Some(name.into())), "{name}");
            assert_eq!((odd(name), local(name).is_none()), (cfg!(windows), cfg!(windows)), "{name}");
        }
        assert!(odd("a\nb") && local("a\nb").is_none());
        assert!(!odd("world/a.lua") && local("world\\a.lua") == Some("world/a.lua".into()));
        for out in ["", "../aux.lua", "..\\a", "world/../../a", "/etc/aux", "\\\\pc\\a", "."] {
            assert_eq!((checked(out, false), local(out), odd(out)), (None, None, out.is_empty()), "{out}");
        }
        assert!(!cfg!(windows) || local("C:\\aux").is_none() && !odd("C:\\aux"));
    }

    #[cfg(unix)]
    #[test]
    fn opening_up_a_file_only_adds_that_its_owner_can_write() {
        use std::os::unix::fs::PermissionsExt;
        let file = std::env::temp_dir().join(format!("bonfire-rights-{}", std::process::id()));
        std::fs::write(&file, "something").unwrap();
        for (before, after) in [(0o444, 0o644), (0o500, 0o700), (0o060, 0o260), (0o600, 0o600), (0o755, 0o755)] {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(before)).unwrap();
            open_up(&file).unwrap();
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, after, "{before:o}");
        }
        std::fs::remove_file(&file).unwrap();
        assert!(open_up(&file).is_err());
    }

    #[test]
    fn what_was_left_half_done_is_deleted_and_the_rest_is_not() {
        let dir = std::env::temp_dir().join(format!("bonfire-half-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder.parte")).unwrap();
        for name in ["monday.zip", "tuesday.zip.parte", "parte"] {
            std::fs::write(dir.join(name), "something").unwrap();
        }
        drop_halves(&dir);
        drop_halves(&dir.join("not-there"));
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["folder.parte", "monday.zip", "parte"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_old_folder_takes_the_new_name() {
        let home = std::env::temp_dir().join(format!("bonfire-name-{}", std::process::id()));
        let (old, new) = (home.join("Fogata"), home.join("bonfire"));
        std::fs::create_dir_all(old.join("servidores/island")).unwrap();
        let lock = File::create(old.join("fogata.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(adopt_old(&new).unwrap_err().to_string().contains("still open"));
        assert!(old.is_dir() && !new.exists());
        drop(lock);
        adopt_old(&new).unwrap();
        assert!(new.join("servidores/island").is_dir() && !old.exists() && !new.join("fogata.lock").exists());
        // With both there, neither is touched.
        std::fs::create_dir_all(&old).unwrap();
        adopt_old(&new).unwrap();
        assert!(old.is_dir());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
