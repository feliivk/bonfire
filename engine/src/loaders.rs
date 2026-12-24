//! Forge and NeoForge are not a file that gets opened: they bring an installer that sets up the
//! server, and what has to be run afterwards changes with the version.

use crate::profile::Source;
use crate::run::WIDEST;
use anyhow::{Context, Result, bail};
use i18n::t;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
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
    let said = child.stdout.take().context("no output")?;
    let mut last = String::new();
    let work = async {
        last = listen(said, hear).await;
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

/// Hears each line until there are no more, and returns the last one. Java writes in the letters of
/// Windows, where the accent of a folder is not UTF-8, and if nobody read on from there the
/// installer would wait forever.
async fn listen(pipe: impl AsyncRead + Unpin, hear: &(dyn Fn(&str) + Send + Sync)) -> String {
    let mut pipe = BufReader::new(pipe);
    let (mut raw, mut rest, mut last) = (vec![], false, String::new());
    while let Ok(1..) = (&mut pipe).take(WIDEST).read_until(b'\n', &mut raw).await {
        let line = String::from_utf8_lossy(&raw);
        let line = line.trim_end_matches(['\r', '\n']);
        // What is left over from a very long one is not another line.
        if !rest && !line.trim().is_empty() {
            hear(line);
            last = line.to_string();
        }
        rest = !raw.ends_with(b"\n");
        raw.clear();
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::AsyncWriteExt;

    /// What is heard of an installer that writes this and closes, through a pipe where little fits.
    async fn heard(said: &[u8]) -> (Vec<String>, String) {
        let (mut installer, pipe) = tokio::io::duplex(1 << 10);
        let lines = Mutex::new(vec![]);
        let write = async move { installer.write_all(said).await };
        let hear = |line: &str| lines.lock().unwrap().push(line.to_string());
        let (written, last) = tokio::join!(write, listen(pipe, &hear));
        written.expect("the installer was left with nobody reading");
        (lines.into_inner().unwrap(), last)
    }

    #[tokio::test]
    async fn hears_the_installer_to_the_end() {
        // Java writes in the letters of Windows: this is not how the rest of the world writes an é.
        let mut said = b"Classpath:\r\n  C:\\Users\\Jos\xe9\\bonfire\r\n\r\n".to_vec();
        (0..2000).for_each(|n| said.extend(format!("Patching net/minecraft/class_{n:04}\n").bytes()));
        said.extend(b"The server installed successfully");
        let (lines, last) = heard(&said).await;
        assert_eq!(lines[..2], ["Classpath:", "  C:\\Users\\Jos\u{fffd}\\bonfire"]);
        assert_eq!((lines.len(), lines[2001].as_str()), (2003, "Patching net/minecraft/class_1999"));
        assert_eq!(last, "The server installed successfully");
        assert_eq!(heard(b"").await, (vec![], String::new()));
    }

    #[tokio::test]
    async fn a_line_without_end_does_not_fill_the_memory() {
        let mut said = vec![b'.'; 300 << 10];
        said.extend(b"\nDone\n");
        let (lines, last) = heard(&said).await;
        assert_eq!(lines.iter().map(String::len).collect::<Vec<_>>(), [64 << 10, 4]);
        assert_eq!(last, "Done");
    }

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
