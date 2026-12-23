//! Saving the keys so that a power cut does not leave them half done.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

/// Writes to another file and swaps it at the end. Without `sync_all`, Windows may record the
/// rename before the text, and an empty file would be left.
pub(crate) fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}
