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
        self.root.join("copias").join(id)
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

/// Borra una carpeta entera, si está.
pub fn discard(dir: &Path) -> Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e).with_context(|| format!("No se pudo borrar {}", dir.display())),
        _ => Ok(()),
    }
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
    if short.is_empty() { "servidor".into() } else { short }
}

/// Copia una carpeta entera. `on` recibe los bytes de cada archivo copiado.
pub fn copy_dir(from: &Path, to: &Path, skip: &dyn Fn(&Path) -> bool, on: &dyn Fn(u64)) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from).with_context(|| format!("No se pudo leer {}", from.display()))? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if skip(&source) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            copy_dir(&source, &target, skip, on)?;
        } else {
            on(std::fs::copy(&source, &target).with_context(|| format!("No se pudo copiar {}", source.display()))?);
        }
    }
    Ok(())
}

/// Cuánto ocupa una carpeta, sin contar lo que se salta.
pub fn weigh(dir: &Path, skip: &dyn Fn(&Path) -> bool) -> u64 {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| !skip(&e.path()));
    entries
        .map(|e| match e.file_type() {
            Ok(kind) if kind.is_dir() => weigh(&e.path(), skip),
            _ => e.metadata().map_or(0, |m| m.len()),
        })
        .sum()
}

/// Una ruta que viene de fuera, si se queda dentro de la carpeta donde se va a
/// poner. Vale para `mods/a.jar`; no para `../a`, `C:\a` ni `/a`.
pub fn inside(relative: &str) -> Option<PathBuf> {
    let path = PathBuf::from(relative.replace('\\', "/"));
    let plain = |c: Component| match c {
        // En Windows, «a:b» escribe en otro sitio y «a.» pierde el punto.
        Component::Normal(part) => {
            let part = part.to_string_lossy();
            !part.contains([':', '\0', '<', '>', '|', '?', '*', '"']) && !part.ends_with(['.', ' '])
        }
        _ => false,
    };
    (path.components().next().is_some() && path.components().all(plain)).then_some(path)
}

/// Lo que queda libre en el disco de una carpeta, si se puede saber.
#[cfg(windows)]
fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: el texto termina en cero y Windows solo escribe en `free`.
    let done = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (done != 0).then_some(free)
}

#[cfg(not(windows))]
fn free_space(_: &Path) -> Option<u64> {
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
        assert_eq!(slug("  ../..\\CON: *?  "), "con");
        assert_eq!(slug("🔥🔥"), "servidor");
        assert_eq!(slug("日本"), "servidor");
        assert!(slug(&"largo ".repeat(40)).len() <= 32);
    }

    #[test]
    fn lo_de_fuera_no_sale_de_su_carpeta() {
        assert_eq!(inside("mods/a b-1.0+x.jar"), Some("mods/a b-1.0+x.jar".into()));
        assert_eq!(inside("config\\mod\\uno.toml"), Some("config/mod/uno.toml".into()));
        for bad in ["", "../a", "mods/../../a", "/etc/a", "C:\\a", "C:/a", "\\\\pc\\a", "mods/a.jar:oculto", "mods/con. ", "."] {
            assert_eq!(inside(bad), None, "{bad}");
        }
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
