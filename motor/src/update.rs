//! Las versiones nuevas de bonfire: dónde se buscan y cómo se cambia el
//! programa sin volver a instalarlo.

use crate::engine::Engine;
use crate::files;
use crate::http::{Download, Hash, Http, Missing, Progress};
use crate::version::Version;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Dónde se anuncian por internet: la última que se publicó en GitHub. Mientras el
/// repositorio sea privado no hay nada ahí, y las que estén junto al programa se
/// encuentran igual.
pub const NEWS: &str = "https://github.com/feliivk/bonfire/releases/latest/download/novedades.json";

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

impl Notice {
    fn check(self) -> Result<Notice> {
        let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        ensure!(Version::parse(&self.version).is_some(), "El aviso de la versión nueva está dañado.");
        ensure!(self.file.ends_with(".exe") && self.file.chars().all(plain), "El aviso de la versión nueva está dañado.");
        ensure!(self.sha256.len() == 64, "El aviso de la versión nueva está dañado.");
        Ok(self)
    }

    fn newer(&self, than: &str) -> bool {
        Version::parse(&self.version) > Version::parse(than)
    }
}

/// Si lo trajo un navegador: Windows se lo apunta al lado. Cualquier página puede
/// dejar archivos en Descargas, y ahí suele estar bonfire.
fn brought(path: &Path) -> bool {
    let mut mark = path.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    cfg!(windows) && std::fs::File::open(mark).is_ok()
}

/// La que alguien dejó junto al programa.
fn beside(folder: &Path) -> Option<Notice> {
    let told = folder.join(NOTICE);
    let notice = files::read_json::<Notice>(&told).ok()??.check().ok()?;
    let program = folder.join(&notice.file);
    (program.is_file() && !brought(&told) && !brought(&program)).then_some(notice)
}

/// Busca junto al programa y en internet, y se queda con la más nueva.
pub async fn look(http: &Http, web: Option<&str>, folder: &Path, current: &str) -> Result<Option<Fresh>> {
    let mut found: Vec<Fresh> =
        beside(folder).map(|notice| Fresh { notice, from: From::Folder(folder.into()) }).into_iter().collect();
    let mut failed = None;
    if let Some(web) = web {
        match http.json::<Notice>(web).await.and_then(Notice::check) {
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
        look(&self.0.sources.http, self.0.sources.at.news.as_deref(), folder, VERSION).await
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
    use sha2::{Digest, Sha256};

    fn publish(dir: &Path, version: &str, body: &str) -> Notice {
        let file = format!("bonfire-{version}.exe");
        put(dir, &file, body);
        let notice = Notice {
            version: version.into(),
            notes: vec!["Se actualiza solo.".into()],
            file,
            size: body.len() as u64,
            sha256: hex(&Sha256::digest(body)),
        };
        put(dir, NOTICE, serde_json::to_vec(&notice).unwrap());
        notice
    }

    #[tokio::test]
    async fn encuentra_la_nueva_junto_al_programa_y_la_pone_en_su_lugar() {
        let dir = temp("actualizar");
        let (program, http) = (dir.join("bonfire.exe"), Http::new().unwrap());
        put(&dir, "bonfire.exe", "versión vieja");
        assert_eq!(look(&http, None, &dir, "0.2.0").await.unwrap(), None);
        let notice = publish(&dir, "0.3.0", "versión nueva");
        for same in ["0.3.0", "0.4.0"] {
            assert_eq!(look(&http, None, &dir, same).await.unwrap(), None, "{same}");
        }
        let fresh = look(&http, None, &dir, "0.2.0").await.unwrap().unwrap();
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
            assert!(Notice { file: bad.into(), ..notice.clone() }.check().is_err(), "{bad}");
        }
        assert_eq!(read(&program).as_deref(), Some("versión nueva"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn no_se_fia_de_lo_que_dejo_ahi_el_navegador() {
        let (dir, http) = (temp("actualizar-traido"), Http::new().unwrap());
        let notice = publish(&dir, "0.3.0", "de cualquiera");
        for file in [NOTICE, notice.file.as_str()] {
            let mark = format!("{file}:Zone.Identifier");
            put(&dir, &mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
            assert_eq!(look(&http, None, &dir, "0.2.0").await.unwrap(), None, "{file}");
            std::fs::remove_file(dir.join(mark)).unwrap();
        }
        assert!(look(&http, None, &dir, "0.2.0").await.unwrap().is_some());
        std::fs::remove_dir_all(&dir).unwrap();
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
