//! The programs in the menu of Windows or Linux, to open the launcher used for playing.

use anyhow::{Context, Result};
use i18n::t;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// An installed program, as it shows in the menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub name: String,
    /// Its file. Windows Store ones have none that can be opened.
    pub path: Option<PathBuf>,
    /// The name Windows opens it by. Without it, the file is opened.
    pub app: Option<String>,
    /// What always goes right after its file. Only Linux says any.
    pub before: Vec<String>,
    /// Its identifier in Flatpak, which keeps each program apart from the rest of the PC.
    pub flatpak: Option<String>,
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
    /// As if clicked in the menu.
    pub(crate) fn open(&self) -> Option<Run> {
        match &self.app {
            // It is the only door that also works for Store ones.
            Some(app) => Some(Run { program: explorer(), args: vec![format!("shell:AppsFolder\\{app}")] }),
            None => self.with(vec![]),
        }
    }

    /// With these words, if it is one of those that understand them.
    pub(crate) fn with(&self, args: Vec<String>) -> Option<Run> {
        Some(Run { program: self.path.clone()?, args: self.before.iter().cloned().chain(args).collect() })
    }

    /// Handing it a file, after these words. A Flatpak one does not see the files of the PC, except
    /// those that come between these marks.
    pub(crate) fn hand(&self, args: &[&str], file: &Path) -> Option<Run> {
        let mark = self.before.iter().any(|word| word == "--file-forwarding").then_some("@@");
        let file = file.to_string_lossy();
        self.with(args.iter().copied().chain(mark).chain([&*file]).chain(mark).map(String::from).collect())
    }

    /// Whether what is in that folder is its own. Flatpak gives each program one with its
    /// identifier, and the same launcher installed in both ways does not see the other's instances.
    pub(crate) fn lives_in(&self, folder: &Path) -> bool {
        let apart = folder.iter().skip_while(|part| *part != ".var").nth(2);
        apart.and_then(|id| id.to_str()) == self.flatpak.as_deref()
    }

    /// Tells it apart from the others, also from the same one installed in another way.
    pub(crate) fn id(&self) -> &str {
        self.app.as_ref().or(self.flatpak.as_ref()).unwrap_or(&self.name)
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
        // Otherwise, closing the terminal bonfire was opened from would close it too.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let opened = command.spawn();
        #[cfg(windows)]
        opened.with_context(|| t!("Windows didn't let {name} open."))?;
        #[cfg(not(windows))]
        {
            let mut opened = opened.with_context(|| t!("Couldn't open {program}", program = name))?;
            // Until someone asks how it ended, Linux keeps it in its list as if it were still there.
            std::thread::spawn(move || opened.wait());
        }
        Ok(())
    }
}

/// Those in the menu, Flatpak ones too.
#[cfg(not(windows))]
pub fn programs() -> Vec<Program> {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    menu::read(&menu::folders(), &std::env::split_paths(&paths).collect::<Vec<_>>())
}

/// The Linux menu: a card for each program, in several folders.
/// <https://specifications.freedesktop.org/desktop-entry-spec/latest/>
#[cfg(any(not(windows), test))]
mod menu {
    use super::Program;
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;

