//! Modpacks: la lista de mods que trae cada formato y cómo se montan en un
//! servidor.

use crate::addons::{self, Installed};
use crate::detect::{Found, Shape, pretty};
use crate::engine::Engine;
use crate::files::inside;
use crate::http::{Download, Hash, site};
use crate::jar;
use crate::profile::{Profile, Source};
use crate::providers::{Provider, Shop};
use crate::server::{Advanced, Server, usual_world};
use crate::tree::Tree;
use crate::version::Version;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Un modpack ya leído.
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    pub provider: Provider,
    pub title: String,
    pub release: String,
    pub version: String,
    source: Source,
    loader: Option<String>,
    files: Wanted,
    /// Las carpetas que se copian encima, en orden.
    overrides: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Wanted {
    /// Dónde va cada archivo y de dónde sale.
    Modrinth(Vec<(String, Download)>),
    /// Los números de los archivos en CurseForge.
    CurseForge(Vec<String>),
}

/// Los sitios de donde un modpack de Modrinth puede traer archivos, según su
/// propia norma.
const HOSTS: [&str; 4] = ["cdn.modrinth.com", "github.com", "raw.githubusercontent.com", "gitlab.com"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    game: String,
    #[serde(default)]
    version_id: String,
    #[serde(default)]
    name: String,
    files: Vec<IndexFile>,
    dependencies: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexFile {
    path: String,
    hashes: IndexHashes,
    env: Option<IndexEnv>,
    downloads: Vec<String>,
    file_size: Option<u64>,
}

#[derive(Deserialize)]
struct IndexHashes {
    sha512: String,
}

#[derive(Deserialize)]
struct IndexEnv {
    #[serde(default)]
    server: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    minecraft: ManifestGame,
    #[serde(default)]
    manifest_type: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    files: Vec<ManifestFile>,
    #[serde(default = "usual_overrides")]
    overrides: String,
}

fn usual_overrides() -> String {
    "overrides".into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestGame {
    version: String,
    #[serde(default)]
    mod_loaders: Vec<ManifestLoader>,
}

#[derive(Deserialize)]
struct ManifestLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Deserialize)]
struct ManifestFile {
    #[serde(rename = "fileID")]
    file: u64,
}

const LOADERS: [(&str, Source); 4] =
    [("neoforge", Source::NeoForge), ("forge", Source::Forge), ("fabric-loader", Source::Fabric), ("fabric", Source::Fabric)];

fn no_quilt<'a>(mut names: impl Iterator<Item = &'a str>) -> Result<()> {
    ensure!(!names.any(|n| n.starts_with("quilt")), "Ese modpack usa Quilt, y bonfire todavía no sabe montarlo.");
    Ok(())
}

impl Index {
    fn target(&self) -> Result<(Source, String, Option<String>)> {
        ensure!(self.game == "minecraft", "Ese modpack no es de Minecraft.");
        no_quilt(self.dependencies.keys().map(String::as_str))?;
        let version = self.dependencies.get("minecraft").context("El modpack no dice para qué Minecraft es.")?;
        let found = LOADERS.iter().find_map(|(id, source)| Some((*source, self.dependencies.get(*id)?.clone())));
        Ok(match found {
            Some((source, loader)) => (source, version.clone(), Some(loader)),
            None => (Source::Mojang, version.clone(), None),
        })
    }
}

impl Manifest {
    fn target(&self) -> Result<(Source, String, Option<String>)> {
        no_quilt(self.minecraft.mod_loaders.iter().map(|l| l.id.as_str()))?;
        let loaders = &self.minecraft.mod_loaders;
        let main = loaders.iter().find(|l| l.primary).or(loaders.first());
        let version = self.minecraft.version.clone();
        let Some(main) = main else { return Ok((Source::Mojang, version, None)) };
        // `forge-47.4.0`, o `neoforge-1.20.1-47.1.106` en los más antiguos.
        for (id, source) in LOADERS {
            if let Some(loader) = main.id.strip_prefix(id).and_then(|l| l.strip_prefix('-')) {
                let loader = loader.strip_prefix(&format!("{version}-")).unwrap_or(loader);
                return Ok((source, version, Some(loader.into())));
            }
        }
        bail!("bonfire no conoce el cargador de mods «{}» que pide ese modpack.", main.id)
    }
}

const INDEX: &str = "modrinth.index.json";
const MANIFEST: &str = "manifest.json";

fn index(tree: &Tree) -> Result<Option<Index>> {
    let Some(raw) = tree.bytes(INDEX, 32 << 20) else { return Ok(None) };
    serde_json::from_slice(&raw).map(Some).context("La lista de mods de ese modpack está dañada.")
}

