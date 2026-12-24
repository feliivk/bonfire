//! New versions of bonfire: where they are looked for and how the program is swapped without
//! reinstalling it.

use crate::engine::Engine;
use crate::files;
use crate::http::{Download, Hash, Http, Missing, Progress};
use crate::version::Version;
use anyhow::{Context, Result, ensure};
use ed25519_dalek::{Signature, VerifyingKey};
use i18n::{Language, t};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Where they are announced on the internet: the latest one published on GitHub. Those next to the
/// program are found just the same, even offline.
pub const NEWS: &str = "https://github.com/feliivk/bonfire/releases/latest/download/novedades.json";

/// Where to download by hand.
pub const PAGE: &str = "https://github.com/feliivk/bonfire/releases/latest";

/// Where the code is. The license requires telling whoever uses the program.
pub const CODE: &str = "https://github.com/feliivk/bonfire";

/// The keys a version is signed with. The other half of each is on the PC of whoever releases and
/// does not go through GitHub: someone who got into that account could change the files, but not
/// sign them. They are a list so the key can be changed without leaving anyone behind: a version
/// signed with the current one brings the next.
pub const KEYS: [&str; 1] = ["f7dec73ec80c5b90d5595bf3a55d57de983c2da17724c5623e189b63a233b897"];

/// This program's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What a published version says. It goes in a file next to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub version: String,
    /// What is new, in Spanish. The versions before 0.3.9 only know this list.
    #[serde(default)]
    pub notes: Vec<String>,
    /// And in English, for everyone else.
    #[serde(default)]
    pub notes_en: Vec<String>,
    /// The program's name, which is in the same place as this notice.
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// Of the program and the first list. `tools/sign.mjs` puts it there.
    #[serde(default)]
    pub signature: String,
    /// Of the program and the list in English.
    #[serde(default)]
    pub signature_en: String,
}

pub const NOTICE: &str = "novedades.json";

/// A version newer than this one.
#[derive(Clone, Debug, PartialEq)]
pub struct Fresh {
    pub notice: Notice,
    from: From,
}

#[derive(Clone, Debug, PartialEq)]
enum From {
    Folder(PathBuf),
    Web(String),
}

