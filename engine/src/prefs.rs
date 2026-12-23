//! The program's preferences, which belong to no server.

use crate::engine::Engine;
use crate::files::{self, Dirs};
use anyhow::Result;
use i18n::Language;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// What happens on closing the window with something running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnClose {
    #[default]
    Ask,
    /// It hides next to the clock and everything carries on.
    Hide,
    Leave,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Empty until bonfire is opened for the first time.
    pub language: String,
    /// The groups that were left collapsed on the home page.
    pub folded: BTreeSet<String>,
    pub on_close: OnClose,
    /// On minimizing it goes next to the clock, and not to the taskbar.
    pub minimize_to_tray: bool,
    /// The size of everything, in percent.
    pub zoom: u16,
    pub fire_moves: bool,
    /// The PC does not go to sleep on its own with a server on.
    pub stay_awake: bool,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            language: String::new(),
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

/// The language to speak, before opening anything: the one that was chosen or the one of
/// this computer. Where there was a bonfire already it is Spanish, the only one until 0.3.9.
pub fn language_of(folder: &Path) -> Language {
    let dirs = Dirs { root: folder.into() };
    let mine = Language::of_this_computer();
    Language::read(&Prefs::load(&dirs.prefs()).language).unwrap_or(match mine {
        Language::Spanish => mine,
        _ if dirs.servers().exists() => Language::LatinSpanish,
        _ => mine,
    })
}

impl Engine {
    pub fn prefs(&self) -> Prefs {
        self.0.prefs.lock().unwrap().clone()
    }

    /// If they cannot be saved, they stay as they were.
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
    fn damaged_preferences_do_not_prevent_opening() {
        let path = std::env::temp_dir().join(format!("bonfire-settings-{}.json", std::process::id()));
        let prefs = Prefs {
            language: "pt-BR".into(),
            folded: ["With friends".to_string()].into(),
            on_close: OnClose::Hide,
            minimize_to_tray: true,
            zoom: 125,
            fire_moves: false,
            stay_awake: false,
        };
        prefs.save(&path).unwrap();
        assert_eq!(Prefs::load(&path), prefs);
        // Those from another version may have things that no longer exist, or lack those of this
        // one.
        std::fs::write(&path, "{\"curseforge\":\"zz11\",\"folded\":[\"With friends\"]}").unwrap();
        assert_eq!(Prefs::load(&path), Prefs { folded: prefs.folded, ..Prefs::default() });
        std::fs::write(&path, "this is not json").unwrap();
        assert_eq!(Prefs::load(&path), Prefs::default());
        std::fs::remove_file(&path).unwrap();
    }
}
