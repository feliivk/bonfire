//! Shortcuts: the desktop ones, which turn on a server, and the one that opens bonfire when the PC
//! starts.

use crate::art::{self, Flame, Icon};
use crate::engine::Engine;
use crate::files::{self, slug};
use anyhow::{Context, Result};
use i18n::t;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// With this word it opens hidden, next to the clock.
pub const HIDDEN: &str = "--escondido";

/// What bonfire can be asked for when opening it.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// Show a server.
    Open(String),
    /// Show it and turn it on.
    Start(String),
}

const OPEN: &str = "--abrir";
const START: &str = "--encender";

impl Order {
    /// Reads the command from the words the program was opened with.
    pub fn read(args: impl IntoIterator<Item = String>) -> Option<Order> {
        let mut args = args.into_iter();
        while let Some(word) = args.next() {
            let make = match word.as_str() {
                OPEN => Order::Open,
                START => Order::Start,
                _ => continue,
            };
            // Server folders only carry this.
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

/// A readable file name: only what Windows does not accept is changed.
pub fn file_name(name: &str) -> String {
    let text: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.trim_end_matches('.').trim();
    if text.is_empty() || slug(text) == "servidor" { t!("Server").into() } else { text.into() }
}

impl Engine {
    /// Puts on the desktop a shortcut that turns on the server. `program` is this same program.
    /// Returns where it ended up.
    pub fn shortcut(&self, id: &str, program: &Path) -> Result<PathBuf> {
        let folder = self.0.places.desktop.as_ref().context(t!("Couldn't find your desktop."))?;
        let server = self.server(id)?;
        let record = server.record();
        let picture = files::read(&server.picture()).ok().flatten();
        let icon = server.dir.join("icono.ico");
        files::save(&icon, &icon_file(&record.icon, record.flame, picture.as_deref())?)?;
        let order = Order::Start(id.into()).words().join(" ");
        // There may be another with that name that is not its own: Minecraft's, for example.
        let own = |link: &PathBuf| !link.exists() || read_link(link).is_ok_and(|(_, words)| words == order);
        let name = file_name(&record.name);
        let names = std::iter::once(format!("{name}.lnk")).chain((2..100).map(|n| format!("{name} ({n}).lnk")));
        let link = names
            .map(|n| folder.join(n))
            .find(own)
            .context(t!("There are already many shortcuts with that name on your desktop."))?;
        write_link(&link, program, &order, &icon, &t!("Turns on {name} in bonfire", name = record.name))
            .context(t!("Windows didn't let the shortcut be created."))?;
        Ok(link)
    }

    fn startup_link(&self) -> Option<PathBuf> {
        Some(self.0.places.startup.as_ref()?.join("bonfire.lnk"))
    }

    /// Whether it opens when the PC starts. `None` where it cannot be chosen.
    pub fn opens_with_pc(&self) -> Option<bool> {
        Some(self.startup_link()?.is_file())
    }

    pub fn open_with_pc(&self, on: bool, program: &Path) -> Result<()> {
        let link = self.startup_link().context(t!("For now this can only be done on Windows."))?;
        if on {
            return write_link(&link, program, HIDDEN, program, t!("Opens bonfire hidden next to the clock"))
                .context(t!("Windows didn't let it open when the PC turns on."));
        }
        match std::fs::remove_file(&link) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                Err(e).with_context(|| t!("Couldn't remove it. Delete it yourself: it's in {path}", path = link.display()))
            }
            _ => Ok(()),
        }
    }

    /// If the program moved to another folder, Windows would no longer find it.
    pub fn mend_startup(&self, program: &Path) {
        let Some(link) = self.startup_link().filter(|link| link.is_file()) else { return };
        if read_link(&link).is_ok_and(|(target, _)| !target.is_file()) {
            let _ = self.open_with_pc(true, program);
        }
    }
}

/// An .ico with the server's picture at several sizes.
fn icon_file(chosen: &Icon, color: Flame, picture: Option<&[u8]>) -> Result<Vec<u8>> {
    let base = art::icon(chosen, color, picture);
    let smooth = image::imageops::FilterType::Lanczos3;
    let small = |side| image::imageops::resize(&base, side, side, smooth);
    // Pixel drawings are scaled up by whole numbers so they stay sharp.
    art::ico(&[small(16), small(32), small(48), base.clone(), art::scale(&base, 4)])
}

#[cfg(windows)]
pub(crate) use windows::Ready;
#[cfg(windows)]
pub use windows::{desktop, downloads, read_link, startup, write_link};

#[cfg(windows)]
mod windows {
    use anyhow::{Context, Result};
    use i18n::t;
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

