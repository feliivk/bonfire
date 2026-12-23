//! Por qué falló algo, contado para quien lo lee en la ventana.
//!
//! Un error es una cadena: lo que se intentaba y, debajo, por qué no se pudo. Lo
//! de encima lo escribe bonfire. Lo de abajo es de Windows o de una librería, y
//! viene en el idioma del sistema, con un número o con una dirección entera.

use std::error::Error;
use std::io::{self, ErrorKind};
use zip::result::ZipError;

const SYSTEM: &str = if cfg!(windows) { "Windows" } else { "El sistema" };

/// Qué pasó y, detrás, por qué. Cada parte es una frase.
pub fn explain(error: &anyhow::Error) -> String {
    let mut out = String::new();
    for part in error.chain() {
        if let Some(net) = part.downcast_ref::<reqwest::Error>() {
            // De ahí para abajo cuenta lo mismo, cada vez con más detalle.
            let ours = net.source().filter(|_| net.is_redirect()).map(ToString::to_string);
            let any = out.is_empty().then(|| "Falló la conexión.".to_string());
            ours.or(any).iter().for_each(|why| add(&mut out, why));
            break;
        }
        plain(part).iter().for_each(|why| add(&mut out, why));
    }
    out
}

fn add(out: &mut String, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    if !out.is_empty() {
        out.push(' ');
    }
    out.push_str(text);
    if !text.ends_with(['.', '?', '!', '…']) {
        out.push('.');
    }
}

/// `None` si lo cuenta mejor la parte que sigue.
fn plain(part: &(dyn Error + 'static)) -> Option<String> {
    if let Some(zip) = part.downcast_ref::<ZipError>() {
        return match zip {
            ZipError::Io(_) => None,
            ZipError::InvalidPassword | ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => {
                Some("El archivo comprimido pide una contraseña.".into())
            }
            ZipError::InvalidArchive(_) | ZipError::FileNotFound => {
                Some("El archivo comprimido está dañado o incompleto.".into())
            }
            _ => Some("El archivo comprimido está hecho de una forma que aquí no se puede abrir.".into()),
        };
    }
    // Repite trozos de lo que leyó, y eso pudo escribirlo cualquiera.
    if let Some(json) = part.downcast_ref::<serde_json::Error>() {
        return (!json.is_io()).then(|| "No está escrito como se esperaba.".into());
    }
    let Some(io) = part.downcast_ref::<io::Error>() else { return Some(part.to_string()) };
    match io.get_ref() {
        Some(inner) => plain(inner),
        None => Some(system(io)),
    }
}

/// Lo que contesta el sistema al tocar un archivo.
fn system(error: &io::Error) -> String {
    let code = error.raw_os_error().filter(|_| cfg!(windows));
    match (code, error.kind()) {
        (Some(32 | 33 | 1224), _) => "Lo está usando otro programa.".into(),
        (_, ErrorKind::PermissionDenied) => format!("{SYSTEM} no da permiso."),
        (_, ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => "No queda espacio en el disco.".into(),
        (_, ErrorKind::ReadOnlyFilesystem) => "Ese disco no deja escribir.".into(),
        (_, ErrorKind::InvalidFilename) => format!("La ruta es demasiado larga, o lleva algo que {SYSTEM} no admite."),
        (_, ErrorKind::NotFound) => "No se encontró.".into(),
        (_, ErrorKind::AlreadyExists) => "Ya hay algo con ese nombre.".into(),
        (_, ErrorKind::DirectoryNotEmpty) => "La carpeta no está vacía.".into(),
        (_, ErrorKind::UnexpectedEof) => "Está incompleto.".into(),
        (_, ErrorKind::InvalidData) => "Lleva algo que no se entiende.".into(),
        (_, ErrorKind::AddrInUse) => "Otro programa está usando ese puerto.".into(),
        _ => {
            let text = error.to_string();
            text.split(" (os error ").next().unwrap_or_default().into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context, anyhow};

    #[test]
    fn cada_parte_es_una_frase() {
        let error = anyhow!("Su carpeta no está").context("No se pudo mover el mundo");
        assert_eq!(explain(&error), "No se pudo mover el mundo. Su carpeta no está.");
        let error = error.context("No se pudo restaurar. Todo quedó como estaba.");
        assert_eq!(
            explain(&error),
            "No se pudo restaurar. Todo quedó como estaba. No se pudo mover el mundo. Su carpeta no está."
        );
    }

    #[test]
    fn lo_que_contesta_el_sistema_se_dice_en_nuestras_palabras() {
        let said = |error: io::Error| explain(&anyhow::Error::from(error).context("No se pudo leer el mundo"));
        let dir = crate::tree::tests::temp("porque");
        assert_eq!(said(std::fs::read(dir.join("nada")).unwrap_err()), "No se pudo leer el mundo. No se encontró.");
        assert_eq!(said(ErrorKind::PermissionDenied.into()), format!("No se pudo leer el mundo. {SYSTEM} no da permiso."));
        assert_eq!(said(io::Error::other("Está vacío")), "No se pudo leer el mundo. Está vacío.");
        assert!(!said(io::Error::from_raw_os_error(1)).contains("os error"));
        #[cfg(windows)]
        {
            assert_eq!(said(io::Error::from_raw_os_error(32)), "No se pudo leer el mundo. Lo está usando otro programa.");
            assert_eq!(said(io::Error::from_raw_os_error(112)), "No se pudo leer el mundo. No queda espacio en el disco.");
        }
    }

    #[test]
    fn un_archivo_mal_escrito_no_habla_por_la_ventana() {
        let read = serde_json::from_str::<u64>(r#""Entra en esta página""#).context("El aviso está dañado");
        assert_eq!(explain(&read.unwrap_err()), "El aviso está dañado. No está escrito como se esperaba.");
    }

    #[test]
    fn un_zip_dañado_no_se_cuenta_dos_veces() {
        let broken = zip::ZipArchive::new(io::Cursor::new(b"no soy un zip".to_vec())).map(drop).context("No se pudo abrir");
        assert_eq!(explain(&broken.unwrap_err()), "No se pudo abrir. El archivo comprimido está dañado o incompleto.");
        let held = anyhow::Error::from(ZipError::Io(ErrorKind::NotFound.into())).context("No se pudo abrir");
        assert_eq!(explain(&held), "No se pudo abrir. No se encontró.");
    }
}
