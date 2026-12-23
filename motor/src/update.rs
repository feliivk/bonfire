//! Las versiones nuevas de bonfire: dónde se buscan y cómo se cambia el
//! programa sin volver a instalarlo.

use crate::engine::Engine;
use crate::files;
use crate::http::{Download, Hash, Http, Missing, Progress};
use crate::version::Version;
use anyhow::{Context, Result, ensure};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Dónde se anuncian por internet: la última que se publicó en GitHub. Las que estén
/// junto al programa se encuentran igual, también sin conexión.
pub const NEWS: &str = "https://github.com/feliivk/bonfire/releases/latest/download/novedades.json";

/// Dónde se descarga a mano.
pub const PAGE: &str = "https://github.com/feliivk/bonfire/releases/latest";

/// Dónde está el código. La licencia pide decírselo a quien usa el programa.
pub const CODE: &str = "https://github.com/feliivk/bonfire";

/// Con qué claves se firma una versión. La otra mitad de cada una está en el PC de
/// quien publica y no pasa por GitHub: quien entrara en esa cuenta podría cambiar los
/// archivos, pero no firmarlos. Son una lista para poder cambiarla sin dejar a nadie
/// atrás: una versión firmada con la de ahora trae la siguiente.
pub const KEYS: [&str; 1] = ["f7dec73ec80c5b90d5595bf3a55d57de983c2da17724c5623e189b63a233b897"];

/// La versión de este programa.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Lo que cuenta una versión publicada. Va en un archivo junto a ella.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub version: String,
    #[serde(default)]
    pub notes: Vec<String>,
    /// El nombre del programa, que está en el mismo sitio que este aviso.
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// De todo lo de arriba. La pone `herramientas/firma.mjs`.
    #[serde(default)]
    pub signature: String,
}

pub const NOTICE: &str = "novedades.json";

/// Una versión más nueva que esta.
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
    /// Lo que se firma: todo lo que cuenta, una cosa por línea y en este orden.
    fn signed(&self) -> String {
        let size = self.size.to_string();
        let head = ["bonfire", &self.version, &self.file, &size, &self.sha256];
        head.into_iter().chain(self.notes.iter().map(String::as_str)).collect::<Vec<_>>().join("\n")
    }

    fn signed_by(&self, key: &str) -> bool {
        let (Some(key), Some(signature)) = (bytes(key), bytes(&self.signature)) else { return false };
        VerifyingKey::from_bytes(&key)
            .is_ok_and(|key| key.verify_strict(self.signed().as_bytes(), &Signature::from_bytes(&signature)).is_ok())
    }

    fn check(self, keys: &[String]) -> Result<Notice> {
        let plain = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        let sound = Version::parse(&self.version).is_some()
            && [&self.version, &self.file, &self.sha256].into_iter().all(|t| plain(t))
            && self.file.ends_with(".exe")
            && self.sha256.len() == 64
            // Un salto de línea dejaría pasar una novedad por otra cosa.
            && !self.notes.iter().any(|n| n.contains(char::is_control));
        ensure!(sound, "El aviso de la versión nueva está dañado.");
        ensure!(
            keys.iter().any(|key| self.signed_by(key)),
            "La versión nueva no lleva la firma de bonfire, así que no se toca nada."
        );
        Ok(self)
    }

    fn newer(&self, than: &str) -> bool {
        Version::parse(&self.version) > Version::parse(than)
    }
}

/// Ningún aviso es tan grande, y se lee entero antes de poder mirar su firma.
const LONGEST: u64 = 64 * 1024;

/// La que alguien dejó junto al programa. Ahí suele haber cosas traídas por el
/// navegador, y da igual de dónde vengan: cuenta quién las firmó.
fn beside(folder: &Path, keys: &[String]) -> Option<Notice> {
    let path = folder.join(NOTICE);
    if path.metadata().ok()?.len() > LONGEST {
        return None;
    }
    let notice = files::read_json::<Notice>(&path).ok()??.check(keys).ok()?;
    folder.join(&notice.file).is_file().then_some(notice)
}

/// Busca junto al programa y en internet, y se queda con la más nueva.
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
            // Todavía no se publicó ninguna ahí.
            Err(e) if e.is::<Missing>() => {}
            Err(e) => failed = Some(e),
        }
    }
    let best = found.into_iter().filter(|f| f.notice.newer(current)).max_by_key(|f| Version::parse(&f.notice.version));
    match (best, failed) {
        (Some(best), _) => Ok(Some(best)),
        (None, Some(e)) => Err(e.context("No se pudo mirar si hay una versión nueva")),
        (None, None) => Ok(None),
    }
}

