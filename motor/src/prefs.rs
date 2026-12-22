//! Las preferencias del programa. La clave de CurseForge se guarda cifrada por
//! Windows, y solo la puede leer el mismo usuario en el mismo PC.

use crate::files;
use crate::http::hex;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    curseforge: Option<String>,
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

    pub fn curseforge(&self) -> Option<String> {
        let raw = self.curseforge.as_deref()?;
        let bytes =
            (0..raw.len() / 2).map(|i| u8::from_str_radix(raw.get(2 * i..2 * i + 2)?, 16).ok()).collect::<Option<Vec<u8>>>()?;
        String::from_utf8(lock::open(&bytes)?).ok()
    }

    pub fn set_curseforge(&mut self, key: Option<&str>) -> Result<()> {
        self.curseforge = match key {
            Some(key) => Some(hex(&lock::close(key.as_bytes()).context("Windows no pudo guardar la clave.")?)),
            None => None,
        };
        Ok(())
    }
}

#[cfg(windows)]
mod lock {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
    }

    /// Copia lo que devolvió Windows y le devuelve su memoria.
    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: `out` lo acaba de rellenar Windows con esa cantidad de bytes,
        // y su documentación pide liberarlo con LocalFree una sola vez.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData.cast());
            bytes
        }
    }

    pub fn close(bytes: &[u8]) -> Option<Vec<u8>> {
        let (from, mut out) = (blob(bytes), CRYPT_INTEGER_BLOB::default());
        // SAFETY: `from` apunta a `bytes`, que vive durante la llamada y no se
        // modifica; los punteros vacíos son parámetros opcionales.
        let done = unsafe { CryptProtectData(&from, null(), null(), null_mut(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
        (done != 0).then(|| take(out))
    }

    pub fn open(bytes: &[u8]) -> Option<Vec<u8>> {
        let (from, mut out) = (blob(bytes), CRYPT_INTEGER_BLOB::default());
        // SAFETY: lo mismo que al cerrar.
        let done =
            unsafe { CryptUnprotectData(&from, null_mut(), null(), null_mut(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
        (done != 0).then(|| take(out))
    }
}

/// En los demás sistemas queda en la carpeta del usuario, sin cifrar.
#[cfg(not(windows))]
mod lock {
    pub fn close(bytes: &[u8]) -> Option<Vec<u8>> {
        Some(bytes.to_vec())
    }

    pub fn open(bytes: &[u8]) -> Option<Vec<u8>> {
        Some(bytes.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_clave_no_queda_a_la_vista() {
        let path = std::env::temp_dir().join(format!("bonfire-ajustes-{}.json", std::process::id()));
        let mut prefs = Prefs::default();
        prefs.set_curseforge(Some("$2a$10$clave-de-mentira")).unwrap();
        prefs.folded.insert("Con amigos".into());
        prefs.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("clave-de-mentira"));
        #[cfg(windows)]
        assert!(!text.contains(&hex(b"clave-de-mentira")), "va cifrada");
        let read = Prefs::load(&path);
        assert_eq!(read, prefs);
        assert_eq!(read.curseforge().as_deref(), Some("$2a$10$clave-de-mentira"));
        prefs.set_curseforge(None).unwrap();
        assert_eq!(prefs.curseforge(), None);
        // Un archivo dañado o de otro PC no impide abrir el programa.
        std::fs::write(&path, "{\"curseforge\":\"zz11\"}").unwrap();
        assert_eq!(Prefs::load(&path).curseforge(), None);
        std::fs::write(&path, "esto no es json").unwrap();
        assert_eq!(Prefs::load(&path), Prefs::default());
        std::fs::remove_file(&path).unwrap();
    }
}
