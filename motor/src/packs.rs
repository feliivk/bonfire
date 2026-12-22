//! Modpacks: la lista de mods que trae cada formato y cómo se montan en un
//! servidor.

use crate::addons;
use crate::detect::{Found, Shape, jars, pretty};
use crate::engine::Engine;
use crate::files::{check_room, inside, slug};
use crate::http::{Download, Hash, site};
use crate::profile::{Kind, Profile, Source};
use crate::server::{Advanced, PackInfo, Server, usual_world};
use crate::setup::Place;
use crate::tree::Tree;
use crate::version::Version;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde::de::IgnoredAny;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Con qué se juega algo: el tipo de servidor, el Minecraft y la versión del
/// cargador de mods.
pub(crate) type Target = (Source, String, Option<String>);

/// Un modpack ya leído.
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    title: String,
    version: String,
    source: Source,
    loader: Option<String>,
    /// Dónde va cada archivo y de dónde sale.
    files: Vec<(String, Download)>,
}

/// Lo que se copia encima, en orden.
const OVERRIDES: [&str; 2] = ["overrides", "server-overrides"];

/// Un modpack de CurseForge de los de jugar. No trae los mods, solo sus
/// números, y para descargarlos hace falta una clave que bonfire no pide.
#[derive(Debug, Clone, PartialEq)]
pub struct OnlyList(pub String);

impl fmt::Display for OnlyList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Ese archivo de {} es para jugar y no trae los mods. Descarga su «Server Pack» o, si ya lo tienes en tu launcher, elige esa instancia.",
            self.0
        )
    }
}

impl std::error::Error for OnlyList {}

/// Los sitios de donde un modpack de Modrinth puede traer archivos, según su
/// propia norma.
const HOSTS: [&str; 4] = ["cdn.modrinth.com", "github.com", "raw.githubusercontent.com", "gitlab.com"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    game: String,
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
    /// Solo importa si hay alguno.
    #[serde(default)]
    files: Vec<IgnoredAny>,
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

const LOADERS: [(&str, Source); 4] =
    [("neoforge", Source::NeoForge), ("forge", Source::Forge), ("fabric-loader", Source::Fabric), ("fabric", Source::Fabric)];

/// Cómo dice un modpack de Modrinth con qué se juega.
pub(crate) fn dependencies(source: Source, version: &str, loader: &str) -> Result<BTreeMap<String, String>> {
    let (id, _) = LOADERS.iter().find(|(_, s)| *s == source).context("Ese servidor no lleva mods.")?;
    Ok([("minecraft", version), (id, loader)].map(|(k, v)| (k.to_string(), v.to_string())).into())
}

fn no_quilt<'a>(mut names: impl Iterator<Item = &'a str>) -> Result<()> {
    ensure!(!names.any(|n| n.starts_with("quilt")), "Ese modpack usa Quilt, y bonfire todavía no sabe montarlo.");
    Ok(())
}

impl Index {
    fn target(&self) -> Result<Target> {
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
    fn target(&self) -> Result<Target> {
        let loaders = &self.minecraft.mod_loaders;
        let version = self.minecraft.version.clone();
        let Some(main) = loaders.iter().find(|l| l.primary).or(loaders.first()) else {
            return Ok((Source::Mojang, version, None));
        };
        let (source, loader) = loader(&main.id, &version)?;
        Ok((source, version, loader))
    }
}

/// Lo que significa `forge-47.4.0`. A veces lleva también el Minecraft, delante
/// (`neoforge-1.20.1-47.1.106`) o detrás (`fabric-0.16.10-1.21.1`).
pub(crate) fn loader(id: &str, version: &str) -> Result<(Source, Option<String>)> {
    no_quilt([id].into_iter())?;
    let found = LOADERS.iter().find_map(|(name, source)| Some((*source, id.strip_prefix(name)?.strip_prefix('-')?)));
    let (source, loader) = found.with_context(|| format!("Usa un cargador de mods que bonfire no conoce: «{id}»."))?;
    let loader = loader.strip_prefix(&format!("{version}-")).unwrap_or(loader);
    Ok((source, Some(loader.strip_suffix(&format!("-{version}")).unwrap_or(loader).into())))
}

/// El tipo de servidor que monta eso, si bonfire llega a esa versión.
pub(crate) fn kind_for<'a>(game: &'a Profile, source: Source, version: &str) -> Result<&'a Kind> {
    let kind = game.kinds.iter().find(|k| k.source == source && !k.hidden);
    let kind = kind.with_context(|| format!("Ese tipo de servidor de {} no se puede montar con bonfire.", game.name))?;
    ensure!(
        Version::parse(version).is_some_and(|v| v.within(Some(&kind.oldest), None)),
        "Es para Minecraft {version}, y con {} bonfire empieza en la {}.",
        kind.name,
        kind.oldest
    );
    Ok(kind)
}