/// La trae y comprueba que llegó tal como se publicó.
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
                    anyhow::bail!("El programa nuevo está dañado, así que no se cambió nada.");
                }
                Ok(())
            })
            .await?
        }
        From::Web(base) => {
            let name = format!("bonfire {}", notice.version);
            let download = Download::new(name, format!("{base}/{}", notice.file), hash, Some(notice.size));
            http.download(&download, target, progress).await
        }
    }
}

/// Donde queda la versión de antes hasta que la nueva demuestra que funciona.
pub fn aside(program: &Path) -> PathBuf {
    program.with_added_extension("viejo")
}

fn ready(program: &Path) -> PathBuf {
    program.with_added_extension("nuevo")
}

/// Pone el programa nuevo en el lugar del que está abierto. Windows no deja
/// borrar un programa en marcha, pero sí cambiarle el nombre.
pub fn swap(program: &Path, fresh: &Path) -> Result<()> {
    let (old, new) = (aside(program), ready(program));
    // Primero entero y a su lado, porque puede venir de otro disco: si se corta
    // la luz mientras se copia, la de antes sigue en su sitio.
    let placed = std::fs::copy(fresh, &new).and_then(|_| files::flush(&new)).and_then(|()| {
        let _ = std::fs::remove_file(&old);
        std::fs::rename(program, &old)
    });
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&new);
        return Err(e)
            .context("Windows no deja cambiar el programa. Muévelo a una carpeta tuya, como Documentos, y vuelve a intentarlo.");
    }
    if let Err(e) = std::fs::rename(&new, program) {
        let _ = std::fs::remove_file(&new);
        back(program)?;
        return Err(e).context("No se pudo poner la versión nueva. Sigue la que tenías.");
    }
    let _ = std::fs::remove_file(fresh);
    Ok(())
}

/// Vuelve a la versión de antes.
pub fn back(program: &Path) -> Result<()> {
    let old = aside(program);
    ensure!(old.is_file(), "La versión de antes ya no está.");
    let _ = std::fs::remove_file(program);
    std::fs::rename(&old, program).with_context(|| format!("El programa quedó con el nombre {}", old.display()))
}

/// Borra la versión de antes. Se llama cuando esta ya abrió su ventana.
pub fn tidy(program: &Path) {
    for left in [aside(program), ready(program)] {
        let _ = std::fs::remove_file(left);
    }
}

/// Espera a que se cierre el programa que pidió abrir este.
pub fn wait_for(pid: u32, limit: Duration) {
    let until = Instant::now() + limit;
    while crate::run::started(pid).is_some() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
}

impl Engine {
    /// Si hay una versión más nueva que esta. `program` es este programa.
    pub async fn look_for_update(&self, program: &Path) -> Result<Option<Fresh>> {
        let folder = program.parent().context("El programa no está en ninguna carpeta.")?;
        let at = &self.0.sources.at;
        look(&self.0.sources.http, at.news.as_deref(), &at.keys, folder, VERSION).await
    }

