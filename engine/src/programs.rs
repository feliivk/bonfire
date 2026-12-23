//! The Start menu programs, to open the launcher used for playing.

use anyhow::{Context, Result};
use i18n::t;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// An installed program, as it shows in the Start menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    /// Its file. Windows Store ones have none that can be opened.
    pub path: Option<PathBuf>,
    /// The name Windows opens it by. Without it, the file is opened.
    pub app: Option<String>,
}

/// The Windows Explorer, with its full path. By name it would be looked for next to bonfire first,
/// which is usually in Downloads.
#[cfg(windows)]
pub fn explorer() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut room = [0u16; 260];
    // SAFETY: Windows writes at most as much as the space measures.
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

/// Something ready to open.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl Program {
    /// As if clicked in the Start menu.
    pub(crate) fn open(&self) -> Option<Run> {
        match &self.app {
            // It is the only door that also works for Store ones.
            Some(app) => Some(Run { program: explorer(), args: vec![format!("shell:AppsFolder\\{app}")] }),
            None => self.with(vec![]),
        }
    }

    /// With these words, if it is one of those that understand them.
    pub(crate) fn with(&self, args: Vec<String>) -> Option<Run> {
        Some(Run { program: self.path.clone()?, args })
    }

    /// The names vary a little: "Prism Launcher", "PrismLauncher Nightly".
    pub(crate) fn is(&self, name: &str) -> bool {
        let plain = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
        plain(&self.name).starts_with(&plain(name))
    }
}

impl Run {
    /// Opens it and does not wait: it stays open even if bonfire closes.
    pub(crate) fn go(&self) -> Result<()> {
        let mut command = Command::new(&self.program);
        command.args(&self.args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(folder) = self.program.parent().filter(|d| d.is_dir()) {
            command.current_dir(folder);
        }
        let name = self.program.file_stem().unwrap_or(Path::new(t!("the program")).as_os_str()).to_string_lossy().into_owned();
        command.spawn().with_context(|| t!("Windows didn't let {name} open."))?;
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn programs() -> Vec<Program> {
    vec![]
}

/// Those in the Start menu, Store ones too.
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

    /// Windows lends each text, and it has to be given back once.
    fn taken(text: windows::core::Result<PWSTR>) -> Option<String> {
        let text = text.ok()?;
        // SAFETY: it comes from Windows, ends in zero and is copied before releasing it.
        unsafe {
            let copy = text.to_string().ok();
            CoTaskMemFree(Some(text.0.cast()));
            copy
        }
    }

    let _ready = Ready::new();
    let list = || -> windows::core::Result<Vec<Program>> {
        let mut out = vec![];
        // SAFETY: the objects are given by Windows and release themselves; no pointer here leaves
        // this block.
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
    fn recognizes_a_program_even_if_its_name_varies_a_little() {
        for name in ["Prism Launcher", "PrismLauncher", "prism launcher 12"] {
            assert!(program(name, None).is("Prism Launcher"), "{name}");
        }
        assert!(!program("Uninstall Prism Launcher", None).is("Prism Launcher"));
        assert!(!program("Minecraft for Windows", None).is("Minecraft Launcher"));
    }

    #[test]
    fn store_ones_are_opened_by_their_name() {
        let store = program("Minecraft Launcher", Some("A.Store_123!Minecraft")).open().unwrap();
        assert_eq!(store.args, ["shell:AppsFolder\\A.Store_123!Minecraft"]);
        assert_eq!(program("Other", None).open().unwrap().program, Path::new("C:/x/p.exe"));
    }

    /// Only looks: on any Windows there is at least one.
    #[test]
    #[cfg(windows)]
    fn the_start_menu_can_be_read() {
        let all = programs();
        assert!(!all.is_empty() && all.iter().all(|p| !p.name.is_empty()));
    }
}