/// Muchos programas llaman `manifest.json` a otras cosas.
fn manifest(tree: &Tree) -> Option<Manifest> {
    let found: Manifest = serde_json::from_slice(&tree.bytes(MANIFEST, 32 << 20)?).ok()?;
    (found.manifest_type == "minecraftModpack" || !found.files.is_empty()).then_some(found)
}

/// Un servidor ya montado puede conservar la lista del modpack del que salió:
/// sirve para saber sus versiones, no para montarlo otra vez.
pub(crate) fn told(tree: &Tree) -> Option<(Source, String, Option<String>)> {
    match index(tree) {
        Ok(Some(index)) => index.target().ok(),
        _ => manifest(tree)?.target().ok(),
    }
}

pub(crate) fn read(tree: &Tree) -> Result<Option<Pack>> {
    let mounted = tree.has("server.properties") || tree.under("mods").any(|f| f.ends_with(".jar"));
    if mounted {
        return Ok(None);
    }
    if let Some(index) = index(tree)? {
        let (source, version, loader) = index.target()?;
        let files = index.files.into_iter().filter(|f| f.env.as_ref().is_none_or(|e| e.server != "unsupported"));
        let files = files.filter_map(|f| {
            let url = f.downloads.into_iter().find(|u| u.starts_with("http"))?;
            let name = f.path.rsplit('/').next().unwrap_or(&f.path).to_string();
            Some((f.path, Download::new(name, url, Hash::Sha512(f.hashes.sha512), f.file_size)))
        });
        return Ok(Some(Pack {
            provider: Provider::Modrinth,
            title: index.name,
            release: index.version_id,
            version,
            source,
            loader,
            files: Wanted::Modrinth(files.collect()),
            overrides: vec!["overrides".into(), "server-overrides".into()],
        }));
    }
    let Some(manifest) = manifest(tree) else { return Ok(None) };
    let (source, version, loader) = manifest.target()?;
    Ok(Some(Pack {
        provider: Provider::CurseForge,
        title: manifest.name,
        release: manifest.version,
        version,
        source,
        loader,
        files: Wanted::CurseForge(manifest.files.iter().map(|f| f.file.to_string()).collect()),
        overrides: vec![manifest.overrides],
    }))
}

impl Pack {
    fn count(&self) -> usize {
        match &self.files {
            Wanted::Modrinth(files) => files.len(),
            Wanted::CurseForge(files) => files.len(),
        }
    }

    /// Dónde acaba cada archivo de los que trae dentro.
    fn place(&self, name: &str) -> Option<String> {
        let rest = self.overrides.iter().find_map(|folder| name.strip_prefix(folder.as_str())?.strip_prefix('/'))?;
        Shape::Server.place(rest)
    }

    pub(crate) fn found(&self, path: &Path, tree: &Tree, game: &Profile) -> Result<Found> {
        let kind = game.kinds.iter().find(|k| k.source == self.source && !k.hidden);
        let kind = kind.with_context(|| format!("bonfire no sabe montar ese modpack de {}.", game.name))?;
        ensure!(
            Version::parse(&self.version).is_some_and(|v| v.within(Some(&kind.oldest), None)),
            "Ese modpack es para Minecraft {}, y con {} bonfire empieza en la {}.",
            self.version,
            kind.name,
            kind.oldest
        );
        let inside: u64 = tree.files.iter().filter(|(name, _)| self.place(name).is_some()).map(|(_, size)| size).sum();
        let outside: u64 = match &self.files {
            Wanted::Modrinth(files) => files.iter().filter_map(|(_, d)| d.size).sum(),
            Wanted::CurseForge(_) => 0,
        };
        let name = if self.title.trim().is_empty() { pretty(path) } else { self.title.trim().chars().take(32).collect() };
        Ok(Found {
            path: path.into(),
            shape: Shape::Pack,
            name: name.trim().into(),
            kind: kind.id.clone(),
            version: self.version.clone(),
            loader: self.loader.clone(),
            build: None,
            advanced: Advanced::default(),
            memory: None,
            world: usual_world(),
            has_world: false,
            settings: BTreeMap::new(),
            applied: BTreeMap::new(),
            port: None,
            lan: false,
            icon: tree.bytes("icon.png", 4 << 20),
            mods: self.count(),
            size: inside + outside,
            running: false,
            accepted: false,
            record: None,
        })
    }
}

/// Lo que se descargará y lo que se sabe de cada mod.
struct Plan {
    items: Vec<(Download, PathBuf)>,
    records: Vec<Installed>,
    missing: Vec<(String, String)>,
}