    /// Windows asks to get ready before using its objects and to say when done.
    pub(crate) struct Ready(bool);

    impl Ready {
        pub(crate) fn new() -> Ready {
            // SAFETY: takes no pointers. If someone already set it up another way, it is also fine
            // to go on, and then there is no need to say at the end.
            Ready(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
        }
    }

    impl Drop for Ready {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: goes with the `CoInitializeEx` that succeeded on this thread.
                unsafe { CoUninitialize() }
            }
        }
    }

    /// The real desktop, even if it is in OneDrive.
    pub fn desktop() -> Option<PathBuf> {
        known(&FOLDERID_Desktop)
    }

    /// The Downloads folder, even if the user has moved it.
    pub fn downloads() -> Option<PathBuf> {
        known(&FOLDERID_Downloads)
    }

    /// This user's Startup folder.
    pub fn startup() -> Option<PathBuf> {
        known(&FOLDERID_Startup)
    }

    fn known(folder: &GUID) -> Option<PathBuf> {
        // SAFETY: Windows returns a zero-terminated text that must be freed once, and it is freed
        // after copying it.
        unsafe {
            let found = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None).ok()?;
            let path = found.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(found.0 as *const c_void));
            path
        }
    }

    pub fn write_link(link: &Path, program: &Path, args: &str, icon: &Path, about: &str) -> Result<()> {
        let _ready = Ready::new();
        let folder = program.parent().context(t!("The program is not in any folder."))?;
        let (link, program, args, icon, about, folder) =
            (wide(link), wide(program), wide(args), wide(icon), wide(about), wide(folder));
        // SAFETY: all texts are zero-terminated and live until the end.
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

    /// Which program a shortcut points to and with which words.
    pub fn read_link(link: &Path) -> Result<(PathBuf, String)> {
        let _ready = Ready::new();
        let link = wide(link);
        let (mut path, mut args) = ([0u16; 1024], [0u16; 1024]);
        // SAFETY: Windows writes at most as much as each space holds.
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

/// On Linux the folder is named according to the language, and this file says how.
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
    anyhow::bail!(t!("For now shortcuts only exist on Windows."))
}

#[cfg(not(windows))]
pub fn write_link(_: &Path, _: &Path, _: &str, _: &Path, _: &str) -> Result<()> {
    anyhow::bail!(t!("For now shortcuts only exist on Windows."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_the_commands_and_nothing_else() {
        let read = |line: &str| Order::read(line.split(' ').map(String::from));
        assert_eq!(read("--encender island-2"), Some(Order::Start("island-2".into())));
        assert_eq!(read("--tras 1234 --abrir island"), Some(Order::Open("island".into())));
        for bad in ["", "--encender", "--encender ../island", "--encender C:\\x", "island"] {
            assert_eq!(read(bad), None, "{bad}");
        }
        assert_eq!(Order::Start("island".into()).words(), ["--encender", "island"]);
    }

    #[test]
    fn the_shortcut_name_reads_well() {
        assert_eq!(file_name("Island of Ñandú"), "Island of Ñandú");
        assert_eq!(file_name("Who: plays?"), "Who plays");
        assert_eq!(file_name("???"), "Server");
    }

    #[cfg(windows)]
    #[test]
    fn the_shortcut_points_where_it_was_told() {
        let dir = crate::tree::tests::temp("shortcut");
        let program = std::env::current_exe().unwrap();
        let icon = dir.join("icono.ico");
        std::fs::write(&icon, icon_file(&Icon::Drawing("house".into()), Flame::Soul, None).unwrap()).unwrap();
        let link = dir.join("Island of Ñandú.lnk");
        write_link(&link, &program, "--encender island", &icon, "Turns on Island").unwrap();
        let (target, args) = read_link(&link).unwrap();
        // Windows may return the path with different capitalization.
        assert_eq!(target.to_string_lossy().to_lowercase(), program.to_string_lossy().to_lowercase());
        assert_eq!(args, "--encender island");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
