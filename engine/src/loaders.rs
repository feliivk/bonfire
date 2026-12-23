//! Forge and NeoForge are not a file that gets opened: they bring an installer that sets up the
//! server, and what has to be run afterwards changes with the version.

use crate::profile::Source;
use anyhow::{Context, Result, bail};
use i18n::t;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

/// The file with everything that has to be told to Java, depending on the system.
pub const ARGS_FILE: &str = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };

/// Downloads about a hundred libraries; with a slow connection it takes a while.
const PATIENCE: Duration = Duration::from_secs(30 * 60);

/// Which loader it is and where it leaves its files: the folder inside `libraries` and whether its
/// name has the Minecraft version in front.
pub const HOMES: [(Source, &str, bool); 3] = [
    (Source::Forge, "libraries/net/minecraftforge/forge", true),
    (Source::NeoForge, "libraries/net/neoforged/neoforge", false),
    (Source::NeoForge, "libraries/net/neoforged/forge", true),
];

/// How to start what the installer left in `dir`.
pub fn start(dir: &Path, source: Source, version: &str, loader: &str) -> Option<Vec<String>> {
    for (_, home, prefixed) in HOMES.iter().filter(|(s, ..)| *s == source) {
        let folder = if *prefixed { format!("{version}-{loader}") } else { loader.to_string() };
        let file = format!("{home}/{folder}/{ARGS_FILE}");
        if dir.join(&file).is_file() {
            return Some(vec![format!("@{file}")]);
        }
    }
    // Up to 1.16 a loose file was left next to the mods.
    let old = [format!("forge-{version}-{loader}.jar"), format!("forge-{version}-{loader}-universal.jar")];
    old.into_iter().find(|name| dir.join(name).is_file()).map(|name| vec!["-jar".into(), name])
}

/// Runs the installer inside `dir`. `hear` receives what it keeps saying, and if `stop` arrives it
/// is closed: on its own, it would stay open and writing there.
pub async fn install(
    java: &Path,
    installer: &Path,
    dir: &Path,
    hear: &(dyn Fn(&str) + Send + Sync),
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let mut command = Command::new(java);
    command.arg("-jar").arg(installer).arg("--installServer").current_dir(dir);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    crate::run::quiet(&mut command);
    crate::java::alone(&mut command);
    let mut child = command.spawn().context(t!("Couldn't open the installer"))?;
    let mut lines = BufReader::new(child.stdout.take().context("no output")?).lines();
    let mut last = String::new();
    let work = async {
        while let Ok(Some(line)) = lines.next_line().await {
            if !line.trim().is_empty() {
                hear(&line);
                last = line;
            }
        }
        child.wait().await
    };
    let ended = tokio::select! {
        ended = timeout(PATIENCE, work) => Some(ended),
        () = stop => None,
    };
    let status = match ended {
        Some(Ok(status)) => status?,
        Some(Err(_)) => bail!(t!("The installer has been running for half an hour and doesn't finish. Try again.")),
        None => {
            let _ = child.kill().await;
            bail!(t!("bonfire closed before it finished."));
        }
    };
    // Leaves a log with its own name that is of no use to anyone.
    if let Some(name) = installer.file_name() {
        let _ = std::fs::remove_file(dir.join(name).with_added_extension("log"));
    }
    if !status.success() {
        bail!(t!("The installer couldn't finish. The last thing it said was: {last}", last = last.trim()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_each_installer_leaves() {
        let dir = std::env::temp_dir().join(format!("bonfire-cargador-{}", std::process::id()));
        let put = |file: &str| {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), "x").unwrap();
        };
        put(&format!("libraries/net/minecraftforge/forge/1.20.1-47.4.0/{ARGS_FILE}"));
        put(&format!("libraries/net/neoforged/neoforge/21.1.200/{ARGS_FILE}"));
        put(&format!("libraries/net/neoforged/forge/1.20.1-47.1.106/{ARGS_FILE}"));
        put("forge-1.12.2-14.23.5.2859.jar");
        let line = |source, version, loader| start(&dir, source, version, loader).map(|s| s.join(" "));
        let args = |path: &str| Some(format!("@libraries/net/{path}/{ARGS_FILE}"));
        assert_eq!(line(Source::Forge, "1.20.1", "47.4.0"), args("minecraftforge/forge/1.20.1-47.4.0"));
        assert_eq!(line(Source::NeoForge, "1.21.1", "21.1.200"), args("neoforged/neoforge/21.1.200"));
        assert_eq!(line(Source::NeoForge, "1.20.1", "47.1.106"), args("neoforged/forge/1.20.1-47.1.106"));
        assert_eq!(line(Source::Forge, "1.12.2", "14.23.5.2859"), Some("-jar forge-1.12.2-14.23.5.2859.jar".into()));
        assert_eq!(line(Source::Forge, "1.20.1", "47.4.1"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
