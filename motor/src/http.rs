//! Lo que bonfire pide a internet: listas en JSON y archivos comprobados.

use crate::files::WRITING;
use anyhow::{Context, Result, bail};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;

#[derive(Clone)]
pub struct Http(Client);

/// La huella que publica el sitio de origen.
#[derive(Clone, Debug, PartialEq)]
pub enum Hash {
    Sha1(String),
    Sha256(String),
    Sha512(String),
    /// El origen no publica ninguna; queda la protección de HTTPS.
    Unknown,
}

/// Un archivo de internet y cómo comprobar que llegó bien.
#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub name: String,
    pub url: String,
    pub hash: Hash,
    pub size: Option<u64>,
}

/// El sitio contestó, pero no tiene eso.
#[derive(Debug)]
pub struct Missing(String);

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} no tiene lo que se pidió.", self.0)
    }
}

impl std::error::Error for Missing {}

pub type Progress<'a> = &'a (dyn Fn(u64, Option<u64>) + Send + Sync);

enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
    Sha512(Sha512),
    None,
}

impl Hash {
    fn hasher(&self) -> Hasher {
        match self {
            Hash::Sha1(_) => Hasher::Sha1(Sha1::new()),
            Hash::Sha256(_) => Hasher::Sha256(Sha256::new()),
            Hash::Sha512(_) => Hasher::Sha512(Sha512::new()),
            Hash::Unknown => Hasher::None,
        }
    }

    fn matches(&self, hasher: Hasher) -> bool {
        let (expected, found) = match (self, hasher) {
            (Hash::Sha1(e), Hasher::Sha1(h)) => (e, hex(&h.finalize())),
            (Hash::Sha256(e), Hasher::Sha256(h)) => (e, hex(&h.finalize())),
            (Hash::Sha512(e), Hasher::Sha512(h)) => (e, hex(&h.finalize())),
            _ => return *self == Hash::Unknown,
        };
        expected.eq_ignore_ascii_case(&found)
    }

    /// Si un archivo que ya está en el disco es el que se espera.
    pub fn fits(&self, path: &Path) -> bool {
        let read = || -> std::io::Result<Hasher> {
            let (mut file, mut hasher) = (std::fs::File::open(path)?, self.hasher());
            let mut buffer = vec![0; 1 << 16];
            loop {
                match std::io::Read::read(&mut file, &mut buffer)? {
                    0 => return Ok(hasher),
                    n => hasher.update(&buffer[..n]),
                }
            }
        };
        *self != Hash::Unknown && read().is_ok_and(|h| self.matches(h))
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Hasher {
    fn update(&mut self, bytes: &[u8]) {
        match self {
            Hasher::Sha1(h) => h.update(bytes),
            Hasher::Sha256(h) => h.update(bytes),
            Hasher::Sha512(h) => h.update(bytes),
            Hasher::None => {}
        }
    }
}

impl Download {
    pub fn new(name: impl Into<String>, url: impl Into<String>, hash: Hash, size: Option<u64>) -> Download {
        Download { name: name.into(), url: url.into(), hash, size }
    }
}

/// Solo lo que puede ir en una dirección sin cambiarla.
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn site(url: &str) -> &str {
    url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or(url)
}

/// Cuántos archivos se bajan a la vez en un lote.
const AT_ONCE: usize = 6;
/// Lo que se espera antes de cada reintento.
const WAITS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(4)];

impl Http {
    pub fn new() -> Result<Self> {
        // El otro proveedor exige un compilador de C para cada sistema. Falla
        // solo si ya había uno instalado, y entonces sirve ese.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = Client::builder()
            .user_agent(concat!("bonfire/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Http(client))
    }

    async fn ask(&self, request: RequestBuilder, url: &str) -> Result<Response> {
        let host = site(url);
        let answer = request.header(ACCEPT, "*/*").send().await;
        let answer = answer.with_context(|| format!("No se pudo llegar a {host}. Comprueba tu conexión a internet."))?;
        match answer.status() {
            s if s.is_success() => Ok(answer),
            StatusCode::NOT_FOUND => Err(Missing(host.into()).into()),
            StatusCode::TOO_MANY_REQUESTS => bail!("{host} pide esperar un poco antes de seguir. Prueba en un minuto."),
            s => bail!("{host} contestó con un error ({}). Prueba más tarde.", s.as_u16()),
        }
    }

    pub async fn bytes(&self, url: &str) -> Result<Vec<u8>> {
        let answer = self.ask(self.0.get(url), url).await?;
        Ok(answer.bytes().await.with_context(|| format!("Se cortó la respuesta de {}.", site(url)))?.into())
    }

    pub async fn text(&self, url: &str) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(url).await?).into_owned())
    }