fn bytes<const N: usize>(hex: &str) -> Option<[u8; N]> {
    let mut out = [0; N];
    (hex.len() == 2 * N && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

impl Notice {
    /// What is new, in the language of whoever reads it.
    pub fn told(&self, language: Language) -> &[String] {
        let spanish = matches!(language, Language::LatinSpanish | Language::Spanish);
        if spanish || self.notes_en.is_empty() { &self.notes } else { &self.notes_en }
    }

    /// What gets signed: which program it is and one of the lists, one thing per line and in this
    /// order.
    fn signed(&self, notes: &[String]) -> String {
        let size = self.size.to_string();
        let head = ["bonfire", &self.version, &self.file, &size, &self.sha256];
        head.into_iter().chain(notes.iter().map(String::as_str)).collect::<Vec<_>>().join("\n")
    }

    fn signed_by(&self, notes: &[String], signature: &str, keys: &[String]) -> bool {
        let (text, Some(signature)) = (self.signed(notes), bytes(signature)) else { return false };
        let signature = Signature::from_bytes(&signature);
        let keys = keys.iter().filter_map(|key| VerifyingKey::from_bytes(&bytes(key)?).ok());
        // A line break would let a change note pass for something else.
        !notes.iter().any(|n| n.contains(char::is_control))
            && keys.into_iter().any(|key| key.verify_strict(text.as_bytes(), &signature).is_ok())
    }

    fn check(mut self, keys: &[String]) -> Result<Notice> {
        let plain = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        let sound = Version::parse(&self.version).is_some()
            && [&self.version, &self.file, &self.sha256].into_iter().all(|t| plain(t))
            && self.file.ends_with(".exe")
            && self.sha256.len() == 64;
        ensure!(sound, t!("The notice of the new version is damaged."));
        ensure!(
            self.signed_by(&self.notes, &self.signature, keys),
            t!("The new version doesn't have bonfire's signature, so nothing is touched.")
        );
        // Text nobody signed is not shown. The program is the same one, so the rest still counts.
        if !self.signed_by(&self.notes_en, &self.signature_en, keys) {
            self.notes_en.clear();
        }
        Ok(self)
    }

    fn newer(&self, than: &str) -> bool {
        Version::parse(&self.version) > Version::parse(than)
    }
}

/// No notice is that big, and it is read whole before its signature can be checked.
const LONGEST: u64 = 64 * 1024;

/// The one someone left next to the program. There are usually things brought by the browser there,
/// and it does not matter where they come from: what counts is who signed them.
fn beside(folder: &Path, keys: &[String]) -> Option<Notice> {
    let path = folder.join(NOTICE);
    if path.metadata().ok()?.len() > LONGEST {
        return None;
    }
    let notice = files::read_json::<Notice>(&path).ok()??.check(keys).ok()?;
    folder.join(&notice.file).is_file().then_some(notice)
}

/// Looks next to the program and on the internet, and keeps the newest.
pub async fn look(http: &Http, web: Option<&str>, keys: &[String], folder: &Path, current: &str) -> Result<Option<Fresh>> {
    let mut found: Vec<Fresh> =
        beside(folder, keys).map(|notice| Fresh { notice, from: From::Folder(folder.into()) }).into_iter().collect();
    let mut failed = None;
    if let Some(web) = web {
        match http.json::<Notice>(web).await.and_then(|notice| notice.check(keys)) {
            Ok(notice) => {
                let base = web.rsplit_once('/').map_or(web, |(base, _)| base).to_string();
                found.push(Fresh { notice, from: From::Web(base) });
            }
            // None has been published there yet.
            Err(e) if e.is::<Missing>() => {}
            Err(e) => failed = Some(e),
        }
    }
    let best = found.into_iter().filter(|f| f.notice.newer(current)).max_by_key(|f| Version::parse(&f.notice.version));
    match (best, failed) {
        (Some(best), _) => Ok(Some(best)),
        (None, Some(e)) => Err(e.context(t!("Couldn't check for a new version"))),
        (None, None) => Ok(None),
    }
}

/// Fetches it and checks that it arrived just as it was published.
pub async fn fetch(http: &Http, fresh: &Fresh, target: &Path, progress: Progress<'_>) -> Result<()> {
    let notice = &fresh.notice;
    let hash = Hash::Sha256(notice.sha256.to_lowercase());
    match &fresh.from {
        From::Folder(folder) => {
            let (from, to) = (folder.join(&notice.file), target.to_path_buf());
            tokio::task::spawn_blocking(move || -> Result<()> {
                if let Some(dir) = to.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::copy(&from, &to)?;
                if !hash.fits(&to) {
                    let _ = std::fs::remove_file(&to);
                    anyhow::bail!(t!("The new program is damaged, so nothing was changed."));
                }
                Ok(())
            })
            .await?
        }
        From::Web(base) => {
            let name = format!("bonfire {version}", version = notice.version);
            let download = Download::new(name, format!("{base}/{}", notice.file), hash, Some(notice.size));
            http.download(&download, target, progress).await
        }
    }
}

/// Where the previous version stays until the new one proves it works.
pub fn aside(program: &Path) -> PathBuf {
    program.with_added_extension("viejo")
}

fn ready(program: &Path) -> PathBuf {
    program.with_added_extension("nuevo")
}

/// Puts the new program in the place of the open one. Windows does not allow deleting a running
/// program, but it does allow renaming it.
pub fn swap(program: &Path, fresh: &Path) -> Result<()> {
    let (old, new) = (aside(program), ready(program));
    // First whole and beside it, because it may come from another disk: if the power goes out while
    // copying, the previous one is still in place.
    let placed = std::fs::copy(fresh, &new).and_then(|_| files::flush(&new)).and_then(|()| {
        let _ = std::fs::remove_file(&old);
        std::fs::rename(program, &old)
    });
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&new);
        return Err(e).context(t!(
            "Windows doesn't let the program be changed. Move it to a folder of yours, such as Documents, and try again."
        ));
    }
    if let Err(e) = std::fs::rename(&new, program) {
        let _ = std::fs::remove_file(&new);
        back(program)?;
        return Err(e).context(t!("Couldn't install the new version. You still have the one you had."));
    }
    let _ = std::fs::remove_file(fresh);
    Ok(())
}

/// Goes back to the previous version.
pub fn back(program: &Path) -> Result<()> {
    let old = aside(program);
    ensure!(old.is_file(), t!("The previous version is no longer there."));
    let _ = std::fs::remove_file(program);
    std::fs::rename(&old, program).with_context(|| t!("The program was left with the name {path}", path = old.display()))
}

/// Deletes the previous version. Called once this one has opened its window.
pub fn tidy(program: &Path) {
    for left in [aside(program), ready(program)] {
        let _ = std::fs::remove_file(left);
    }
}

