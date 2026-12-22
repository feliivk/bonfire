//! La carpeta de bonfire y cómo se guardan los archivos en ella.

use anyhow::{Context, Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// Lo que se añade al nombre de un archivo mientras se escribe.
pub(crate) const WRITING: &str = "parte";

#[derive(Clone, Debug)]
pub struct Dirs {
    pub root: PathBuf,
}

impl Dirs {
    /// Una carpeta a la vista, en la del usuario: Documentos suele estar en la
    /// nube, y un mundo abierto no se debe sincronizar mientras se juega.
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

    /// Los archivos de paso de Java.
    pub fn temp(&self) -> PathBuf {
        self.root.join("temporal")
    }

    pub fn templates(&self) -> PathBuf {
        self.root.join("plantillas")
    }

    pub fn profiles(&self) -> PathBuf {
        self.root.join("perfiles")
    }

    /// Los paquetes de mods para el launcher de quien juega.
    pub fn kits(&self) -> PathBuf {
        self.root.join("paquetes")
    }

    /// Las preferencias del programa, que no son de ningún servidor.
    pub fn prefs(&self) -> PathBuf {
        self.root.join("ajustes.json")
    }
}

/// Hasta la 0.1 el programa se llamaba Fogata. Si su carpeta sigue ahí y la
/// nueva no existe todavía, se le cambia el nombre y no se pierde nada.
pub fn adopt_old(root: &Path) -> Result<()> {
    let Some(old) = root.parent().map(|home| home.join("Fogata")) else { return Ok(()) };
    if root.exists() || !old.is_dir() {
        return Ok(());
    }
    let lock = old.join("fogata.lock");
    if File::options().write(true).open(&lock).is_ok_and(|f| f.try_lock().is_err()) {
        bail!("La versión anterior sigue abierta (se llamaba Fogata). Ciérrala y vuelve a abrir esta.");
    }
    let _ = std::fs::remove_file(&lock);
    std::fs::rename(&old, root)
        .with_context(|| format!("No se pudo cambiar el nombre de la carpeta {}. Cierra lo que la tenga abierta.", old.display()))
}

/// Otro programa lo tiene abierto, y suele ser cosa de un momento.
fn taken(e: &io::Error) -> bool {
    // Con una carpeta, Windows dice que no hay permiso; con un archivo, que lo
    // tiene otro, y para eso Rust no tiene nombre.
    e.kind() == io::ErrorKind::PermissionDenied || cfg!(windows) && e.raw_os_error() == Some(32)
}

/// Escribe en otro archivo y lo cambia al final: un corte de luz deja el
/// archivo viejo o el nuevo, nunca medio.
pub fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let write = || {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_added_extension("tmp");
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        // Sin esto, Windows puede apuntar el cambio de nombre antes que el texto.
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
    write().with_context(|| format!("No se pudo guardar {}", path.display()))
}

/// Le quita a un archivo la marca de solo lectura. La heredan las copias, y con
/// ella el servidor no podría guardar.
#[cfg(windows)]
#[expect(clippy::permissions_set_readonly_false, reason = "en Windows no toca los permisos de nadie")]
pub(crate) fn open_up(path: &Path) -> io::Result<()> {
    let mut rights = path.metadata()?.permissions();
    if rights.readonly() {
        rights.set_readonly(false);
        std::fs::set_permissions(path, rights)?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn open_up(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Con un corte de luz queda a medias la copia o la descarga que se estuviera
/// escribiendo. Nadie la va a terminar, y puede ocupar tanto como el mundo.
pub fn drop_halves(dir: &Path) {
    for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()) {
        if path.extension().is_some_and(|end| end == WRITING) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Cambia algo de sitio. El antivirus puede tener abierto un momento lo que se
/// acaba de copiar, así que se insiste antes de darlo por perdido.
pub fn relocate(from: &Path, to: &Path) -> Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    for _ in 0..12 {
        match std::fs::rename(from, to) {
            Err(e) if taken(&e) => std::thread::sleep(Duration::from_millis(250)),
            other => return other.with_context(|| format!("No se pudo mover {}", from.display())),
        }
    }
    bail!("Otro programa está usando {}. Ciérralo y prueba otra vez.", from.display())
}

/// Espera a que un archivo esté de verdad en el disco. Hasta entonces, un corte
/// de luz lo puede dejar con su tamaño y lleno de ceros.
pub fn flush(path: &Path) -> io::Result<()> {
    match File::options().write(true).open(path) {
        // Uno de solo lectura, o que está mirando el antivirus, no se puede esperar.
        Err(e) if taken(&e) => Ok(()),
        file => file?.sync_all(),
    }
}

/// Si dos rutas son la misma para Windows, que no distingue las mayúsculas aunque
/// lleven tilde.
pub(crate) fn same_name(one: &str, other: &str) -> bool {
    one == other || one.to_lowercase() == other.to_lowercase()
}

/// Borra una carpeta entera, si está.
pub fn discard(dir: &Path) -> Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e).with_context(|| format!("No se pudo borrar {}", dir.display())),
        _ => Ok(()),
    }
}

/// El texto de un archivo. Los que no están en UTF-8 suelen ser de cuando Minecraft
/// los escribía en Latin-1, y ahí cada byte es una letra.
pub fn text(raw: &[u8]) -> String {
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    std::str::from_utf8(raw).map_or_else(|_| raw.iter().map(|b| char::from(*b)).collect(), String::from)
}

pub fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    save(path, &serde_json::to_vec_pretty(value)?)
}

