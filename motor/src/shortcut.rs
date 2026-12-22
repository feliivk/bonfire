//! Accesos directos: los del escritorio, que encienden un servidor, y el que
//! abre bonfire al encender el PC.

use crate::art::{self, Flame, Icon};
use crate::engine::Engine;
use crate::files::{self, slug};
use anyhow::{Context, Result};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Con esta palabra se abre escondido, junto al reloj.
pub const HIDDEN: &str = "--escondido";

/// Lo que se le puede pedir a bonfire al abrirlo.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// Enseñar un servidor.
    Open(String),
    /// Enseñarlo y encenderlo.
    Start(String),
}

const OPEN: &str = "--abrir";
const START: &str = "--encender";

impl Order {
    /// Lee la orden de las palabras con las que se abrió el programa.
    pub fn read(args: impl IntoIterator<Item = String>) -> Option<Order> {
        let mut args = args.into_iter();
        while let Some(word) = args.next() {
            let make = match word.as_str() {
                OPEN => Order::Open,
                START => Order::Start,
                _ => continue,
            };
            // Las carpetas de los servidores solo llevan esto.
            let id = args.next().filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))?;
            return Some(make(id));
        }
        None
    }

    pub fn words(&self) -> [&str; 2] {
        match self {
            Order::Open(id) => [OPEN, id],
            Order::Start(id) => [START, id],
        }
    }
}

/// Un nombre de archivo legible: solo se cambia lo que Windows no admite.
pub fn file_name(name: &str) -> String {
    let text: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.trim_end_matches('.').trim();
    if text.is_empty() || slug(text) == "servidor" { "Servidor".into() } else { text.into() }
}

impl Engine {
    /// Pone en el escritorio un acceso que enciende el servidor. `program` es
    /// este mismo programa. Devuelve dónde quedó.
    pub fn shortcut(&self, id: &str, program: &Path) -> Result<PathBuf> {
        self.shortcut_in(id, program, &desktop().context("No se encontró tu escritorio.")?)
    }

    #[doc(hidden)]
    pub fn shortcut_in(&self, id: &str, program: &Path, folder: &Path) -> Result<PathBuf> {
        let server = self.server(id)?;
        let record = server.record();
        let picture = files::read(&server.picture()).ok().flatten();
        let icon = server.dir.join("icono.ico");
        files::save(&icon, &icon_file(&record.icon, record.flame, picture.as_deref())?)?;
        let order = Order::Start(id.into()).words().join(" ");
        // Puede haber otro con ese nombre que no sea suyo: el de Minecraft, por ejemplo.
        let own = |link: &PathBuf| !link.exists() || read_link(link).is_ok_and(|(_, words)| words == order);
        let name = file_name(&record.name);
        let names = std::iter::once(format!("{name}.lnk")).chain((2..100).map(|n| format!("{name} ({n}).lnk")));
        let link = names.map(|n| folder.join(n)).find(own).context("Ya hay muchos accesos con ese nombre en tu escritorio.")?;
        write_link(&link, program, &order, &icon, &format!("Enciende {} en bonfire", record.name))
            .context("Windows no dejó crear el acceso directo.")?;
        Ok(link)
    }

    fn startup_link(&self) -> Option<PathBuf> {
        Some(self.0.places.startup.as_ref()?.join("bonfire.lnk"))
    }

    /// Si se abre al encender el PC. `None` donde no se puede elegir.
    pub fn opens_with_pc(&self) -> Option<bool> {
        Some(self.startup_link()?.is_file())
    }

    pub fn open_with_pc(&self, on: bool, program: &Path) -> Result<()> {
        let link = self.startup_link().context("Esto todavía solo se puede en Windows.")?;
        if on {
            return write_link(&link, program, HIDDEN, program, "Abre bonfire escondido junto al reloj")
                .context("Windows no dejó que se abra al encender el PC.");
        }
        match std::fs::remove_file(&link) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                Err(e).with_context(|| format!("No se pudo quitar. Bórralo tú: está en {}", link.display()))
            }
            _ => Ok(()),
        }
    }

    /// Si el programa cambió de carpeta, Windows ya no lo encontraría.
    pub fn mend_startup(&self, program: &Path) {
        let Some(link) = self.startup_link().filter(|link| link.is_file()) else { return };
        if read_link(&link).is_ok_and(|(target, _)| !target.is_file()) {
            let _ = self.open_with_pc(true, program);
        }
    }
}

/// Un .ico con el dibujo del servidor a varios tamaños.
fn icon_file(chosen: &Icon, color: Flame, picture: Option<&[u8]>) -> Result<Vec<u8>> {
    let base = art::icon(chosen, color, picture);
    let smooth = image::imageops::FilterType::Lanczos3;
    let small = |side| image::imageops::resize(&base, side, side, smooth);
    // Los dibujos en píxeles se agrandan enteros para que sigan nítidos.
    art::ico(&[small(16), small(32), small(48), base.clone(), art::scale(&base, 4)])
}

#[cfg(windows)]
pub(crate) use windows::Ready;
#[cfg(windows)]
pub use windows::{desktop, downloads, read_link, startup, write_link};

