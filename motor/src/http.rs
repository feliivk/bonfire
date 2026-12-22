//! Lo que bonfire pide a internet: listas en JSON y archivos comprobados.

use crate::files::WRITING;
use anyhow::{Context, Result, bail, ensure};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder, Response, StatusCode, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;

#[derive(Clone)]
pub struct Http {
    client: Client,
    /// Cada cuánto se mira si una descarga avanza.
    pulse: Duration,
}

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
/// Lo más que se lee de una respuesta que va entera a la memoria, como una lista.
const ANSWER: usize = 32 << 20;
/// Lo más que se baja cuando nadie dijo cuánto es.
const UNTOLD: u64 = 2 << 30;
/// Lo menos que tiene que llegar entre una mirada y la siguiente.
const TRICKLE: u64 = 64 << 10;
/// Lo que se espera antes de cada reintento.
const WAITS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(4)];

/// Una página segura no puede mandar a otra que no lo es: por el camino podrían
/// cambiar lo que se baja, y a veces no hay huella con la que darse cuenta.
fn falls(from: &Url, to: &Url) -> bool {
    from.scheme() == "https" && to.scheme() != "https"
}

fn redirects() -> Policy {
    Policy::custom(|hop| {
        let before = hop.previous();
        let (lost, fell) = (before.len() > 10, before.last().is_some_and(|from| falls(from, hop.url())));
        match (lost, fell) {
            (true, _) => hop.error("La página da demasiadas vueltas."),
            (_, true) => hop.error("La página manda a otra sin cifrar."),
            _ => hop.follow(),
        }
    })
}

/// Lo que se está bajando. Si no llega a terminar, por lo que sea, se borra.
struct Half(PathBuf);

impl Drop for Half {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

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
            .redirect(redirects())
            .build()?;
        Ok(Http { client, pulse: Duration::from_secs(60) })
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
        whole(self.ask(self.client.get(url), url).await?, url).await
    }

    pub async fn text(&self, url: &str) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(url).await?).into_owned())
    }

    pub async fn json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        understand(url, &self.bytes(url).await?)
    }

    /// Pregunta por muchas cosas a la vez; no cambia nada en el otro lado.
    pub async fn post<T: DeserializeOwned>(&self, url: &str, body: &impl Serialize) -> Result<T> {
        let request = self.client.post(url).header(CONTENT_TYPE, "application/json").body(serde_json::to_vec(body)?);
        understand(url, &whole(self.ask(request, url).await?, url).await?)
    }

    /// Descarga a `dest`. El archivo solo aparece allí si está completo y su
    /// huella coincide.
    pub async fn download(&self, what: &Download, dest: &Path, progress: Progress<'_>) -> Result<()> {
        if let Some(dir) = dest.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let part = Half(dest.with_added_extension(WRITING));
        self.receive(what, &part.0, progress).await?;
        tokio::fs::rename(&part.0, dest).await?;
        Ok(())
    }

    async fn receive(&self, what: &Download, part: &Path, progress: Progress<'_>) -> Result<()> {
        let (mut answer, host) = (self.ask(self.client.get(&what.url), &what.url).await?, site(&what.url));
        let total = answer.content_length().or(what.size);
        // Un poco más se perdona: hay modpacks que cuentan mal lo que ocupa.
        let most = what.size.filter(|size| *size > 0).map_or(UNTOLD, |size| size.saturating_add(size / 10 + (1 << 20)));
        let mut file =
            tokio::fs::File::create(part).await.with_context(|| format!("No se pudo escribir en {}", part.display()))?;
        let mut hasher = what.hash.hasher();
        let (mut done, mut seen, mut since) = (0, 0, Instant::now());
        progress(0, total);
        while let Some(chunk) = answer.chunk().await.with_context(|| format!("Se cortó la descarga de {host}."))? {
            done += chunk.len() as u64;
            ensure!(done <= most, "{host} manda mucho más de lo que anunciaba, así que no se guardó.");
            if since.elapsed() >= self.pulse {
                ensure!(done - seen >= TRICKLE, "{host} casi no manda nada. Prueba más tarde.");
                (seen, since) = (done, Instant::now());
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await.context("No se pudo guardar la descarga. ¿Queda espacio en el disco?")?;
            progress(done, total);
        }
        file.flush().await?;
        drop(file);
        // Sin huella, al menos que no falte ni sobre nada.
        let whole = what.hash != Hash::Unknown || what.size.is_none_or(|size| size == done);
        ensure!(whole && what.hash.matches(hasher), "La descarga de {host} llegó dañada. Vuelve a intentarlo.");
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

async fn whole(mut answer: Response, url: &str) -> Result<Vec<u8>> {
    let mut all = vec![];
    while let Some(chunk) = answer.chunk().await.with_context(|| format!("Se cortó la respuesta de {}.", site(url)))? {
        all.extend_from_slice(&chunk);
        ensure!(all.len() <= ANSWER, "{} contestó algo demasiado grande.", site(url));
    }
    Ok(all)
}

fn understand<T: DeserializeOwned>(url: &str, body: &[u8]) -> Result<T> {
    serde_json::from_slice(body).with_context(|| format!("{} contestó algo que bonfire no entiende.", site(url)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::temp;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    /// Un sitio que manda trozos de `size` bytes, con una pausa entre ellos.
    async fn site_of(size: usize, times: usize, pause: Duration) -> String {
        let door = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/algo", door.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut who, _) = door.accept().await.unwrap();
            let _ = who.read(&mut [0; 4096]).await;
            who.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n").await.unwrap();
            for _ in 0..times {
                if who.write_all(&vec![b'x'; size]).await.is_err() {
                    return;
                }
                sleep(pause).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn una_descarga_que_no_es_lo_que_decia_no_deja_nada() {
        let (dir, http) = (temp("descarga-rara"), Http { pulse: Duration::from_millis(200), ..Http::new().unwrap() });
        let none = Duration::ZERO;
        // Dice mil bytes y manda ocho megas.
        let url = site_of(1 << 20, 8, none).await;
        let much = Download::new("mucho", url, Hash::Unknown, Some(1000));
        // Manda un byte de vez en cuando y no acaba nunca.
        let url = site_of(1, 10_000, Duration::from_millis(20)).await;
        let slow = Download::new("lento", url, Hash::Unknown, None);
        for (what, says) in [(much, "más de lo que anunciaba"), (slow, "casi no manda nada")] {
            let error = http.download(&what, &dir.join(&what.name), &|_, _| {}).await.unwrap_err();
            assert!(format!("{error:#}").contains(says), "{error:#}");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "{} dejó algo", what.name);
        }
        let error = http.bytes(&site_of(1 << 20, 40, none).await).await.unwrap_err();
        assert!(error.to_string().contains("demasiado grande"), "{error:#}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn de_una_pagina_segura_no_se_pasa_a_otra_sin_cifrar() {
        let url = |text: &str| Url::parse(text).unwrap();
        assert!(falls(&url("https://a.com/x"), &url("http://a.com/x")));
        assert!(!falls(&url("https://a.com/x"), &url("https://b.com/y")));
        assert!(!falls(&url("http://127.0.0.1/x"), &url("http://127.0.0.1/y")), "las pruebas van sin cifrar");
    }
}
