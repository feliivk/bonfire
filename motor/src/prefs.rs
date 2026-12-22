//! Las preferencias del programa, que no son de ningún servidor.

use crate::engine::Engine;
use crate::files;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// Qué pasa al cerrar la ventana con algo en marcha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnClose {
    #[default]
    Ask,
    /// Se esconde junto al reloj y todo sigue.
    Hide,
    Leave,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Los grupos que se dejaron cerrados en la portada.
    pub folded: BTreeSet<String>,
    pub on_close: OnClose,
    /// Al minimizarla se va junto al reloj, y no a la barra de tareas.
    pub minimize_to_tray: bool,
    /// El tamaño de todo, en tanto por ciento.
    pub zoom: u16,
    pub fire_moves: bool,
    /// El PC no se duerme solo con un servidor encendido.
    pub stay_awake: bool,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            folded: BTreeSet::new(),
            on_close: OnClose::Ask,
            minimize_to_tray: false,
            zoom: 100,
            fire_moves: true,
            stay_awake: true,
        }
    }
}

impl Prefs {
    pub fn load(path: &Path) -> Prefs {
        files::read_json(path).ok().flatten().unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        files::save_json(path, self)
    }
}

impl Engine {
    pub fn prefs(&self) -> Prefs {
        self.0.prefs.lock().unwrap().clone()
    }

    /// Si no se pueden guardar, se quedan como estaban.
    pub fn set_prefs(&self, change: impl FnOnce(&mut Prefs)) -> Result<()> {
        let mut prefs = self.0.prefs.lock().unwrap();
        let mut new = prefs.clone();
        change(&mut new);
        new.save(&self.0.dirs.prefs())?;
        *prefs = new;
        drop(prefs);
        self.touch();
        Ok(())
    }

    pub fn fold(&self, group: &str, folded: bool) -> Result<()> {
        self.set_prefs(|prefs| {
            if folded {
                prefs.folded.insert(group.into())
            } else {
                prefs.folded.remove(group)
            };
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unas_preferencias_danadas_no_impiden_abrir() {
        let path = std::env::temp_dir().join(format!("bonfire-ajustes-{}.json", std::process::id()));
        let prefs = Prefs {
            folded: ["Con amigos".to_string()].into(),
            on_close: OnClose::Hide,
            minimize_to_tray: true,
            zoom: 125,
            fire_moves: false,
            stay_awake: false,
        };
        prefs.save(&path).unwrap();
        assert_eq!(Prefs::load(&path), prefs);
        // Las de otra versión pueden traer cosas que ya no existen, o no traer
        // las de esta.
        std::fs::write(&path, "{\"curseforge\":\"zz11\",\"folded\":[\"Con amigos\"]}").unwrap();
        assert_eq!(Prefs::load(&path), Prefs { folded: prefs.folded, ..Prefs::default() });
        std::fs::write(&path, "esto no es json").unwrap();
        assert_eq!(Prefs::load(&path), Prefs::default());
        std::fs::remove_file(&path).unwrap();
    }
}
