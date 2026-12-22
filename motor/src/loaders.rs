//! Forge y NeoForge no son un archivo que se abre: traen un instalador que
//! monta el servidor, y lo que hay que ejecutar después cambia según la versión.

use crate::profile::Source;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

/// El archivo con todo lo que hay que decirle a Java, según el sistema.
pub const ARGS_FILE: &str = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };

/// Baja unas cien bibliotecas; con una conexión lenta tarda.
const PATIENCE: Duration = Duration::from_secs(30 * 60);

/// Qué cargador es y dónde deja sus archivos: la carpeta dentro de
/// `libraries` y si su nombre lleva delante la versión de Minecraft.
pub const HOMES: [(Source, &str, bool); 3] = [
    (Source::Forge, "libraries/net/minecraftforge/forge", true),
    (Source::NeoForge, "libraries/net/neoforged/neoforge", false),
    (Source::NeoForge, "libraries/net/neoforged/forge", true),
];

/// Cómo se arranca lo que dejó el instalador en `dir`.
pub fn start(dir: &Path, source: Source, version: &str, loader: &str) -> Option<Vec<String>> {
    for (_, home, prefixed) in HOMES.iter().filter(|(s, ..)| *s == source) {
        let folder = if *prefixed { format!("{version}-{loader}") } else { loader.to_string() };
        let file = format!("{home}/{folder}/{ARGS_FILE}");
        if dir.join(&file).is_file() {
            return Some(vec![format!("@{file}")]);
        }
    }
    // Hasta la 1.16 quedaba un archivo suelto junto a los mods.
    let old = [format!("forge-{version}-{loader}.jar"), format!("forge-{version}-{loader}-universal.jar")];
    old.into_iter().find(|name| dir.join(name).is_file()).map(|name| vec!["-jar".into(), name])
}

/// Ejecuta el instalador dentro de `dir`. `hear` recibe lo que va diciendo, y si
/// llega `stop` se cierra: solo, seguiría abierto y escribiendo ahí.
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
    let mut child = command.spawn().context("No se pudo abrir el instalador")?;
    let mut lines = BufReader::new(child.stdout.take().context("sin salida")?).lines();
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
        Some(Err(_)) => bail!("El instalador lleva media hora y no termina. Vuelve a intentarlo."),
        None => {
            let _ = child.kill().await;
            bail!("Se cerró bonfire antes de terminar.");
        }
    };
    // Deja un registro con su propio nombre que no le sirve a nadie.
    if let Some(name) = installer.file_name() {
        let _ = std::fs::remove_file(dir.join(name).with_added_extension("log"));
    }
    if !status.success() {
        bail!("El instalador no pudo terminar. Lo último que dijo fue: {}", last.trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encuentra_lo_que_deja_cada_instalador() {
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
