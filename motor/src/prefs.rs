//! Las preferencias del programa.

use crate::files;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Los grupos que se dejaron cerrados en la portada.
    pub folded: BTreeSet<String>,
}

impl Prefs {
    pub fn load(path: &Path) -> Prefs {
        files::read_json(path).ok().flatten().unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        files::save_json(path, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unas_preferencias_danadas_no_impiden_abrir() {
        let path = std::env::temp_dir().join(format!("bonfire-ajustes-{}.json", std::process::id()));
        let prefs = Prefs { folded: ["Con amigos".to_string()].into() };
        prefs.save(&path).unwrap();
        assert_eq!(Prefs::load(&path), prefs);
        // Las de otra versión pueden traer cosas que ya no existen.
        std::fs::write(&path, "{\"curseforge\":\"zz11\"}").unwrap();
        assert_eq!(Prefs::load(&path), Prefs::default());
        std::fs::write(&path, "esto no es json").unwrap();
        assert_eq!(Prefs::load(&path), Prefs::default());
        std::fs::remove_file(&path).unwrap();
    }
}