    /// La trae y la deja lista para la próxima vez que se abra.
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
        notice.signature = hex(&key.sign(notice.signed().as_bytes()).to_bytes());
        notice
    }

    fn publish(dir: &Path, version: &str, body: &str) -> Notice {
        let file = format!("bonfire-{version}.exe");
        put(dir, &file, body);
        let notice = Notice {
            version: version.into(),
            notes: vec!["Se actualiza solo.".into()],
            file,
            size: body.len() as u64,
            sha256: hex(&Sha256::digest(body)),
            signature: String::new(),
        };
        let notice = sign(notice, &key());
        put(dir, NOTICE, serde_json::to_vec(&notice).unwrap());
        notice
    }

    #[tokio::test]
    async fn encuentra_la_nueva_junto_al_programa_y_la_pone_en_su_lugar() {
        let dir = temp("actualizar");
        let (program, http) = (dir.join("bonfire.exe"), Http::new().unwrap());
        put(&dir, "bonfire.exe", "versión vieja");
        assert_eq!(look(&http, None, &keys(), &dir, "0.2.0").await.unwrap(), None);
        let notice = publish(&dir, "0.3.0", "versión nueva");
        for same in ["0.3.0", "0.4.0"] {
            assert_eq!(look(&http, None, &keys(), &dir, same).await.unwrap(), None, "{same}");
        }
        let fresh = look(&http, None, &keys(), &dir, "0.2.0").await.unwrap().unwrap();
        assert_eq!(fresh.notice, notice);

        let target = dir.join("descargas/bonfire-0.3.0.exe");
        fetch(&http, &fresh, &target, &|_, _| {}).await.unwrap();
        swap(&program, &target).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        assert_eq!(read(&program).as_deref(), Some("versión nueva"));
        assert_eq!(read(&aside(&program)).as_deref(), Some("versión vieja"));
        // Si la nueva no abre, se puede volver.
        back(&program).unwrap();
        assert_eq!(read(&program).as_deref(), Some("versión vieja"));
        assert!(back(&program).is_err() && program.exists(), "sin la de antes no se borra la que hay");
        fetch(&http, &fresh, &target, &|_, _| {}).await.unwrap();
        swap(&program, &target).unwrap();
        tidy(&program);
        assert!(!aside(&program).exists() && !ready(&program).exists() && !target.exists());

        // Con el programa dañado, o un aviso raro, no se cambia nada.
        put(&dir, "bonfire-0.3.0.exe", "otra cosa");
        assert!(fetch(&http, &fresh, &target, &|_, _| {}).await.is_err() && !target.exists());
        for bad in ["../bonfire.exe", "C:\\x.exe", "bonfire.bat"] {
            assert!(sign(Notice { file: bad.into(), ..notice.clone() }, &key()).check(&keys()).is_err(), "{bad}");
        }
        assert_eq!(read(&program).as_deref(), Some("versión nueva"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn solo_acepta_lo_que_firmo_quien_hace_bonfire() {
        let (dir, http) = (temp("actualizar-firma"), Http::new().unwrap());
        let good = publish(&dir, "0.3.0", "de verdad");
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
            other(|n| n.notes.push("Una de más.".into())),
            sign(good.clone(), &SigningKey::from_bytes(&[8; 32])),
            // Bien firmada, pero dos novedades no se pueden hacer pasar por una.
            sign(Notice { notes: vec!["Una.\nOtra.".into()], ..good.clone() }, &key()),
        ];
        for notice in odd {
            assert!(!finds(&notice).await, "{notice:?}");
        }
        assert!(finds(&good).await);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Lo que firma `herramientas/firma.mjs` con la clave de estas pruebas. Si las dos
    /// partes dejaran de armar lo mismo, nadie podría actualizarse.
    #[tokio::test]
    async fn un_aviso_enorme_ni_se_lee() {
        let (dir, http) = (temp("aviso-enorme"), Http::new().unwrap());
        let body = serde_json::to_string(&publish(&dir, "0.3.0", "versión nueva")).unwrap();
        for (spaces, seen) in [(1000, true), (70_000, false)] {
            put(&dir, NOTICE, body.clone() + &" ".repeat(spaces));
            assert_eq!(look(&http, None, &keys(), &dir, "0.2.0").await.unwrap().is_some(), seen, "{spaces}");
        }
    }

    #[test]
    fn entiende_la_firma_que_pone_la_herramienta() {
        let notice = Notice {
            version: "9.9.9".into(),
            notes: vec!["Con «comillas», \"otras\" y ñ.".into(), "Otra.".into()],
            file: "bonfire-9.9.9.exe".into(),
            size: 46_307_840,
            sha256: "ab".repeat(32),
            signature: "64c077fc94b5da2d00464ab50533a7f2f889da8c6f816c9496506a22f6eb2cf583b7f4d5a0091b4cd571fb9ff457f30cc7ee212e1a2ce8c01394b9241fdc650f".into(),
        };
        assert!(notice.check(&keys()).is_ok());
        assert!(KEYS.iter().all(|k| bytes::<32>(k).is_some_and(|k| VerifyingKey::from_bytes(&k).is_ok())));
    }

    #[test]
    fn si_no_puede_poner_la_nueva_sigue_la_de_antes() {
        let dir = temp("sin-cambiar");
        put(&dir, "bonfire.exe", "la de antes");
        assert!(swap(&dir.join("bonfire.exe"), &dir.join("no-existe.exe")).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("bonfire.exe")).unwrap(), "la de antes");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no queda nada a medias");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
