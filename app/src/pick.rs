//! Las ventanas del sistema para elegir carpetas y archivos.

use rfd::AsyncFileDialog;
use std::path::PathBuf;
use std::sync::OnceLock;

/// En los ensayos contesta esto, porque no hay nadie que elija.
pub static ANSWER: OnceLock<fn() -> Option<PathBuf>> = OnceLock::new();

fn dialog(title: &str) -> AsyncFileDialog {
    AsyncFileDialog::new().set_title(title).set_parent(&dioxus::desktop::window().window)
}

async fn ask(answer: impl Future<Output = Option<rfd::FileHandle>>) -> Option<PathBuf> {
    match ANSWER.get() {
        Some(answer) => answer(),
        None => Some(answer.await?.path().to_path_buf()),
    }
}

pub async fn folder(title: &str) -> Option<PathBuf> {
    ask(dialog(title).pick_folder()).await
}

/// `what` es cómo se llaman esos archivos, y `endings` cómo terminan.
pub async fn file(title: &str, what: &str, endings: &[&str]) -> Option<PathBuf> {
    ask(dialog(title).add_filter(what, endings).pick_file()).await
}

pub async fn save(title: &str, name: &str, what: &str, endings: &[&str]) -> Option<PathBuf> {
    ask(dialog(title).add_filter(what, endings).set_file_name(name).save_file()).await
}