/// `None` si todavía no existe.
pub fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("No se pudo leer {}", path.display())),
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let Some(raw) = read(path)? else { return Ok(None) };
    serde_json::from_slice(&raw).map(Some).with_context(|| format!("{} está dañado", path.display()))
}

/// Un nombre que sirve de carpeta en cualquier sistema.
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

/// Los nombres que Windows se guarda para sus aparatos, también con apellido:
/// `con.txt` es la consola.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    let digit = |n: &str| matches!(n, "¹" | "²" | "³") || n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9');
    let numbered = |kind: &str| stem.strip_prefix(kind).is_some_and(digit);
    ["con", "prn", "aux", "nul", "conin$", "conout$"].contains(&stem.as_str()) || numbered("com") || numbered("lpt")
}

/// Una ruta que viene de fuera, si se queda dentro de la carpeta donde se va a
/// poner. Vale para `mods/a.jar`; no para `../a`, `C:\a` ni `/a`.
pub fn inside(relative: &str) -> Option<PathBuf> {
    let path = PathBuf::from(relative.replace('\\', "/"));
    let plain = |c: Component| match c {
        // En Windows, «a:b» escribe en otro sitio y «a.» pierde el punto.
        Component::Normal(part) => {
            let part = part.to_string_lossy();
            let odd = |c: char| c.is_control() || ":<>|?*\"".contains(c);
            !part.contains(odd) && !part.ends_with(['.', ' ']) && !reserved(&part)
        }
        _ => false,
    };
    (path.components().next().is_some() && path.components().all(plain)).then_some(path)
}

/// Una ruta de fuera que no sale de su carpeta, pero con un nombre que Windows no
/// admite, como `aux.lua`. No hay mala idea: viene de otro sistema.
pub(crate) fn odd(relative: &str) -> bool {
    let within = |path: &Path| path.components().all(|c| matches!(c, Component::Normal(_)));
    inside(relative).is_none() && within(Path::new(&relative.replace('\\', "/")))
}

/// Lo que queda libre en el disco de una carpeta, si se puede saber.
#[cfg(windows)]
pub(crate) fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: el texto termina en cero y Windows solo escribe en `free`.
    let done = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (done != 0).then_some(free)
}