    /// Where the cards are. The user's go first: they replace those of the system.
    #[cfg(not(windows))]
    pub fn folders() -> Vec<PathBuf> {
        let told = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let own = told("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".local/share")));
        let shared = told("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        // Flatpak and Snap add theirs on logging in, but not on every distribution.
        let flatpak = own.iter().map(|own| own.join("flatpak/exports/share")).collect::<Vec<_>>();
        let more = ["/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"].map(PathBuf::from);
        let all = own.into_iter().chain(std::env::split_paths(&shared)).chain(flatpak).chain(more);
        all.map(|data| data.join("applications")).collect()
    }

    /// The programs with a card in those folders, looking for each one's file in `paths`.
    pub fn read(folders: &[PathBuf], paths: &[PathBuf]) -> Vec<Program> {
        let (mut out, mut seen): (Vec<Program>, _) = (vec![], HashMap::<_, Vec<Option<String>>>::new());
        for folder in folders {
            let mut cards: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
            cards.retain(|card| card.extension().is_some_and(|e| e == "desktop"));
            cards.sort();
            for card in cards {
                // The first one with that name counts, even if what it says is that there is none.
                // Behind a program, only the same one installed in another way is a different one.
                let name = card.file_name().map(ToOwned::to_owned);
                let first = !seen.contains_key(&name);
                let ways = seen.entry(name).or_default();
                let one = std::fs::read_to_string(card).ok().and_then(|text| program(&text, paths));
                if let Some(one) = one.filter(|one| first || !ways.is_empty() && !ways.contains(&one.flatpak)) {
                    ways.push(one.flatpak.clone());
                    out.push(one);
                }
            }
        }
        // In the window, two that are called the same could not be told apart.
        let usual: HashSet<String> = out.iter().filter(|p| p.flatpak.is_none()).map(|p| p.name.clone()).collect();
        for one in out.iter_mut().filter(|p| p.flatpak.is_some() && usual.contains(&p.name)) {
            one.name += " (Flatpak)";
        }
        out
    }

    fn program(text: &str, paths: &[PathBuf]) -> Option<Program> {
        // Below there may be other parts, with the names and orders of its right-button menu.
        let lines = text.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1);
        let told: HashMap<&str, &str> = lines
            .take_while(|l| !l.starts_with('['))
            .filter_map(|l| l.split_once('='))
            .map(|(key, value)| (key.trim(), value.trim()))
            .collect();
        let is = |key: &str| told.get(key) == Some(&"true");
        if told.get("Type") != Some(&"Application") || is("Hidden") || is("NoDisplay") {
            return None;
        }
        let mut order = words(told.get("Exec")?).into_iter().filter_map(plain);
        let first = order.next()?;
        Some(Program {
            name: (*told.get("Name")?).into(),
            path: Some(paths.iter().map(|dir| dir.join(&first)).find(|p| p.is_file())?),
            app: None,
            before: order.collect(),
            flatpak: told.get("X-Flatpak").map(ToString::to_string),
        })
    }

    /// Cuts an order into words. Those with spaces go in quotes.
    fn words(order: &str) -> Vec<String> {
        let (mut out, mut word, mut quoted) = (vec![], None::<String>, false);
        let mut letters = order.chars();
        while let Some(c) = letters.next() {
            match c {
                ' ' | '\t' if !quoted => out.extend(word.take()),
                '"' => {
                    quoted = !quoted;
                    word.get_or_insert_default();
                }
                '\\' => word.get_or_insert_default().extend(letters.next()),
                c => word.get_or_insert_default().push(c),
            }
        }
        out.extend(word);
        out
    }

    /// Without the gaps for the file or the address the menu would open it with (`%U`), nor the
    /// marks Flatpak puts around them.
    fn plain(word: String) -> Option<String> {
        let gap = word.replace("%%", "").contains('%') || ["@@", "@@u"].contains(&&*word);
        (!gap).then(|| word.replace("%%", "%"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::tree::tests::{put, temp};
        use std::path::Path;

        const NATIVE: &str = "# A comment\n[Desktop Entry]\nType=Application\nName=Prism Launcher\nName[de]=Prisma\n\
            Exec=prismlauncher %U\n\n[Desktop Action new]\nName=Another\nExec=other\n";
        const FLATPAK: &str = "[Desktop Entry]\nType=Application\nName=Prism Launcher\nX-Flatpak=org.prismlauncher.PrismLauncher\n\
            Exec=/usr/bin/flatpak run --branch=stable --command=prismlauncher --file-forwarding org.prismlauncher.PrismLauncher @@u %U @@\n";

        #[test]
        fn reads_the_programs_of_the_menu() {
            let root = temp("linux-menu");
            for file in ["bin/prismlauncher", "bin/env", "opt/Curse Forge/curseforge", "bin/gone"] {
                put(&root, file, "a program");
            }
            let opt = root.join("opt/Curse Forge/curseforge").display().to_string().replace('\\', "/");
            put(&root, "own/prism.desktop", NATIVE);
            put(&root, "own/gone.desktop", "[Desktop Entry]\nType=Application\nName=Gone\nExec=gone\nHidden=true\n");
            put(&root, "own/notes.txt", NATIVE);
            put(&root, "shared/gone.desktop", "[Desktop Entry]\nType=Application\nName=Gone\nExec=gone\n");
            put(&root, "shared/prism.desktop", "[Desktop Entry]\nType=Application\nName=Older\nExec=prismlauncher\n");
            put(
                &root,
                "shared/curse.desktop",
                format!("[Desktop Entry]\nType=Application\nName=CurseForge\nExec=\"{opt}\" --a=100%% %u\n"),
            );
            put(
                &root,
                "shared/modrinth.desktop",
                "[Desktop Entry]\nType=Application\nName=Modrinth App\nExec=env A=1 modrinth %u\n",
            );
            put(&root, "shared/missing.desktop", "[Desktop Entry]\nType=Application\nName=Missing\nExec=missing\n");
            put(&root, "shared/page.desktop", "[Desktop Entry]\nType=Link\nName=A page\nURL=https://example.com\n");
            let all = read(&["own", "nowhere", "shared"].map(|dir| root.join(dir)), &[root.join("bin")]);
            let told: Vec<_> = all.iter().map(|p| (p.name.as_str(), p.before.join("|"))).collect();
            assert_eq!(
                told,
                [("Prism Launcher", String::new()), ("CurseForge", "--a=100%".into()), ("Modrinth App", "A=1|modrinth".into())]
            );
            assert_eq!(all[0].path, Some(root.join("bin/prismlauncher")));
            assert!(all[1].path.as_ref().unwrap().ends_with("Curse Forge/curseforge"));
            std::fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn the_same_one_installed_in_two_ways_is_two() {
            let root = temp("linux-two-ways");
            ["bin/prismlauncher", "bin/flatpak"].iter().for_each(|file| put(&root, file, "a program"));
            let flatpak = FLATPAK.replace("/usr/bin/", "");
            let hidden = NATIVE.replace("Type=", "Hidden=true\nType=");
            for (folder, text) in [("usual", NATIVE), ("apart", &flatpak), ("mine", &flatpak), ("hidden", &hidden)] {
                put(&root, &format!("{folder}/org.prismlauncher.PrismLauncher.desktop"), text);
            }
            let look = |folders: &[&str]| {
                let folders: Vec<_> = folders.iter().map(|folder| root.join(folder)).collect();
                let all = read(&folders, &[root.join("bin")]);
                all.iter().map(|p| format!("{}: {}", p.id(), p.name)).collect::<Vec<_>>()
            };
            // Each one says which it is only when there are two.
            let usual = "Prism Launcher: Prism Launcher";
            let apart = "org.prismlauncher.PrismLauncher: Prism Launcher (Flatpak)";
            assert_eq!(look(&["usual", "apart"]), [usual, apart]);
            assert_eq!(look(&["apart", "usual", "mine", "usual"]), [apart, usual]);
            assert_eq!(look(&["mine", "apart"]), ["org.prismlauncher.PrismLauncher: Prism Launcher"]);
            // One hidden on purpose hides them all, but only from there on.
            assert!(look(&["hidden", "usual", "apart"]).is_empty());
            assert_eq!(look(&["usual", "hidden"]), [usual]);
            std::fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn a_flatpak_one_gets_its_words_and_its_files() {
            let root = temp("linux-flatpak");
            put(&root, "bin/flatpak", "a program");
            let text = FLATPAK.replace("/usr/bin/", "");
            let one = program(&text, &[root.join("bin")]).unwrap();
            let run =
                ["run", "--branch=stable", "--command=prismlauncher", "--file-forwarding", "org.prismlauncher.PrismLauncher"];
            let args = |more: &[&str]| run.iter().chain(more).map(ToString::to_string).collect::<Vec<_>>();
            assert_eq!(one.with(vec!["--launch".into(), "mine".into()]).unwrap().args, args(&["--launch", "mine"]));
            let pack = Path::new("/home/ana/pack.mrpack");
            assert_eq!(one.hand(&["--import"], pack).unwrap().args, args(&["--import", "@@", "/home/ana/pack.mrpack", "@@"]));
            // Each one only knows the instances in its own folder.
            let theirs = Path::new("/home/ana/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher/instances");
            let usual = Path::new("/home/ana/.local/share/PrismLauncher/instances");
            let native = Program { name: "Prism Launcher".into(), ..Program::default() };
            assert!(one.lives_in(theirs) && !one.lives_in(usual) && native.lives_in(usual) && !native.lives_in(theirs));
            assert_ne!(one.id(), native.id());
            std::fs::remove_dir_all(root).unwrap();
        }
    }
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
                    out.push(Program {
                        name,
                        path: target.map(PathBuf::from).filter(|p| p.is_file()),
                        app: Some(app),
                        ..Program::default()
                    });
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
        Program { name: name.into(), path: Some("C:/x/p.exe".into()), app: app.map(String::from), ..Program::default() }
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