    pub async fn json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        understand(url, &self.bytes(url).await?)
    }

    /// Pregunta por muchas cosas a la vez; no cambia nada en el otro lado.
    pub async fn post<T: DeserializeOwned>(&self, url: &str, body: &impl Serialize) -> Result<T> {
        let request = self.0.post(url).header(CONTENT_TYPE, "application/json").body(serde_json::to_vec(body)?);
        let answer = self.ask(request, url).await?;
        let body = answer.bytes().await.with_context(|| format!("Se cortó la respuesta de {}.", site(url)))?;
        understand(url, &body)
    }

    /// Descarga a `dest`. El archivo solo aparece allí si está completo y su
    /// huella coincide.
    pub async fn download(&self, what: &Download, dest: &Path, progress: Progress<'_>) -> Result<()> {
        let mut answer = self.ask(self.0.get(&what.url), &what.url).await?;
        let total = answer.content_length().or(what.size);
        if let Some(dir) = dest.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let part = dest.with_added_extension(WRITING);
        let mut file =
            tokio::fs::File::create(&part).await.with_context(|| format!("No se pudo escribir en {}", part.display()))?;
        let mut hasher = what.hash.hasher();
        let mut done = 0;
        progress(0, total);
        while let Some(chunk) = answer.chunk().await.with_context(|| format!("Se cortó la descarga de {}.", site(&what.url)))? {
            hasher.update(&chunk);
            file.write_all(&chunk).await.context("No se pudo guardar la descarga. ¿Queda espacio en el disco?")?;
            done += chunk.len() as u64;
            progress(done, total);
        }
        file.flush().await?;
        drop(file);
        // Sin huella, al menos que no falte ni sobre nada.
        let whole = what.hash != Hash::Unknown || what.size.is_none_or(|size| size == done);
        if !whole || !what.hash.matches(hasher) {
            let _ = tokio::fs::remove_file(&part).await;
            bail!("La descarga de {} llegó dañada. Vuelve a intentarlo.", site(&what.url));
        }
        tokio::fs::rename(&part, dest).await?;
        Ok(())
    }

    /// Descarga un lote, varios a la vez y con reintentos. Lo que ya está y
    /// coincide no se baja otra vez, así que se puede retomar.
    pub async fn download_all(&self, items: Vec<(Download, PathBuf)>, progress: Progress<'_>) -> Result<()> {
        let total: u64 = items.iter().filter_map(|(d, _)| d.size).sum();
        let (done, slots) = (Arc::new(AtomicU64::new(0)), Arc::new(Semaphore::new(AT_ONCE)));
        let mut tasks = JoinSet::<Result<()>>::new();
        for (what, dest) in items {
            let (http, done, slots) = (self.clone(), done.clone(), slots.clone());
            tasks.spawn(async move {
                let _slot = slots.acquire().await?;
                let (hash, path) = (what.hash.clone(), dest.clone());
                if tokio::task::spawn_blocking(move || hash.fits(&path)).await? {
                    done.fetch_add(what.size.unwrap_or(0), Ordering::Relaxed);
                    return Ok(());
                }
                let mut waits = WAITS.iter();
                loop {
                    let seen = AtomicU64::new(0);
                    let step = |now: u64, _: Option<u64>| {
                        done.fetch_add(now - seen.swap(now, Ordering::Relaxed), Ordering::Relaxed);
                    };
                    match http.download(&what, &dest, &step).await {
                        Ok(()) => return Ok(()),
                        Err(e) => {
                            done.fetch_sub(seen.load(Ordering::Relaxed), Ordering::Relaxed);
                            match waits.next() {
                                Some(wait) => sleep(*wait).await,
                                None => return Err(e.context(format!("No se pudo descargar {}", what.name))),
                            }
                        }
                    }
                }
            });
        }
        let total = (total > 0).then_some(total);
        let mut every = tokio::time::interval(Duration::from_millis(200));
        loop {
            tokio::select! {
                finished = tasks.join_next() => match finished {
                    // Al salir con un error, el resto del lote se cancela.
                    Some(result) => result??,
                    None => break,
                },
                _ = every.tick() => progress(done.load(Ordering::Relaxed), total),
            }
        }
        progress(done.load(Ordering::Relaxed), total);
        Ok(())
    }
}

fn understand<T: DeserializeOwned>(url: &str, body: &[u8]) -> Result<T> {
    serde_json::from_slice(body).with_context(|| format!("{} contestó algo que bonfire no entiende.", site(url)))
}