pub(crate) const INDEX: &str = "modrinth.index.json";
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
pub(crate) fn told(tree: &Tree) -> Option<Target> {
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
        return Ok(Some(Pack { title: index.name, version, source, loader, files: files.collect() }));
    }
    match manifest(tree) {
        Some(list) => bail!(OnlyList(if list.name.trim().is_empty() { "CurseForge".into() } else { list.name })),
        None => Ok(None),
    }
}

impl Pack {
    /// Lo que hay que descargar.
    fn outside(&self) -> u64 {
        self.files.iter().filter_map(|(_, file)| file.size).fold(0, u64::saturating_add)
    }

    /// Dónde acaba cada archivo de los que trae dentro.
    fn place(&self, name: &str) -> Option<String> {
        let rest = OVERRIDES.iter().find_map(|folder| name.strip_prefix(folder)?.strip_prefix('/'))?;
        Shape::Server.place(rest)
    }

    pub(crate) fn found(&self, path: &Path, tree: &Tree, game: &Profile) -> Result<Found> {
        let kind = kind_for(game, self.source, &self.version)?;
        let folder = kind.addons.as_ref().map_or("mods", |a| &a.folder);
        let brought: BTreeSet<String> = OVERRIDES.iter().flat_map(|from| jars(tree, &format!("{from}/{folder}"))).collect();
        // Una lista también puede mandar a la página de cualquiera.
        let elsewhere = self.files.iter().filter(|(_, file)| site(&file.url) != HOSTS[0]).count();
        let inside = tree.weigh(&|name| self.place(name).is_some());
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
            away: None,
            lost: None,
            settings: BTreeMap::new(),
            applied: BTreeMap::new(),
            port: None,
            lan: false,
            icon: tree.bytes("icon.png", 4 << 20),
            mods: self.files.len() + brought.len(),
            own: elsewhere + brought.len(),
            files: vec![],
            size: inside.saturating_add(self.outside()),
            running: false,
            accepted: false,
            pack: None,
            saves: vec![],
            follow: None,
            record: None,
        })
    }
}

impl Engine {
    /// Descarga los mods de un modpack y copia encima su configuración.
    pub(crate) async fn unpack(&self, server: &Arc<Server>, tree: Tree, pack: Pack, place: Place) -> Result<()> {
        let Place { root, mods, loaders } = place;
        let folder = mods.context("Ese modpack necesita un servidor con mods.")?;
        let mut items = vec![];
        // Las pruebas ponen los archivos en su propio sitio.
        let own = site(&self.0.sources.at.modrinth);
        for (path, download) in &pack.files {
            let host = site(&download.url);
            ensure!(
                host == own || HOSTS.contains(&host) && download.url.starts_with("https://"),
                "El modpack quiere descargar algo de {host}, y eso no está permitido."
            );
            let path = inside(path).with_context(|| format!("El modpack trae una ruta que no es segura: {path}"))?;
            items.push((download.clone(), root.join(path)));
        }
        check_room(&root, pack.outside().saturating_add(tree.weigh(&|name| pack.place(name).is_some())))?;
        let progress = self.progress(server, &format!("Descargando {} mods", items.len()));
        self.0.sources.http.download_all(items, &progress).await?;

        let (engine, one) = (self.clone(), server.clone());
        tokio::task::spawn_blocking(move || -> Result<()> {
            let _working = engine.work(&one, "Copiando la configuración del modpack");
            one.left_out(&tree.copy(&root, &|name| pack.place(name), &|_| {})?);
            // Los que son solo para quien juega impiden que un servidor abra.
            let all = addons::list(&folder, &[], &[]);
            addons::only_for_players(&all, &loaders, &|_| false).iter().try_for_each(|file| addons::enable(&folder, file, false))
        })
        .await?
    }

