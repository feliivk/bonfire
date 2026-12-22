//! La carpeta de Fogata y cómo se guardan los archivos en ella.

use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Dirs {
    pub root: PathBuf,
}

impl Dirs {
    /// Una carpeta a la vista, en la del usuario: Documentos suele estar en la
    /// nube, y un mundo abierto no se debe sincronizar mientras se juega.
    pub fn usual() -> PathBuf {
        std::env::var_os("FOGATA_CARPETA")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join("Fogata")))
            .unwrap_or_else(|| "Fogata".into())
    }

    pub fn servers(&self) -> PathBuf {
        self.root.join("servidores")
    }

    pub fn backups(&self, id: &str) -> PathBuf {
        self.root.join("copias").join(id)
    }

    pub fn java(&self) -> PathBuf {
        self.root.join("java")
    }

    pub fn downloads(&self) -> PathBuf {
        self.root.join("descargas")
    }

    pub fn templates(&self) -> PathBuf {
        self.root.join("plantillas")
    }

    pub fn profiles(&self) -> PathBuf {
        self.root.join("perfiles")
    }
}

/// Escribe en otro archivo y lo cambia al final: un corte de luz deja el
/// archivo viejo o el nuevo, nunca medio.
pub fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let write = || {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_added_extension("tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, path)
    };
    write().with_context(|| format!("No se pudo guardar {}", path.display()))
}

pub fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    save(path, &serde_json::to_vec_pretty(value)?)
}

/// `None` si todavía no existe.
pub fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("No se pudo leer {}", path.display())),
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let Some(raw) = read(path)? else { return Ok(None) };
    serde_json::from_slice(&raw).map(Some).with_context(|| format!("{} está dañado", path.display()))
}

/// Un nombre que sirve de carpeta en cualquier sistema.
pub fn slug(name: &str) -> String {
    let plain = |c: char| match c.to_ascii_lowercase() {
        c @ ('a'..='z' | '0'..='9') => c,
        _ => match c.to_lowercase().next().unwrap_or(' ') {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            _ => '-',
        },
    };
    let text: String = name.chars().map(plain).collect();
    let text = text.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    let short = text.chars().take(32).collect::<String>().trim_end_matches('-').to_string();
    if short.is_empty() { "servidor".into() } else { short }
}

pub fn copy_dir(from: &Path, to: &Path, skip: &dyn Fn(&Path) -> bool) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from).with_context(|| format!("No se pudo leer {}", from.display()))? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if skip(&source) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            copy_dir(&source, &target, skip)?;
        } else {
            std::fs::copy(&source, &target).with_context(|| format!("No se pudo copiar {}", source.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_nombres_sirven_de_carpeta() {
        assert_eq!(slug("Survival de Ñandú"), "survival-de-nandu");
        assert_eq!(slug("  ../..\\CON: *?  "), "con");
        assert_eq!(slug("🔥🔥"), "servidor");
        assert_eq!(slug("日本"), "servidor");
        assert!(slug(&"largo ".repeat(40)).len() <= 32);
    }
}