/// Waits for the program that asked to open this one to close.
pub fn wait_for(pid: u32, limit: Duration) {
    let until = Instant::now() + limit;
    while crate::run::started(pid).is_some() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
}

impl Engine {
    /// Whether there is a version newer than this one. `program` is this program.
    pub async fn look_for_update(&self, program: &Path) -> Result<Option<Fresh>> {
        let folder = program.parent().context(t!("The program is not in any folder."))?;
        let at = &self.0.sources.at;
        look(&self.0.sources.http, at.news.as_deref(), &at.keys, folder, VERSION).await
    }

    /// Fetches it and leaves it ready for the next time it is opened.
    pub async fn install_update(&self, fresh: &Fresh, program: &Path, progress: Progress<'_>) -> Result<()> {
        let target = self.0.dirs.downloads().join(&fresh.notice.file);
        fetch(&self.0.sources.http, fresh, &target, progress).await?;
        let program = program.to_path_buf();
        tokio::task::spawn_blocking(move || swap(&program, &target)).await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::hex;
    use crate::tree::tests::{put, temp};
    use ed25519_dalek::{Signer, SigningKey};
    use sha2::{Digest, Sha256};

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    fn keys() -> Vec<String> {
        vec![hex(key().verifying_key().as_bytes())]
    }

    fn sign(mut notice: Notice, key: &SigningKey) -> Notice {
        let seal = |notes: &[String]| hex(&key.sign(notice.signed(notes).as_bytes()).to_bytes());
        (notice.signature, notice.signature_en) = (seal(&notice.notes), seal(&notice.notes_en));
        notice
    }

    fn publish(dir: &Path, version: &str, body: &str) -> Notice {
        let file = format!("bonfire-{version}.exe");
        put(dir, &file, body);
        let notice = Notice {
            version: version.into(),
            notes: vec!["Se actualiza solo.".into()],
            notes_en: vec!["It updates by itself.".into()],
            file,
            size: body.len() as u64,
            sha256: hex(&Sha256::digest(body)),
            signature: String::new(),
            signature_en: String::new(),
        };
        let notice = sign(notice, &key());
        put(dir, NOTICE, serde_json::to_vec(&notice).unwrap());
        notice
    }

    #[tokio::test]
    async fn finds_the_new_one_next_to_the_program_and_puts_it_in_place() {
        let dir = temp("update");
        let (program, http) = (dir.join("bonfire.exe"), Http::new().unwrap());
        put(&dir, "bonfire.exe", "old version");
        assert_eq!(look(&http, None, &keys(), &dir, "0.2.0").await.unwrap(), None);
        let notice = publish(&dir, "0.3.0", "new version");
        for same in ["0.3.0", "0.4.0"] {
            assert_eq!(look(&http, None, &keys(), &dir, same).await.unwrap(), None, "{same}");
        }
        let fresh = look(&http, None, &keys(), &dir, "0.2.0").await.unwrap().unwrap();
        assert_eq!(fresh.notice, notice);

        let target = dir.join("downloads/bonfire-0.3.0.exe");
        fetch(&http, &fresh, &target, &|_, _| {}).await.unwrap();
        swap(&program, &target).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        assert_eq!(read(&program).as_deref(), Some("new version"));
        assert_eq!(read(&aside(&program)).as_deref(), Some("old version"));
        // If the new one does not open, it is possible to go back.
        back(&program).unwrap();
        assert_eq!(read(&program).as_deref(), Some("old version"));
        assert!(back(&program).is_err() && program.exists(), "without the previous one, the one there is not deleted");
        fetch(&http, &fresh, &target, &|_, _| {}).await.unwrap();
        swap(&program, &target).unwrap();
        tidy(&program);
        assert!(!aside(&program).exists() && !ready(&program).exists() && !target.exists());

        // With the program damaged, or a strange notice, nothing is changed.
        put(&dir, "bonfire-0.3.0.exe", "something else");
        assert!(fetch(&http, &fresh, &target, &|_, _| {}).await.is_err() && !target.exists());
        for bad in ["../bonfire.exe", "C:\\x.exe", "bonfire.bat"] {
            assert!(sign(Notice { file: bad.into(), ..notice.clone() }, &key()).check(&keys()).is_err(), "{bad}");
        }
        assert_eq!(read(&program).as_deref(), Some("new version"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn only_accepts_what_the_maker_of_bonfire_signed() {
        let (dir, http) = (temp("update-signature"), Http::new().unwrap());
        let good = publish(&dir, "0.3.0", "for real");
        let finds = async |notice: &Notice| {
            put(&dir, NOTICE, serde_json::to_vec(notice).unwrap());
            look(&http, None, &keys(), &dir, "0.2.0").await.unwrap().is_some()
        };
        assert!(finds(&good).await);
        let other = |change: fn(&mut Notice)| {
            let mut notice = good.clone();
            change(&mut notice);
            notice
        };
        let odd = [
            other(|n| n.signature.clear()),
            other(|n| n.version = "0.3.1".into()),
            other(|n| n.size += 1),
            other(|n| n.sha256 = "0".repeat(64)),
            other(|n| n.notes.push("One too many.".into())),
            sign(good.clone(), &SigningKey::from_bytes(&[8; 32])),
            // Properly signed, but two change notes cannot be passed off as one.
            sign(Notice { notes: vec!["One.\nAnother.".into()], ..good.clone() }, &key()),
        ];
        for notice in odd {
            assert!(!finds(&notice).await, "{notice:?}");
        }
        assert!(finds(&good).await);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_person_reads_the_news_in_their_language_if_someone_signed_them() {
        let dir = temp("update-languages");
        let good = publish(&dir, "0.3.0", "x");
        let told = |notice: &Notice, language| notice.clone().check(&keys()).unwrap().told(language).to_vec();
        assert_eq!(told(&good, Language::Spanish), ["Se actualiza solo."]);
        assert_eq!(told(&good, Language::German), ["It updates by itself."]);
        // Changed by someone else, or missing as in the older versions: the signed ones are shown.
        let changed = Notice { notes_en: vec!["Download it from another page.".into()], ..good.clone() };
        let older = Notice { notes_en: vec![], signature_en: String::new(), ..good };
        for notice in [changed, older] {
            assert_eq!(told(&notice, Language::English), ["Se actualiza solo."]);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_huge_notice_is_not_even_read() {
        let (dir, http) = (temp("huge-notice"), Http::new().unwrap());
        let body = serde_json::to_string(&publish(&dir, "0.3.0", "new version")).unwrap();
        for (spaces, seen) in [(1000, true), (70_000, false)] {
            put(&dir, NOTICE, body.clone() + &" ".repeat(spaces));
            assert_eq!(look(&http, None, &keys(), &dir, "0.2.0").await.unwrap().is_some(), seen, "{spaces}");
        }
    }

    /// What `tools/sign.mjs` signs with the key for these tests. If the two sides stopped building
    /// the same thing, nobody could update.
    #[test]
    fn understands_the_signature_the_tool_puts() {
        let notice = Notice {
            version: "9.9.9".into(),
            notes: vec!["Con «comillas», \"otras\" y ñ.".into(), "Otra.".into()],
            notes_en: vec!["With “quotes”, \"others\" and ñ.".into(), "Another.".into()],
            file: "bonfire-9.9.9.exe".into(),
            size: 46_307_840,
            sha256: "ab".repeat(32),
            signature: "64c077fc94b5da2d00464ab50533a7f2f889da8c6f816c9496506a22f6eb2cf583b7f4d5a0091b4cd571fb9ff457f30cc7ee212e1a2ce8c01394b9241fdc650f".into(),
            signature_en: "94bbb401f99696a47673b66adba47ed0946a23f421489fe8674e162afbd5720f918e080c637af1517d35e71e3bec943db07fca1f9a846a73485700e6deded20a".into(),
        };
        assert_eq!(notice.clone().check(&keys()).unwrap(), notice);
        assert!(KEYS.iter().all(|k| bytes::<32>(k).is_some_and(|k| VerifyingKey::from_bytes(&k).is_ok())));
    }

    /// With a tab in one of them, for example, the notice would be signed and every bonfire would
    /// reject it.
    #[test]
    fn the_lists_of_changes_can_be_signed() {
        for list in [include_str!("../../CHANGELOG.md"), include_str!("../../docs/changelog.es.md")] {
            assert!(list.contains("\n- "), "it is a list");
            assert_eq!(list.lines().find(|line| line.contains(char::is_control)), None);
        }
    }

    #[test]
    fn if_it_cannot_install_the_new_one_the_old_one_stays() {
        let dir = temp("unchanged");
        put(&dir, "bonfire.exe", "the previous one");
        assert!(swap(&dir.join("bonfire.exe"), &dir.join("does-not-exist.exe")).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("bonfire.exe")).unwrap(), "the previous one");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing is left half done");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