    /// Descarga una versión de un modpack y devuelve el archivo.
    pub(crate) async fn fetch_pack(&self, server: &Arc<Server>, info: &PackInfo) -> Result<PathBuf> {
        let _working = self.work(server, "Buscando el modpack");
        let upload = self.shop().upload(info.provider, &info.project, &info.upload).await?;
        let file = upload.file.with_context(|| format!("Esa versión de {} no trae ningún archivo.", info.title))?;
        let end = file.name.rsplit('.').next().filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("zip");
        let target = self.0.dirs.downloads().join(format!("{}-{}.{end}", server.id, slug(&upload.id)));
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
        assert_eq!((found.loader.as_deref(), found.mods, found.own, found.size), (Some("0.16.10"), 1, 0, 13));
        assert_eq!(pack.place("overrides/config/a.toml").as_deref(), Some("config/a.toml"));
        assert_eq!(pack.place("server-overrides/server.properties").as_deref(), Some("server.properties"));
        assert_eq!((pack.place("client-overrides/options.txt"), pack.place(INDEX)), (None, None));
    }

    #[test]
    fn cuenta_los_programas_que_no_salen_de_modrinth() {
        let index = r#"{"formatVersion":1,"game":"minecraft","versionId":"1","name":"De alguien",
            "files":[
              {"path":"mods/a.jar","hashes":{"sha512":"a"},"downloads":["https://cdn.modrinth.com/a.jar"],"fileSize":1},
              {"path":"mods/b.jar","hashes":{"sha512":"b"},"downloads":["https://github.com/alguien/b.jar"],"fileSize":1}],
            "dependencies":{"minecraft":"1.21.1","fabric-loader":"0.16.10"}}"#;
        let inside =
            ["overrides/mods/c.jar", "server-overrides/mods/c.jar", "overrides/mods/c.txt", "client-overrides/mods/d.jar"];
        let files: Vec<(&str, &[u8])> = [(INDEX, index.as_bytes())].into_iter().chain(inside.map(|f| (f, &b"x"[..]))).collect();
        let (_, found) = look(&files).unwrap().unwrap();
        assert_eq!((found.mods, found.own), (3, 2));
    }

    #[test]
    fn el_de_curseforge_para_jugar_solo_trae_una_lista() {
        let manifest = r#"{"minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.4.0","primary":true}]},
            "manifestType":"minecraftModpack","manifestVersion":1,"name":"Cursed Walking","version":"3.3",
            "files":[{"projectID":1,"fileID":11,"required":true},{"projectID":2,"fileID":22,"required":true}],"overrides":"overrides"}"#;
        let only = look(&[(MANIFEST, manifest.as_bytes()), ("overrides/config/a.toml", b"1")]).unwrap_err();
        assert_eq!(only.downcast_ref::<OnlyList>(), Some(&OnlyList("Cursed Walking".into())));
        // El archivo de otro programa, y un servidor que conserva la lista.
        assert!(look(&[(MANIFEST, br#"{"name":"mi web"}"#)]).unwrap().is_none());
        assert!(look(&[(MANIFEST, manifest.as_bytes()), ("mods/a.jar", b"x")]).unwrap().is_none());
    }

    #[test]
    fn entiende_como_se_escribe_cada_cargador() {
        let read = |id: &str, version: &str| loader(id, version).map(|(source, loader)| (source, loader.unwrap()));
        assert_eq!(read("forge-47.4.0", "1.20.1").unwrap(), (Source::Forge, "47.4.0".into()));
        assert_eq!(read("neoforge-1.20.1-47.1.106", "1.20.1").unwrap(), (Source::NeoForge, "47.1.106".into()));
        assert_eq!(read("fabric-0.16.10-1.21.1", "1.21.1").unwrap(), (Source::Fabric, "0.16.10".into()));
        assert!(read("quilt-0.26.0", "1.21.1").unwrap_err().to_string().contains("Quilt"));
        assert!(read("rift-1", "1.13").is_err());
        let game = &builtin().unwrap()[0];
        assert!(kind_for(game, Source::Forge, "1.7.10").unwrap_err().to_string().contains("empieza en la 1.12.2"));
    }
}
