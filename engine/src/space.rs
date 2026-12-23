//! How much disk space bonfire takes up.

use crate::engine::Engine;
use crate::files::{Dirs, free_space};
use anyhow::Result;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Space {
    pub servers: u64,
    pub backups: u64,
    /// The Javas, and what was downloaded or prepared along the way.
    pub rest: u64,
    /// What is left on the disk, if it can be known.
    pub free: Option<u64>,
}

/// A link to another folder does not count: its contents are somewhere else.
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
    /// Slow with a large world: it is counted file by file.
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
    fn each_thing_is_counted_once() {
        let dirs = Dirs { root: temp("space") };
        put(&dirs.servers().join("island/servidor/world"), "level.dat", "1234567");
        put(&dirs.backups("island"), "monday.zip", "12345");
        put(&dirs.java().join("21/bin"), "java.exe", "123");
        put(&dirs.root, "ajustes.json", "{}");
        let space = measure(&dirs);
        assert_eq!((space.servers, space.backups, space.rest), (7, 5, 5));
        assert_eq!(space.free.is_some(), cfg!(any(windows, target_os = "linux")));
        std::fs::remove_dir_all(&dirs.root).unwrap();
    }
}