impl Engine {
    /// Descarga los mods de un modpack y copia encima su configuración.
    pub(crate) async fn unpack(&self, server: &Arc<Server>, tree: Tree, pack: Pack) -> Result<()> {
        let folder = self.kind(&server.record())?.addons.as_ref().map_or("mods".into(), |a| a.folder.clone());
        let plan = {
            let _working = self.work(server, "Preparando la lista de mods");
            self.plan(server, &pack, &folder).await?
        };
        let progress = self.progress(server, &format!("Descargando {} mods", plan.items.len()));
        self.0.sources.http.download_all(plan.items, &progress).await?;

        let root = server.files();
        let (dir, engine, one) = (root.join(&folder), self.clone(), server.clone());
        tokio::task::spawn_blocking(move || -> Result<()> {
            let _working = engine.work(&one, "Copiando la configuración del modpack");
            tree.copy(&root, &|name| pack.place(name), &|_| {})?;
            // Los que son solo para quien juega impiden que un servidor abra.
            for addon in addons::list(&dir, &[], &[]).iter().filter(|a| a.enabled) {
                if jar::read(&dir.join(&addon.file)).is_ok_and(|i| i.client_only) {
                    addons::enable(&dir, &addon.file, false)?;
                }
            }
            Ok(())
        })
        .await??;
        server.edit(|r| {
            r.addons = plan.records;
            if let Some(info) = &mut r.pack {
                info.missing = plan.missing;
            }
        })
    }

    async fn plan(&self, server: &Server, pack: &Pack, folder: &str) -> Result<Plan> {
        let root = server.files();
        let mut plan = Plan { items: vec![], records: vec![], missing: vec![] };
        match &pack.files {
            Wanted::Modrinth(files) => {
                // Las pruebas ponen los archivos en su propio sitio.
                let own = site(&self.0.sources.at.modrinth);
                for (path, download) in files {
                    let host = site(&download.url);
                    ensure!(
                        host == own || HOSTS.contains(&host) && download.url.starts_with("https://"),
                        "El modpack quiere descargar algo de {host}, y eso no está permitido."
                    );
                    let path = inside(path).with_context(|| format!("El modpack trae una ruta que no es segura: {path}"))?;
                    plan.items.push((download.clone(), root.join(path)));
                }
            }
            Wanted::CurseForge(ids) => {
                let key = self.curseforge_key();
                let shop = self.shop(&key);
                let uploads = shop.curseforge_files(ids).await?;
                let projects: Vec<String> = uploads.iter().map(|u| u.project.clone()).collect();
                let projects = shop.curseforge_projects(&projects).await?;
                for upload in uploads.iter().filter(|u| !u.client_only) {
                    let Some(project) = projects.get(&upload.project) else { continue };
                    let Some(file) = &upload.file else {
                        plan.missing.push((project.title.clone(), format!("{}/files/{}", project.page, upload.id)));
                        continue;
                    };
                    // Los paquetes de recursos y las sombras son para quien juega.
                    if addons::safe_name(&file.name) {
                        plan.items.push((file.clone(), root.join(folder).join(&file.name)));
                        plan.records.push(Installed::new(project, upload, &file.name));
                    }
                }
            }
        }
        Ok(plan)
    }

    /// Descarga el modpack que eligió el usuario y devuelve el archivo. Si su
    /// autor hizo un paquete para servidores, ese.
    pub(crate) async fn fetch_pack(&self, server: &Arc<Server>) -> Result<PathBuf> {
        let info = server.record().pack.clone().context("No se sabe qué modpack era.")?;
        let key = self.curseforge_key();
        let shop: Shop = self.shop(&key);
        let _working = self.work(server, "Buscando el modpack");
        let mut upload = shop.upload(info.provider, &info.project, &info.upload).await?;
        if let Some(better) = upload.server_pack.clone() {
            upload = shop.upload(info.provider, &info.project, &better).await?;
        }
        let file = upload.file.with_context(|| {
            format!(
                "El autor de {} solo deja descargarlo desde su página. Descárgalo allí y usa «Importar» con ese archivo.",
                info.title
            )
        })?;
        let end = file.name.rsplit('.').next().filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("zip");
        let target = self.0.dirs.downloads().join(format!("{}-{}.{end}", server.id, upload.id));
        let progress = self.progress(server, &format!("Descargando {}", info.title));
        self.0.sources.http.download_all(vec![(file, target.clone())], &progress).await?;
        Ok(target)
    }
}

