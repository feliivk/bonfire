//! Cuánto ocupa bonfire en el disco.

use crate::engine::Engine;
use crate::files::{Dirs, free_space};
use anyhow::Result;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Space {
    pub servers: u64,
    pub backups: u64,
    /// Los Java, y lo que se bajó o se preparó de paso.
    pub rest: u64,
    /// Lo que queda en el disco, si se puede saber.
    pub free: Option<u64>,
}

/// Un enlace a otra carpeta no cuenta: lo suyo está en otro sitio.
fn weigh(dir: &Path) -> u64 {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let size = |entry: std::fs::DirEntry| match entry.file_type() {
        Ok(kind) if kind.is_dir() => weigh(&entry.path()),
        Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |m| m.len()),
        _ => 0,
    };
    entries.map(size).sum()
}

fn measure(dirs: &Dirs) -> Space {
    let (servers, backups) = (weigh(&dirs.servers()), weigh(&dirs.all_backups()));
    Space { servers, backups, rest: weigh(&dirs.root).saturating_sub(servers + backups), free: free_space(&dirs.root) }
}

impl Engine {
    /// Tarda con un mundo grande: se cuenta archivo por archivo.
    pub async fn space(&self) -> Result<Space> {
        let dirs = self.0.dirs.clone();
        Ok(tokio::task::spawn_blocking(move || measure(&dirs)).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::{put, temp};

    #[test]
    fn cada_cosa_se_cuenta_una_vez() {
        let dirs = Dirs { root: temp("espacio") };
        put(&dirs.servers().join("isla/servidor/world"), "level.dat", "1234567");
        put(&dirs.backups("isla"), "lunes.zip", "12345");
        put(&dirs.java().join("21/bin"), "java.exe", "123");
        put(&dirs.root, "ajustes.json", "{}");
        let space = measure(&dirs);
        assert_eq!((space.servers, space.backups, space.rest), (7, 5, 5));
        assert_eq!(space.free.is_some(), cfg!(windows));
        std::fs::remove_dir_all(&dirs.root).unwrap();
    }
}