#[cfg(windows)]
mod windows {
    use anyhow::{Context, Result};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Startup, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
    };
    use windows::core::{GUID, Interface, PCWSTR};

    fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }

    /// Windows pide prepararse antes de usar sus objetos y avisar al terminar.
    pub(crate) struct Ready(bool);

    impl Ready {
        pub(crate) fn new() -> Ready {
            // SAFETY: no recibe punteros. Si otro ya lo preparó de otra manera,
            // también se puede seguir, y entonces no hay que avisar al final.
            Ready(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
        }
    }

    impl Drop for Ready {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: va con el `CoInitializeEx` que salió bien en este hilo.
                unsafe { CoUninitialize() }
            }
        }
    }

    /// El escritorio de verdad, aunque esté en OneDrive.
    pub fn desktop() -> Option<PathBuf> {
        known(&FOLDERID_Desktop)
    }

    /// La carpeta de Descargas, aunque el usuario la haya movido.
    pub fn downloads() -> Option<PathBuf> {
        known(&FOLDERID_Downloads)
    }

    /// La carpeta Inicio de este usuario.
    pub fn startup() -> Option<PathBuf> {
        known(&FOLDERID_Startup)
    }

    fn known(folder: &GUID) -> Option<PathBuf> {
        // SAFETY: Windows devuelve un texto terminado en cero que hay que
        // liberar una vez, y se libera después de copiarlo.
        unsafe {
            let found = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None).ok()?;
            let path = found.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(found.0 as *const c_void));
            path
        }
    }

    pub fn write_link(link: &Path, program: &Path, args: &str, icon: &Path, about: &str) -> Result<()> {
        let _ready = Ready::new();
        let folder = program.parent().context("El programa no está en ninguna carpeta.")?;
        let (link, program, args, icon, about, folder) =
            (wide(link), wide(program), wide(args), wide(icon), wide(about), wide(folder));
        // SAFETY: todos los textos terminan en cero y viven hasta el final.
        unsafe {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.SetPath(PCWSTR(program.as_ptr()))?;
            shell.SetArguments(PCWSTR(args.as_ptr()))?;
            shell.SetIconLocation(PCWSTR(icon.as_ptr()), 0)?;
            shell.SetDescription(PCWSTR(about.as_ptr()))?;
            shell.SetWorkingDirectory(PCWSTR(folder.as_ptr()))?;
            shell.cast::<IPersistFile>()?.Save(PCWSTR(link.as_ptr()), true)?;
        }
        Ok(())
    }

    /// A qué programa apunta un acceso y con qué palabras.
    pub fn read_link(link: &Path) -> Result<(PathBuf, String)> {
        let _ready = Ready::new();
        let link = wide(link);
        let (mut path, mut args) = ([0u16; 1024], [0u16; 1024]);
        // SAFETY: Windows escribe como mucho lo que mide cada espacio.
        unsafe {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.cast::<IPersistFile>()?.Load(PCWSTR(link.as_ptr()), STGM_READ)?;
            shell.GetPath(&mut path, std::ptr::null_mut(), 0)?;
            shell.GetArguments(&mut args)?;
        }
        let text = |raw: &[u16]| String::from_utf16_lossy(raw.split(|c| *c == 0).next().unwrap_or_default());
        Ok((text(&path).into(), text(&args)))
    }
}

#[cfg(not(windows))]
pub fn desktop() -> Option<PathBuf> {
    std::env::home_dir().map(|h| h.join("Desktop")).filter(|d| d.is_dir())
}

/// En Linux la carpeta se llama según el idioma, y este archivo dice cómo.
#[cfg(not(windows))]
pub fn downloads() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    let told = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    let named = told.lines().find_map(|l| l.strip_prefix("XDG_DOWNLOAD_DIR=")).map(|v| v.trim_matches('"'));
    let named = named.map(|v| v.strip_prefix("$HOME/").map_or_else(|| PathBuf::from(v), |rest| home.join(rest)));
    [named, Some(home.join("Downloads"))].into_iter().flatten().find(|d| d.is_dir())
}

#[cfg(not(windows))]
pub fn startup() -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
pub fn read_link(_: &Path) -> Result<(PathBuf, String)> {
    anyhow::bail!("Los accesos directos todavía solo existen en Windows.")
}

#[cfg(not(windows))]
pub fn write_link(_: &Path, _: &Path, _: &str, _: &Path, _: &str) -> Result<()> {
    anyhow::bail!("Los accesos directos todavía solo existen en Windows.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entiende_las_ordenes_y_no_otras_cosas() {
        let read = |line: &str| Order::read(line.split(' ').map(String::from));
        assert_eq!(read("--encender isla-2"), Some(Order::Start("isla-2".into())));
        assert_eq!(read("--tras 1234 --abrir isla"), Some(Order::Open("isla".into())));
        for bad in ["", "--encender", "--encender ../isla", "--encender C:\\x", "isla"] {
            assert_eq!(read(bad), None, "{bad}");
        }
        assert_eq!(Order::Start("isla".into()).words(), ["--encender", "isla"]);
    }

    #[test]
    fn el_nombre_del_acceso_se_lee_bien() {
        assert_eq!(file_name("Isla de Ñandú"), "Isla de Ñandú");
        assert_eq!(file_name("¿Quién: juega?"), "¿Quién juega");
        assert_eq!(file_name("???"), "Servidor");
    }

    #[cfg(windows)]
    #[test]
    fn el_acceso_apunta_a_donde_se_le_dijo() {
        let dir = crate::tree::tests::temp("acceso");
        let program = std::env::current_exe().unwrap();
        let icon = dir.join("icono.ico");
        std::fs::write(&icon, icon_file(&Icon::Drawing("casa".into()), Flame::Alma, None).unwrap()).unwrap();
        let link = dir.join("Isla de Ñandú.lnk");
        write_link(&link, &program, "--encender isla", &icon, "Enciende Isla").unwrap();
        let (target, args) = read_link(&link).unwrap();
        // Windows puede devolver la ruta con otras mayúsculas.
        assert_eq!(target.to_string_lossy().to_lowercase(), program.to_string_lossy().to_lowercase());
        assert_eq!(args, "--encender isla");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
