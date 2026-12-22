//! Guardar las claves de modo que un corte de luz no las deje a medias.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

/// Escribe en otro archivo y lo cambia al final. Sin `sync_all`, Windows puede
/// apuntar el cambio de nombre antes que el texto, y quedaría un archivo vacío.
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
