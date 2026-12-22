//! CurseForge: pide una clave, que es personal y no se puede compartir. Por eso
//! la pone cada usuario en su bonfire y aquí no viene ninguna.

use super::{Detail, NO_KEY, PAGE, Project, Provider, Shop, Upload, local};
use crate::http::{Download, Hash, encode, site};
use crate::text;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::HashMap;

/// El número de Minecraft y el de la sección de modpacks.
const GAME: u32 = 432;
pub(super) const PACKS: u32 = 4471;
const PLUGINS: u32 = 5;
const REQUIRED: u32 = 3;
const LOADERS: [(&str, &str); 4] = [("Forge", "forge"), ("NeoForge", "neoforge"), ("Fabric", "fabric"), ("Quilt", "quilt")];

#[derive(Deserialize)]
struct Answer<T> {
    data: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mod {
    id: u64,
    slug: String,
    name: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    download_count: f64,
    class_id: Option<u32>,
    #[serde(default)]
    authors: Vec<Author>,
    logo: Option<Logo>,
    links: Option<Links>,
    date_modified: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct Author {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Logo {
    thumbnail_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Links {
    website_url: Option<String>,
    wiki_url: Option<String>,
    issues_url: Option<String>,
    source_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    id: u64,
    mod_id: u64,
    #[serde(default)]
    display_name: String,
    file_name: String,
    release_type: u32,
    #[serde(default)]
    hashes: Vec<Sum>,
    file_date: Option<DateTime<Utc>>,
    file_length: Option<u64>,
    download_url: Option<String>,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
    #[serde(default)]
    is_server_pack: Option<bool>,
    server_pack_file_id: Option<u64>,
}

#[derive(Deserialize)]
struct Sum {
    value: String,
    algo: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dependency {
    mod_id: u64,
    relation_type: u32,
}

impl From<Mod> for Project {
    fn from(found: Mod) -> Project {
        let kind = match found.class_id {
            Some(PACKS) => "modpacks",
            Some(PLUGINS) => "bukkit-plugins",
            _ => "mc-mods",
        };
        let page = found.links.and_then(|l| l.website_url).filter(|u| u.starts_with("https://www.curseforge.com/"));
        Project {
            provider: Provider::CurseForge,
            id: found.id.to_string(),
            page: page.unwrap_or_else(|| format!("https://www.curseforge.com/minecraft/{kind}/{}", encode(&found.slug))),
            slug: found.slug,
            title: found.name,
            summary: found.summary,
            author: found.authors.into_iter().next().map(|a| a.name).unwrap_or_default(),
            downloads: found.download_count as u64,
            icon: found.logo.and_then(|l| l.thumbnail_url).filter(|u| !u.is_empty()),
            updated: found.date_modified.map(local),
            friends: found.class_id != Some(PLUGINS),
        }
    }
}

impl File {
    /// `api` es el sitio que contestó: la clave solo va a él y a los suyos.
    fn upload(self, api: &str, key: &str) -> Upload {
        let says = |word: &str| self.game_versions.iter().any(|v| v.eq_ignore_ascii_case(word));
        let hash = self.hashes.iter().find(|h| h.algo == 1).map_or(Hash::Unknown, |h| Hash::Sha1(h.value.clone()));
        let file = self.download_url.filter(|u| !u.is_empty()).map(|url| Download {
            key: (is_theirs(&url) || site(&url) == site(api)).then(|| key.into()),
            ..Download::new(self.file_name.clone(), url, hash, self.file_length)
        });
        Upload {
            client_only: says("Client") && !says("Server"),
            loaders: LOADERS.iter().filter(|(name, _)| says(name)).map(|(_, id)| id.to_string()).collect(),
            id: self.id.to_string(),
            project: self.mod_id.to_string(),
            name: if self.display_name.is_empty() { self.file_name } else { self.display_name },
            date: self.file_date.map(local),
            testing: self.release_type != 1,
            games: self.game_versions.into_iter().filter(|v| v.starts_with(|c: char| c.is_ascii_digit())).collect(),
            file,
            needs: self.dependencies.into_iter().filter(|d| d.relation_type == REQUIRED).map(|d| d.mod_id.to_string()).collect(),
            server_pack: self.server_pack_file_id.filter(|id| *id != 0).map(|id| id.to_string()),
        }
    }
}

impl Shop<'_> {
    fn curseforge_key(&self) -> Result<&str> {
        self.key.context(NO_KEY)
    }

    /// Comprueba que la clave sirve, sin pedir nada más.
    pub async fn curseforge_check(&self) -> Result<()> {
        let url = format!("{}/v1/games/{GAME}", self.at.curseforge);
        self.http.json_with::<serde_json::Value>(&url, Some(self.curseforge_key()?)).await.map(|_| ())
    }

    pub(super) async fn curseforge_search(
        &self,
        class: u32,
        loader: Option<u32>,
        version: Option<&str>,
        text: &str,
        page: usize,
    ) -> Result<Vec<Project>> {
        let mut url = format!(
            "{}/v1/mods/search?gameId={GAME}&classId={class}&sortField=2&sortOrder=desc&pageSize={PAGE}&index={}",
            self.at.curseforge,
            page * PAGE
        );
        if let Some(version) = version {
            url += &format!("&gameVersion={}", encode(version));
        }
        if let Some(loader) = loader {
            url += &format!("&modLoaderType={loader}");
        }
        if !text.trim().is_empty() {
            url += &format!("&searchFilter={}", encode(text.trim()));
        }
        let found: Answer<Vec<Mod>> = self.http.json_with(&url, Some(self.curseforge_key()?)).await?;
        Ok(found.data.into_iter().map(Into::into).collect())
    }

    async fn curseforge_mod(&self, id: &str) -> Result<Mod> {
        let url = format!("{}/v1/mods/{id}", self.at.curseforge);
        Ok(self.http.json_with::<Answer<Mod>>(&url, Some(self.curseforge_key()?)).await?.data)
    }

    pub(super) async fn curseforge_project(&self, id: &str) -> Result<Project> {
        Ok(self.curseforge_mod(id).await?.into())
    }

    pub(super) async fn curseforge_detail(&self, id: &str) -> Result<Detail> {
        let url = format!("{}/v1/mods/{id}/description", self.at.curseforge);
        let key = Some(self.curseforge_key()?);
        let (found, body) = tokio::try_join!(self.curseforge_mod(id), self.http.json_with::<Answer<String>>(&url, key))?;
        let links = match found.links {
            Some(l) => vec![("Código", l.source_url), ("Ayuda", l.wiki_url), ("Fallos", l.issues_url)],
            None => vec![],
        };
        Ok(Detail { body: text::blocks(&body.data), links: text::safe_links(links) })
    }

    pub(super) async fn curseforge_uploads(&self, id: &str, loader: Option<u32>, version: Option<&str>) -> Result<Vec<Upload>> {
        let mut url = format!("{}/v1/mods/{id}/files?pageSize=50", self.at.curseforge);
        if let Some(version) = version {
            url += &format!("&gameVersion={}", encode(version));
        }
        if let Some(loader) = loader {
            url += &format!("&modLoaderType={loader}");
        }
        let key = self.curseforge_key()?;
        let found: Answer<Vec<File>> = self.http.json_with(&url, Some(key)).await?;
        Ok(found
            .data
            .into_iter()
            .filter(|f| f.is_server_pack != Some(true))
            .map(|f| f.upload(&self.at.curseforge, key))
            .collect())
    }

    pub(crate) async fn curseforge_files(&self, ids: &[String]) -> Result<Vec<Upload>> {
        let key = self.curseforge_key()?;
        let ids: Vec<u64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
        let mut found = vec![];
        for some in ids.chunks(500) {
            let url = format!("{}/v1/mods/files", self.at.curseforge);
            let body = serde_json::json!({ "fileIds": some });
            let files: Answer<Vec<File>> = self.http.post(&url, &body, Some(key)).await?;
            found.extend(files.data.into_iter().map(|f| f.upload(&self.at.curseforge, key)));
        }
        Ok(found)
    }

    pub(crate) async fn curseforge_projects(&self, ids: &[String]) -> Result<HashMap<String, Project>> {
        let key = self.curseforge_key()?;
        let ids: Vec<u64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
        let mut found = HashMap::new();
        for some in ids.chunks(500) {
            let url = format!("{}/v1/mods", self.at.curseforge);
            let mods: Answer<Vec<Mod>> = self.http.post(&url, &serde_json::json!({ "modIds": some }), Some(key)).await?;
            found.extend(mods.data.into_iter().map(|m| (m.id.to_string(), m.into())));
        }
        Ok(found)
    }

    pub(super) async fn curseforge_identify(&self, files: &[(usize, u32)]) -> Result<HashMap<usize, (Project, Upload)>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Matches {
            exact_matches: Vec<Match>,
        }
        #[derive(Deserialize)]
        struct Match {
            file: Marked,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Marked {
            file_fingerprint: u32,
            #[serde(flatten)]
            file: File,
        }
        let key = self.curseforge_key()?;
        let marks: Vec<u32> = files.iter().map(|(_, mark)| *mark).collect();
        let url = format!("{}/v1/fingerprints/{GAME}", self.at.curseforge);
        let answer: Answer<Matches> = self.http.post(&url, &serde_json::json!({ "fingerprints": marks }), Some(key)).await?;
        let found: Vec<(u32, Upload)> = answer
            .data
            .exact_matches
            .into_iter()
            .map(|m| (m.file.file_fingerprint, m.file.file.upload(&self.at.curseforge, key)))
            .collect();
        let projects = self.curseforge_projects(&found.iter().map(|(_, u)| u.project.clone()).collect::<Vec<_>>()).await?;
        let place = |mark: u32| files.iter().find(|(_, m)| *m == mark).map(|(i, _)| *i);
        Ok(found.into_iter().filter_map(|(m, u)| Some((place(m)?, (projects.get(&u.project)?.clone(), u)))).collect())
    }
}

/// La huella con la que CurseForge reconoce un archivo: MurmurHash2 de 32 bits
/// con semilla 1, sin contar los espacios ni los saltos de línea.
pub fn fingerprint(data: &[u8]) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let blank = |b: &u8| matches!(b, 9 | 10 | 13 | 32);
    let length = data.iter().filter(|b| !blank(b)).count() as u32;
    let (mut hash, mut word, mut shift) = (1 ^ length, 0u32, 0);
    for byte in data.iter().filter(|b| !blank(b)) {
        word |= u32::from(*byte) << shift;
        shift += 8;
        if shift == 32 {
            word = word.wrapping_mul(M);
            word ^= word >> 24;
            hash = hash.wrapping_mul(M) ^ word.wrapping_mul(M);
            (word, shift) = (0, 0);
        }
    }
    if shift > 0 {
        hash = (hash ^ word).wrapping_mul(M);
    }
    hash = (hash ^ (hash >> 13)).wrapping_mul(M);
    hash ^ (hash >> 15)
}

/// Las descargas y las imágenes salen de otro dominio del mismo sitio.
fn is_theirs(url: &str) -> bool {
    let host = site(url);
    ["curseforge.com", "forgecdn.net"].iter().any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La definición de siempre de MurmurHash2, con todos los bytes a mano.
    fn murmur(data: &[u8], seed: u32) -> u32 {
        let m = 0x5bd1_e995u32;
        let mut h = seed ^ data.len() as u32;
        let mut chunks = data.chunks_exact(4);
        for c in &mut chunks {
            let mut k = u32::from_le_bytes(c.try_into().unwrap()).wrapping_mul(m);
            k ^= k >> 24;
            h = h.wrapping_mul(m) ^ k.wrapping_mul(m);
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            for (i, b) in rest.iter().enumerate() {
                h ^= u32::from(*b) << (8 * i);
            }
            h = h.wrapping_mul(m);
        }
        h ^= h >> 13;
        h = h.wrapping_mul(m);
        h ^ (h >> 15)
    }

    #[test]
    fn la_huella_no_cuenta_los_espacios() {
        for text in ["", "a", "abc", "abcd", "abcde", "un archivo\r\ncon\tde todo ", "\n\n"] {
            let bare: Vec<u8> = text.bytes().filter(|b| ![9, 10, 13, 32].contains(b)).collect();
            assert_eq!(fingerprint(text.as_bytes()), murmur(&bare, 1), "{text:?}");
        }
        let binary: Vec<u8> = (0..=255).cycle().take(5000).collect();
        let bare: Vec<u8> = binary.iter().copied().filter(|b| ![9, 10, 13, 32].contains(b)).collect();
        assert_eq!(fingerprint(&binary), murmur(&bare, 1));
    }

    #[test]
    fn la_clave_solo_va_a_su_sitio() {
        assert!(is_theirs("https://edge.forgecdn.net/files/1/2/a.jar") && is_theirs("https://api.curseforge.com/v1"));
        assert!(!is_theirs("https://forgecdn.net.malo.com/a.jar") && !is_theirs("https://maloforgecdn.net/a"));
    }
}