#[cfg(not(windows))]
pub(crate) fn free_space(_: &Path) -> Option<u64> {
    None
}

/// Lo que se deja libre siempre: con el disco lleno, el servidor no guarda.
const MARGIN: u64 = 1 << 30;

/// Se queja antes de empezar si algo no va a caber en el disco de `dir`.
pub fn check_room(dir: &Path, needed: u64) -> Result<()> {
    let there = dir.ancestors().find(|d| d.is_dir()).unwrap_or(dir);
    let Some(free) = free_space(there) else { return Ok(()) };
    let gigas = |bytes: u64| format!("{:.1} GB", bytes as f64 / 1e9).replace('.', ",");
    ensure!(needed.saturating_add(MARGIN) <= free, "No cabe: ocupa {} y en el disco quedan {}.", gigas(needed), gigas(free));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_nombres_sirven_de_carpeta() {
        assert_eq!(slug("Survival de Ñandú"), "survival-de-nandu");
        assert_eq!(slug("  ../..\\CON: *?  "), "servidor-con");
        assert_eq!(slug("🔥🔥"), "servidor");
        assert_eq!(slug("日本"), "servidor");
        assert!(slug(&"largo ".repeat(40)).len() <= 32);
    }

    #[test]
    fn lo_de_fuera_no_sale_de_su_carpeta() {
        assert_eq!(inside("mods/a b-1.0+x.jar"), Some("mods/a b-1.0+x.jar".into()));
        assert_eq!(inside("config\\mod\\uno.toml"), Some("config/mod/uno.toml".into()));
        for bad in ["", "../a", "mods/../../a", "/etc/a", "C:\\a", "C:/a", "\\\\pc\\a", "mods/a.jar:oculto", "mods/a. ", "."] {
            assert_eq!(inside(bad), None, "{bad}");
        }
        // Windows no los deja crear, o escribe en otra parte.
        for bad in ["aux", "world/x/aux.lua", "mods/NUL", "con.tar.gz", "COM1", "lpt9.txt", "com²", "a\nb", "conin$"] {
            assert_eq!(inside(bad), None, "{bad}");
        }
        for good in ["auxiliar.lua", "consola/con-tierra.json", "com10", "com0", "com", "lpt.txt", "nulo"] {
            assert!(inside(good).is_some(), "{good}");
        }
        assert!(odd("world/x/aux.lua") && odd("a?.txt") && !odd("world/a.lua"));
        assert!(!odd("../aux.lua") && !odd("/etc/aux") && (!cfg!(windows) || !odd("C:\\aux")));
    }

    #[test]
    fn lo_que_quedo_a_medias_se_borra_y_lo_demas_no() {
        let dir = std::env::temp_dir().join(format!("bonfire-medias-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("carpeta.parte")).unwrap();
        for name in ["lunes.zip", "martes.zip.parte", "parte"] {
            std::fs::write(dir.join(name), "algo").unwrap();
        }
        drop_halves(&dir);
        drop_halves(&dir.join("no-esta"));
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["carpeta.parte", "lunes.zip", "parte"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn la_carpeta_de_antes_se_queda_con_el_nombre_nuevo() {
        let home = std::env::temp_dir().join(format!("bonfire-nombre-{}", std::process::id()));
        let (old, new) = (home.join("Fogata"), home.join("bonfire"));
        std::fs::create_dir_all(old.join("servidores/isla")).unwrap();
        let lock = File::create(old.join("fogata.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(adopt_old(&new).unwrap_err().to_string().contains("sigue abierta"));
        assert!(old.is_dir() && !new.exists());
        drop(lock);
        adopt_old(&new).unwrap();
        assert!(new.join("servidores/isla").is_dir() && !old.exists() && !new.join("fogata.lock").exists());
        // Con las dos, no se toca ninguna.
        std::fs::create_dir_all(&old).unwrap();
        adopt_old(&new).unwrap();
        assert!(old.is_dir());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
