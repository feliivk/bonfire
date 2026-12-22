//! Lo que Fogata pide a internet: listas en JSON y archivos comprobados.

use anyhow::{Context, Result, bail};
use reqwest::{Client, Response, StatusCode};
use serde::de::DeserializeOwned;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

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
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let (expected, found) = match (self, hasher) {
            (Hash::Sha1(e), Hasher::Sha1(h)) => (e, hex(&h.finalize())),
            (Hash::Sha256(e), Hasher::Sha256(h)) => (e, hex(&h.finalize())),
            (Hash::Sha512(e), Hasher::Sha512(h)) => (e, hex(&h.finalize())),
            _ => return *self == Hash::Unknown,
        };
        expected.eq_ignore_ascii_case(&found)
    }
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

fn site(url: &str) -> &str {
    url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or(url)
}

impl Http {
    pub fn new() -> Result<Self> {
        // El otro proveedor exige un compilador de C para cada sistema. Falla
        // solo si ya había uno instalado, y entonces sirve ese.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = Client::builder()
            .user_agent("Fogata/0.1")
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Http(client))
    }

    async fn get(&self, url: &str) -> Result<Response> {
        let host = site(url);
        let answer = self
            .0
            .get(url)
            .send()
            .await
            .with_context(|| format!("No se pudo llegar a {host}. Comprueba tu conexión a internet."))?;
        match answer.status() {
            s if s.is_success() => Ok(answer),
            StatusCode::NOT_FOUND => bail!("{host} no tiene lo que se pidió."),
            StatusCode::TOO_MANY_REQUESTS => bail!("{host} pide esperar un poco antes de seguir. Prueba en un minuto."),
            s => bail!("{host} contestó con un error ({}). Prueba más tarde.", s.as_u16()),
        }
    }

    pub async fn json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        let host = site(url);
        let body = self.get(url).await?.bytes().await.with_context(|| format!("Se cortó la respuesta de {host}."))?;
        serde_json::from_slice(&body).with_context(|| format!("{host} contestó algo que Fogata no entiende."))
    }

    /// Descarga a `dest`. El archivo solo aparece allí si está completo y su
    /// huella coincide.
    pub async fn download(
        &self,
        url: &str,
        dest: &Path,
        hash: &Hash,
        progress: &(dyn Fn(u64, Option<u64>) + Sync),
    ) -> Result<()> {
        let mut answer = self.get(url).await?;
        let total = answer.content_length();
        if let Some(dir) = dest.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let part = dest.with_added_extension("parte");
        let mut file =
            tokio::fs::File::create(&part).await.with_context(|| format!("No se pudo escribir en {}", part.display()))?;
        let mut hasher = hash.hasher();
        let mut done = 0;
        progress(0, total);
        while let Some(chunk) = answer.chunk().await.with_context(|| format!("Se cortó la descarga de {}.", site(url)))? {
            hasher.update(&chunk);
            file.write_all(&chunk).await.context("No se pudo guardar la descarga. ¿Queda espacio en el disco?")?;
            done += chunk.len() as u64;
            progress(done, total);
        }
        file.flush().await?;
        drop(file);
        if !hash.matches(hasher) {
            let _ = tokio::fs::remove_file(&part).await;
            bail!("La descarga de {} llegó dañada. Vuelve a intentarlo.", site(url));
        }
        tokio::fs::rename(&part, dest).await?;
        Ok(())
    }
}
