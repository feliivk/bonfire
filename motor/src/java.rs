//! Encuentra el Java que pide cada versión del juego o lo instala aparte, sin
//! tocar el del sistema.

use crate::files::Dirs;
use crate::http::Http;
use crate::sources::Download;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

const PROGRAM: &str = if cfg!(windows) { "java.exe" } else { "java" };

/// Las versiones con soporte largo, que son las que se pueden descargar.
const LONG_TERM: [u32; 5] = [8, 11, 17, 21, 25];

/// El Java que se usará para una versión que pide como mínimo `minimum`.
pub fn choose(minimum: u32) -> u32 {
    LONG_TERM.into_iter().find(|v| *v >= minimum).unwrap_or(minimum)
}

/// La versión que declara una instalación en su archivo `release`.
fn major(home: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    let version = text.lines().find_map(|l| l.strip_prefix("JAVA_VERSION=\""))?.trim_end_matches('"');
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

/// Con `system` también vale uno ya instalado en el PC.
pub fn find(dirs: &Dirs, wanted: u32, system: bool) -> Option<PathBuf> {
    homes(dirs, wanted, system).into_iter().filter(|home| major(home) == Some(wanted)).find_map(|home| {
        let program = home.join("bin").join(PROGRAM);
        program.is_file().then_some(program)
    })
}

pub async fn install(
    http: &Http,
    dirs: &Dirs,
    wanted: u32,
    package: &Download,
    progress: &(dyn Fn(u64, Option<u64>) + Sync),
) -> Result<PathBuf> {
    let zip = package.url.ends_with(".zip");
    let archive = dirs.downloads().join(if zip { format!("java-{wanted}.zip") } else { format!("java-{wanted}.tar.gz") });
    http.download(&package.url, &archive, &package.hash, progress).await?;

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
    .context("No se pudo instalar Java")?;
    let _ = tokio::fs::remove_file(&archive).await;

    match find(dirs, wanted, false) {
        Some(program) => Ok(program),
        None => bail!("Java {wanted} se descargó, pero no aparece dentro del paquete."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elige_y_reconoce_la_version() {
        assert_eq!([8, 16, 17, 21, 25, 30].map(choose), [8, 17, 17, 21, 25, 30]);
        let dir = std::env::temp_dir().join(format!("fogata-java-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (line, expected) in [("1.8.0_392", 8), ("21.0.5", 21), ("25", 25), ("17.0.9+9", 17)] {
            std::fs::write(dir.join("release"), format!("IMPLEMENTOR=\"X\"\nJAVA_VERSION=\"{line}\"\n")).unwrap();
            assert_eq!(major(&dir), Some(expected), "{line}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(major(&dir), None);
    }
}
