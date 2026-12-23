//! Los programas del menú Inicio, para abrir el launcher con el que se juega.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Un programa instalado, como sale en el menú Inicio.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    /// Su archivo. Los de la tienda de Windows no tienen uno que se pueda abrir.
    pub path: Option<PathBuf>,
    /// Con qué nombre lo abre Windows. Sin él, se abre el archivo.
    pub app: Option<String>,
}

/// El explorador de Windows, con su ruta entera. Por el nombre se buscaría antes
/// junto a bonfire, que suele estar en Descargas.
#[cfg(windows)]
pub fn explorer() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut room = [0u16; 260];
    // SAFETY: Windows escribe como mucho lo que mide el espacio.
    let long = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW(room.as_mut_ptr(), room.len() as u32)
    };
    let windows = room.get(..long as usize).filter(|w| !w.is_empty()).map(std::ffi::OsString::from_wide);
    PathBuf::from(windows.unwrap_or_else(|| "C:\\Windows".into())).join("explorer.exe")
}

#[cfg(not(windows))]
pub fn explorer() -> PathBuf {
    "explorer.exe".into()
}

/// Algo listo para abrir.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl Program {
    /// Como si se pulsara en el menú Inicio.
    pub(crate) fn open(&self) -> Option<Run> {
        match &self.app {
            // Es la única puerta que sirve también para los de la tienda.
            Some(app) => Some(Run { program: explorer(), args: vec![format!("shell:AppsFolder\\{app}")] }),
            None => self.with(vec![]),
        }
    }

    /// Con estas palabras, si es de los que las entienden.
    pub(crate) fn with(&self, args: Vec<String>) -> Option<Run> {
        Some(Run { program: self.path.clone()?, args })
    }

    /// Los nombres cambian un poco: «Prism Launcher», «PrismLauncher Nightly».
    pub(crate) fn is(&self, name: &str) -> bool {
        let plain = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
        plain(&self.name).starts_with(&plain(name))
    }
}

impl Run {
    /// Lo abre y no espera: sigue abierto aunque se cierre bonfire.
    pub(crate) fn go(&self) -> Result<()> {
        let mut command = Command::new(&self.program);
        command.args(&self.args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(folder) = self.program.parent().filter(|d| d.is_dir()) {
            command.current_dir(folder);
        }
        let name = self.program.file_stem().unwrap_or(Path::new("el programa").as_os_str()).to_string_lossy().into_owned();
        command.spawn().with_context(|| format!("Windows no dejó abrir {name}."))?;
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn programs() -> Vec<Program> {
    vec![]
}

/// Los que hay en el menú Inicio, también los de la tienda.
#[cfg(windows)]
pub fn programs() -> Vec<Program> {
    use crate::shortcut::Ready;
    use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT, SHGetKnownFolderItem,
        SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    use windows::core::{Interface, PWSTR};

    /// Windows presta cada texto, y hay que devolvérselo una vez.
    fn taken(text: windows::core::Result<PWSTR>) -> Option<String> {
        let text = text.ok()?;
        // SAFETY: viene de Windows, termina en cero y se copia antes de soltarlo.
        unsafe {
            let copy = text.to_string().ok();
            CoTaskMemFree(Some(text.0.cast()));
            copy
        }
    }

    let _ready = Ready::new();
    let list = || -> windows::core::Result<Vec<Program>> {
        let mut out = vec![];
        // SAFETY: los objetos los da Windows y se sueltan solos; ningún puntero
        // de aquí sale de este bloque.
        unsafe {
            let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let all: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut one = [None];
                all.Next(&mut one, None)?;
                let Some(item) = one[0].take() else { break };
                let (name, app) =
                    (taken(item.GetDisplayName(SIGDN_NORMALDISPLAY)), taken(item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)));
                let target = item.cast::<IShellItem2>().ok().and_then(|i| taken(i.GetString(&PKEY_Link_TargetParsingPath)));
                if let (Some(name), Some(app)) = (name, app) {
                    out.push(Program { name, path: target.map(PathBuf::from).filter(|p| p.is_file()), app: Some(app) });
                }
            }
        }
        Ok(out)
    };
    list().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(name: &str, app: Option<&str>) -> Program {
        Program { name: name.into(), path: Some("C:/x/p.exe".into()), app: app.map(String::from) }
    }

    #[test]
    fn reconoce_un_programa_aunque_cambie_un_poco_su_nombre() {
        for name in ["Prism Launcher", "PrismLauncher", "prism launcher 12"] {
            assert!(program(name, None).is("Prism Launcher"), "{name}");
        }
        assert!(!program("Desinstalar Prism Launcher", None).is("Prism Launcher"));
        assert!(!program("Minecraft for Windows", None).is("Minecraft Launcher"));
    }

    #[test]
    fn los_de_la_tienda_se_abren_por_su_nombre() {
        let store = program("Minecraft Launcher", Some("Una.Tienda_123!Minecraft")).open().unwrap();
        assert_eq!(store.args, ["shell:AppsFolder\\Una.Tienda_123!Minecraft"]);
        assert_eq!(program("Otro", None).open().unwrap().program, Path::new("C:/x/p.exe"));
    }

    /// Solo mira: en cualquier Windows hay alguno.
    #[test]
    #[cfg(windows)]
    fn el_menu_inicio_se_puede_leer() {
        let all = programs();
        assert!(!all.is_empty() && all.iter().all(|p| !p.name.is_empty()));
    }
}
