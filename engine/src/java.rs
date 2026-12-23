//! Finds the Java each version of the game asks for or installs it separately, without touching the
//! system's.

use crate::files::Dirs;
use crate::http::{Download, Http, Progress};
use crate::version::Version;
use anyhow::{Context, Result, bail};
use i18n::t;
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub(crate) const PROGRAM: &str = if cfg!(windows) { "java.exe" } else { "java" };

/// The long-term support versions, which are the ones that can be downloaded.
const LONG_TERM: [u32; 5] = [8, 11, 17, 21, 25];

/// The Java that will be used for a version that asks for at least `minimum`.
pub fn choose(minimum: u32) -> u32 {
    LONG_TERM.into_iter().find(|v| *v >= minimum).unwrap_or(minimum)
}

/// What each Minecraft asks for, for when Mojang cannot be asked.
pub fn needed(version: &str) -> u32 {
    let Some(version) = Version::parse(version) else { return 21 };
    let steps = [("1.17", 8), ("1.18", 16), ("1.20.5", 17), ("26.1", 21)];
    steps.into_iter().find(|(until, _)| Some(&version) < Version::parse(until).as_ref()).map_or(25, |(_, java)| java)
}

/// The version of a Java program, if its folder says.
pub fn version_of(program: &Path) -> Option<u32> {
    major(program.parent()?.parent()?)
}

/// Whether that program can open something that asks for `minimum`. One that does not say its
/// version has to be trusted.
pub fn serves(program: &Path, minimum: u32) -> bool {
    program.is_file() && version_of(program).is_none_or(|v| v >= minimum)
}

/// A 32-bit Java cannot use the memory a server needs.
pub fn narrow(program: &Path) -> bool {
    let home = program.parent().and_then(Path::parent);
    home.and_then(|home| told(home, "OS_ARCH")).is_some_and(|arch| ["x86", "i386", "i586", "i686"].contains(&arch.as_str()))
}

/// Makes it ignore the options another program may have left set in Windows: they would change the
/// memory, or keep it from opening.
pub(crate) fn alone(command: &mut Command) {
    for name in ["_JAVA_OPTIONS", "JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS"] {
        command.env_remove(name);
    }
}

/// Java makes a connection with itself using a temporary file. In some folders Windows lets it be
/// created but not connected to, and then no server starts. The same is done here beforehand, to
/// know it.
#[cfg(windows)]
pub(crate) fn can_meet_in(dir: &Path) -> bool {
    use socket2::{Domain, SockAddr, Socket, Type};
    // As long as the ones Java uses, which also have to fit.
    let file = dir.join(format!("socket_{:010}", std::process::id()));
    let meet = || {
        let at = SockAddr::unix(&file)?;
        let door = Socket::new(Domain::UNIX, Type::STREAM, None)?;
        door.bind(&at)?;
        door.listen(1)?;
        Socket::new(Domain::UNIX, Type::STREAM, None)?.connect(&at)
    };
    let met = meet().is_ok();
    let _ = std::fs::remove_file(&file);
    met
}

/// Outside Windows it does not use files for this.
#[cfg(not(windows))]
pub(crate) fn can_meet_in(_: &Path) -> bool {
    true
}

/// What an installation declares in its `release` file.
fn told(home: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    text.lines().find_map(|l| Some(l.strip_prefix(key)?.strip_prefix('=')?.trim().trim_matches('"').to_string()))
}

fn major(home: &Path) -> Option<u32> {
    let version = told(home, "JAVA_VERSION")?;
    let mut parts = version.split(['.', '_', '-', '+']).map(|p| p.parse().ok());
    match parts.next()?? {
        1 => parts.next()?,
        n => Some(n),
    }
}

fn homes(dirs: &Dirs, wanted: u32, system: bool) -> Vec<PathBuf> {
    let inside = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let mut homes = inside(dirs.java().join(wanted.to_string()));
    homes.push(dirs.java().join(wanted.to_string()));
    if !system {
        return homes;
    }
    homes.extend(std::env::var_os("JAVA_HOME").map(PathBuf::from));
    if cfg!(windows) {
        let programs = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_default();
        for vendor in ["Eclipse Adoptium", "Java", "Microsoft", "Zulu", "BellSoft", "Amazon Corretto"] {
            homes.extend(inside(programs.join(vendor)));
        }
    } else {
        homes.extend(inside("/usr/lib/jvm".into()));
        homes.extend(inside("/Library/Java/JavaVirtualMachines".into()).into_iter().map(|h| h.join("Contents/Home")));
    }
    homes
}

/// With `system`, one already installed on the PC will also do.
pub fn find(dirs: &Dirs, wanted: u32, system: bool) -> Option<PathBuf> {
    homes(dirs, wanted, system).into_iter().filter(|home| major(home) == Some(wanted)).find_map(|home| {
        let program = home.join("bin").join(PROGRAM);
        (program.is_file() && !narrow(&program)).then_some(program)
    })
}

pub async fn install(http: &Http, dirs: &Dirs, wanted: u32, package: &Download, progress: Progress<'_>) -> Result<PathBuf> {
    let zip = package.url.ends_with(".zip");
    let archive = dirs.downloads().join(if zip { format!("java-{wanted}.zip") } else { format!("java-{wanted}.tar.gz") });
    http.download(package, &archive, progress).await?;

    let target = dirs.java().join(wanted.to_string());
    let fresh = dirs.java().join(format!("{wanted}.nuevo"));
    let from = archive.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        if fresh.exists() {
            std::fs::remove_dir_all(&fresh)?;
        }
        std::fs::create_dir_all(&fresh)?;
        let file = std::fs::File::open(&from)?;
        if zip {
            zip::ZipArchive::new(file)?.extract(&fresh)?;
        } else {
            tar::Archive::new(flate2::read::GzDecoder::new(file)).unpack(&fresh)?;
        }
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        std::fs::rename(&fresh, &target)?;
        Ok(())
    })
    .await?
    .context(t!("Couldn't install Java"))?;
    let _ = tokio::fs::remove_file(&archive).await;

    match find(dirs, wanted, false) {
        Some(program) => Ok(program),
        None => bail!(t!("Java {wanted} was downloaded, but it is not inside the package.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_and_recognizes_the_version() {
        assert_eq!([8, 16, 17, 21, 25, 30].map(choose), [8, 17, 17, 21, 25, 30]);
        let dir = std::env::temp_dir().join(format!("bonfire-java-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (line, expected) in [("1.8.0_392", 8), ("21.0.5", 21), ("25", 25), ("17.0.9+9", 17)] {
            std::fs::write(dir.join("release"), format!("IMPLEMENTOR=\"X\"\nJAVA_VERSION=\"{line}\"\n")).unwrap();
            assert_eq!(major(&dir), Some(expected), "{line}");
        }
        let program = dir.join("bin").join(PROGRAM);
        assert!(!narrow(&program), "does not say");
        for (arch, small) in [("x86", true), ("i586", true), ("x86_64", false), ("amd64", false), ("aarch64", false)] {
            std::fs::write(dir.join("release"), format!("JAVA_VERSION=\"21\"\nOS_ARCH=\"{arch}\"\n")).unwrap();
            assert_eq!(narrow(&program), small, "{arch}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(major(&dir), None);
        let games = ["1.12.2", "1.16.5", "1.17.1", "1.20.1", "1.20.4", "1.20.5", "1.21.11", "26.1", "26.4.1"];
        assert_eq!(games.map(needed), [8, 8, 16, 17, 17, 21, 21, 25, 25]);
    }
}