/// Qué tipo de servidor le toca a un modpack antes de descargarlo. Al abrirlo se
/// sabe seguro.
pub(crate) fn guess(game: &Profile, loaders: &[String]) -> String {
    let fits = |k: &&crate::profile::Kind| {
        !k.hidden && k.addons.as_ref().is_some_and(|a| a.project_type == "mod" && a.loaders.iter().any(|l| loaders.contains(l)))
    };
    let mods = |k: &&crate::profile::Kind| k.addons.as_ref().is_some_and(|a| a.project_type == "mod");
    game.kinds.iter().find(fits).or(game.kinds.iter().find(mods)).unwrap_or(&game.kinds[0]).id.clone()
}

/// Los cargadores con los que se puede montar un modpack, para buscarlos.
pub fn loaders(game: &Profile) -> Vec<String> {
    let kinds = game.kinds.iter().filter(|k| !k.hidden).filter_map(|k| k.addons.as_ref());
    let mut all: Vec<String> = kinds.filter(|a| a.project_type == "mod").flat_map(|a| a.loaders.clone()).collect();
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::builtin;
    use crate::tree::tests::{put, temp, zip};

    fn look(files: &[(&str, &[u8])]) -> Result<Option<(Pack, Found)>> {
        let dir = temp(&format!("pack-{}", files.iter().map(|f| f.1.len()).sum::<usize>()));
        put(&dir, "pack.zip", zip(files));
        let tree = Tree::open(&dir.join("pack.zip"))?;
        let pack = read(&tree);
        let found =
            pack.and_then(|p| p.map(|p| Ok((p.clone(), p.found(&dir.join("pack.zip"), &tree, &builtin()?[0])?))).transpose());
        std::fs::remove_dir_all(&dir)?;
        found
    }

    #[test]
    fn lee_un_modpack_de_modrinth() {
        let index = r#"{"formatVersion":1,"game":"minecraft","versionId":"6.0","name":"Fabulously Optimized",
            "files":[
              {"path":"mods/lithium.jar","hashes":{"sha1":"a","sha512":"b"},"env":{"client":"required","server":"required"},
               "downloads":["https://cdn.modrinth.com/data/x/versions/y/lithium.jar"],"fileSize":10},
              {"path":"mods/sodium.jar","hashes":{"sha1":"a","sha512":"c"},"env":{"client":"required","server":"unsupported"},
               "downloads":["https://cdn.modrinth.com/data/x/versions/y/sodium.jar"],"fileSize":20}],
            "dependencies":{"minecraft":"1.21.1","fabric-loader":"0.16.10"}}"#;
        let (pack, found) =
            look(&[(INDEX, index.as_bytes()), ("overrides/config/a.toml", b"123"), ("client-overrides/options.txt", b"4")])
                .unwrap()
                .unwrap();
        assert_eq!(
            (found.name.as_str(), found.kind.as_str(), found.version.as_str()),
            ("Fabulously Optimized", "fabric", "1.21.1")
        );
        assert_eq!((found.loader.as_deref(), found.mods, found.size), (Some("0.16.10"), 1, 13));
        assert_eq!(pack.place("overrides/config/a.toml").as_deref(), Some("config/a.toml"));
        assert_eq!(pack.place("server-overrides/server.properties").as_deref(), Some("server.properties"));
        assert_eq!((pack.place("client-overrides/options.txt"), pack.place(INDEX)), (None, None));
    }

    #[test]
    fn lee_un_modpack_de_curseforge() {
        let manifest = r#"{"minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.4.0","primary":true}]},
            "manifestType":"minecraftModpack","manifestVersion":1,"name":"Cursed Walking","version":"3.3",
            "files":[{"projectID":1,"fileID":11,"required":true},{"projectID":2,"fileID":22,"required":true}],"overrides":"overrides"}"#;
        let (pack, found) = look(&[(MANIFEST, manifest.as_bytes()), ("overrides/config/a.toml", b"1")]).unwrap().unwrap();
        assert_eq!((found.kind.as_str(), found.loader.as_deref(), found.mods), ("forge", Some("47.4.0"), 2));
        assert_eq!(pack.files, Wanted::CurseForge(vec!["11".into(), "22".into()]));
        let quilt = manifest.replace("forge-47.4.0", "quilt-0.26.0");
        assert!(look(&[(MANIFEST, quilt.as_bytes())]).unwrap_err().to_string().contains("Quilt"));
        let old = manifest.replace("1.20.1", "1.7.10");
        assert!(look(&[(MANIFEST, old.as_bytes())]).unwrap_err().to_string().contains("empieza en la 1.12.2"));
        // El archivo de otro programa, y un servidor que conserva la lista.
        assert!(look(&[(MANIFEST, br#"{"name":"mi web"}"#)]).unwrap().is_none());
        assert!(look(&[(MANIFEST, manifest.as_bytes()), ("mods/a.jar", b"x")]).unwrap().is_none());
    }
}
