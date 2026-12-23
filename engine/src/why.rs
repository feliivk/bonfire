//! Why something failed, told for whoever reads it in the window.
//!
//! An error is a chain: what was being attempted and, below, why it could not be done. bonfire
//! writes the top part. The bottom part comes from Windows or a library, and arrives in the
//! system's language, with a number or with a whole address.

use i18n::{mark, t, tr};
use std::error::Error;
use std::io::{self, ErrorKind};
use zip::result::ZipError;

const SYSTEM: &str = if cfg!(windows) { "Windows" } else { mark!("The system") };

/// What happened and, after it, why. Each part is a sentence.
pub fn explain(error: &anyhow::Error) -> String {
    let mut out = String::new();
    for part in error.chain() {
        if let Some(net) = part.downcast_ref::<reqwest::Error>() {
            // From there down it tells the same thing, each time in more detail.
            let ours = net.source().filter(|_| net.is_redirect()).map(ToString::to_string);
            let any = out.is_empty().then(|| t!("The connection failed.").to_string());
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

/// `None` if the part that follows tells it better.
fn plain(part: &(dyn Error + 'static)) -> Option<String> {
    if let Some(zip) = part.downcast_ref::<ZipError>() {
        return match zip {
            ZipError::Io(_) => None,
            ZipError::InvalidPassword | ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => {
                Some(t!("The compressed file asks for a password.").into())
            }
            ZipError::InvalidArchive(_) | ZipError::FileNotFound => {
                Some(t!("The compressed file is damaged or incomplete.").into())
            }
            _ => Some(t!("The compressed file is made in a way that can't be opened here.").into()),
        };
    }
    // It repeats pieces of what it read, and anyone could have written that.
    if let Some(json) = part.downcast_ref::<serde_json::Error>() {
        return (!json.is_io()).then(|| t!("It's not written as expected.").into());
    }
    let Some(io) = part.downcast_ref::<io::Error>() else { return Some(part.to_string()) };
    match io.get_ref() {
        Some(inner) => plain(inner),
        None => Some(system(io)),
    }
}

/// What the system answers on touching a file.
fn system(error: &io::Error) -> String {
    let code = error.raw_os_error().filter(|_| cfg!(windows));
    match (code, error.kind()) {
        (Some(32 | 33 | 1224), _) => t!("Another program is using it.").into(),
        (_, ErrorKind::PermissionDenied) => t!("{system} doesn't give permission.", system = tr(SYSTEM)),
        (_, ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => t!("There is no space left on the drive.").into(),
        (_, ErrorKind::ReadOnlyFilesystem) => t!("That drive can't be written to.").into(),
        (_, ErrorKind::InvalidFilename) => {
            t!("The path is too long, or has something that {system} doesn't accept.", system = tr(SYSTEM))
        }
        (_, ErrorKind::NotFound) => t!("It was not found.").into(),
        (_, ErrorKind::AlreadyExists) => t!("There is already something with that name.").into(),
        (_, ErrorKind::DirectoryNotEmpty) => t!("The folder is not empty.").into(),
        (_, ErrorKind::UnexpectedEof) => t!("It's incomplete.").into(),
        (_, ErrorKind::InvalidData) => t!("It has something that makes no sense.").into(),
        (_, ErrorKind::AddrInUse) => t!("Another program is using that port.").into(),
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
    fn each_part_is_a_sentence() {
        let error = anyhow!("Its folder is not there").context("Couldn't move the world");
        assert_eq!(explain(&error), "Couldn't move the world. Its folder is not there.");
        let error = error.context("Couldn't restore it. Everything stayed as it was.");
        assert_eq!(
            explain(&error),
            "Couldn't restore it. Everything stayed as it was. Couldn't move the world. Its folder is not there."
        );
    }

    #[test]
    fn what_the_system_answers_is_said_in_our_words() {
        let said = |error: io::Error| explain(&anyhow::Error::from(error).context("Couldn't read the world"));
        let dir = crate::tree::tests::temp("why");
        assert_eq!(said(std::fs::read(dir.join("nothing")).unwrap_err()), "Couldn't read the world. It was not found.");
        assert_eq!(
            said(ErrorKind::PermissionDenied.into()),
            format!("Couldn't read the world. {SYSTEM} doesn't give permission.")
        );
        assert_eq!(said(io::Error::other("It is empty")), "Couldn't read the world. It is empty.");
        assert!(!said(io::Error::from_raw_os_error(1)).contains("os error"));
        #[cfg(windows)]
        {
            assert_eq!(said(io::Error::from_raw_os_error(32)), "Couldn't read the world. Another program is using it.");
            assert_eq!(said(io::Error::from_raw_os_error(112)), "Couldn't read the world. There is no space left on the drive.");
        }
    }

    #[test]
    fn a_badly_written_file_does_not_speak_through_the_window() {
        let read = serde_json::from_str::<u64>(r#""Go to this page""#).context("The notice is damaged");
        assert_eq!(explain(&read.unwrap_err()), "The notice is damaged. It's not written as expected.");
    }

    #[test]
    fn a_damaged_zip_is_not_reported_twice() {
        let broken = zip::ZipArchive::new(io::Cursor::new(b"I am not a zip".to_vec())).map(drop).context("Couldn't open it");
        assert_eq!(explain(&broken.unwrap_err()), "Couldn't open it. The compressed file is damaged or incomplete.");
        let held = anyhow::Error::from(ZipError::Io(ErrorKind::NotFound.into())).context("Couldn't open it");
        assert_eq!(explain(&held), "Couldn't open it. It was not found.");
    }
}
