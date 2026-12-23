//! De dónde salen los servidores: PaperMC, Mojang, los cargadores de mods y Java.

pub use crate::http::Download;
use crate::http::{Hash, Http, Missing};
use crate::profile::Source;
use crate::version::Version;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;

/// Las direcciones base. Las pruebas ponen aquí un servidor de mentira.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub paper: String,
    pub mojang: String,
    pub fabric: String,
    pub forge: String,
    pub forge_maven: String,
    pub neoforge: String,
    pub adoptium: String,
    pub modrinth: String,
    pub hangar: String,
    /// Dónde se anuncian las versiones nuevas de bonfire.
    pub news: Option<String>,
    /// De quién se aceptan.
    pub keys: Vec<String>,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            paper: "https://fill.papermc.io".into(),
            mojang: "https://piston-meta.mojang.com".into(),
            fabric: "https://meta.fabricmc.net".into(),
            forge: "https://files.minecraftforge.net".into(),
            forge_maven: "https://maven.minecraftforge.net".into(),
            neoforge: "https://maven.neoforged.net".into(),
            adoptium: "https://api.adoptium.net".into(),
            modrinth: "https://api.modrinth.com".into(),
            hangar: "https://hangar.papermc.io".into(),
            news: Some(crate::update::NEWS.into()),
            keys: crate::update::KEYS.map(String::from).into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Todavía no hay ninguna compilación estable.
    pub testing: bool,
}

/// Todo lo necesario para instalar una versión concreta.
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    /// La compilación de Paper o la versión del cargador de mods.
    pub label: String,
    pub java: u32,
    pub jvm: Vec<String>,
    pub file: Download,
    /// El archivo no es el servidor: lo monta en la carpeta donde se ejecuta.
    pub installer: bool,
}

#[derive(Clone)]
pub struct Sources {
    pub http: Http,
    pub at: Endpoints,
}

#[derive(Deserialize)]
struct PaperBuild {
    id: u32,
    channel: String,
    downloads: BTreeMap<String, PaperDownload>,
}

#[derive(Deserialize)]
struct PaperDownload {
    checksums: PaperSums,
    size: u64,
    url: String,
}

#[derive(Deserialize)]
struct PaperSums {
    sha256: String,
}

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<ManifestVersion>,
}

#[derive(Deserialize)]
struct ManifestVersion {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MojangVersion {
    java_version: Option<MojangJava>,
    downloads: BTreeMap<String, MojangFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MojangJava {
    major_version: u32,
}

#[derive(Deserialize)]
struct MojangFile {
    sha1: String,
    size: u64,
    url: String,
}

#[derive(Deserialize)]
struct FabricEntry {
    version: String,
    stable: bool,
}

/// Una versión de NeoForge y el Minecraft para el que es. `21.1.200` va con la
/// 1.21.1; desde que Minecraft usa el año, `26.4.1.5` va con la 26.4.1.
struct Neo {
    parts: Vec<u32>,
    testing: bool,
    game: String,
    name: String,
}

impl Neo {
    fn parse(name: &str) -> Option<Neo> {
        let (numbers, testing) = match name.strip_suffix("-beta") {
            Some(numbers) => (numbers, true),
            None => (name, false),
        };
        let parts = numbers.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u32>>>()?;
        let game = match parts[..] {
            [major, 0, _] if major > 0 => format!("1.{major}"),
            [major, minor, _] if major > 0 => format!("1.{major}.{minor}"),
            [year, drop, 0, _] => format!("{year}.{drop}"),
            [year, drop, patch, _] => format!("{year}.{drop}.{patch}"),
            _ => return None,
        };
        Some(Neo { parts, testing, game, name: name.into() })
    }
}

/// El Minecraft para el que es una versión de NeoForge.
pub fn neoforge_game(name: &str) -> Option<String> {
    Neo::parse(name).map(|n| n.game)
}

/// La única versión que salió con el nombre y las rutas de Forge.
const NEO_AS_FORGE: &str = "1.20.1";

/// Cuántas versiones recientes se miran para saber si ya son estables.
const RECENT: usize = 4;

impl Sources {
    /// De la más nueva a la más vieja, sin versiones preliminares.
    pub async fn releases(&self, source: Source, oldest: &str) -> Result<Vec<Release>> {
        let stable = |version| Release { version, testing: false };
        let all: Vec<Release> = match source {
            Source::Paper => {
                #[derive(Deserialize)]
                struct Project {
                    versions: BTreeMap<String, Vec<String>>,
                }
                let url = format!("{}/v3/projects/paper", self.at.paper);
                let project: Project = self.http.json(&url).await?;
                project.versions.into_values().flatten().map(stable).collect()
            }
            Source::Mojang => {
                let manifest = self.manifest().await?;
                manifest.versions.into_iter().filter(|v| v.kind == "release").map(|v| stable(v.id)).collect()
            }
            Source::Fabric => self.fabric("game").await?.into_iter().filter(|v| v.stable).map(|v| stable(v.version)).collect(),
            Source::Forge => {
                let promos = self.forge_promos().await?;
                let latest = promos.keys().filter_map(|k| k.strip_suffix("-latest"));
                let testing = |v: &str| !promos.contains_key(&format!("{v}-recommended"));
                latest.map(|v| Release { version: v.into(), testing: testing(v) }).collect()
            }
            Source::NeoForge => {
                let mut games: BTreeMap<String, bool> = BTreeMap::from([(NEO_AS_FORGE.into(), false)]);
                for neo in self.neoforge_names("neoforge").await?.iter().filter_map(|n| Neo::parse(n)) {
                    *games.entry(neo.game).or_insert(true) &= neo.testing;
                }
                games.into_iter().map(|(version, testing)| Release { version, testing }).collect()
            }
            Source::Own => bail!("Ese servidor lo trajiste tú y no se actualiza desde aquí."),
        };
        let mut found: Vec<(Version, Release)> = all
            .into_iter()
            .filter_map(|r| Some((Version::parse(&r.version)?, r)))
            .filter(|(v, _)| v.within(Some(oldest), None))
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found.dedup_by(|a, b| a.0 == b.0);
        let mut releases: Vec<Release> = found.into_iter().map(|(_, r)| r).collect();

        if source == Source::Paper {
            for release in releases.iter_mut().take(RECENT) {
                #[derive(Deserialize)]
                struct Latest {
                    channel: String,
                }
                let url = format!("{}/v3/projects/paper/versions/{}/builds/latest", self.at.paper, release.version);
                release.testing = match self.http.json::<Latest>(&url).await {
                    Ok(latest) => latest.channel != "STABLE",
                    // Una versión recién anunciada puede no tener nada todavía.
                    Err(e) if e.is::<Missing>() => true,
                    // Que no conteste no dice nada de la versión.
                    Err(e) => return Err(e),
                };
                if !release.testing {
                    break;
                }
            }
        }
        ensure!(!releases.is_empty(), "No hay ninguna versión disponible ahora mismo.");
        Ok(releases)
    }

    /// `loader` es la versión exacta del cargador, si hace falta una concreta,
    /// como en los modpacks.
    pub async fn build(&self, source: Source, version: &str, loader: Option<&str>) -> Result<Build> {
        // La versión acaba en una dirección y en una ruta del disco.
        let tame =
            |t: &str| t.len() < 40 && !t.contains("..") && t.chars().all(|c| c.is_ascii_alphanumeric() || ".-+_".contains(c));
        ensure!(tame(version) && loader.is_none_or(tame), "Esa versión no es válida.");
        let build = self.look_up(source, version, loader).await?;
        ensure!(tame(&build.label), "El nombre de esa versión no es válido.");
        Ok(build)
    }

    async fn look_up(&self, source: Source, version: &str, loader: Option<&str>) -> Result<Build> {
        match source {
            Source::Paper => self.paper_build(version).await,
            Source::Mojang => {
                let (java, file) = self.mojang_server(version).await?;
                let file = Download::new(format!("Minecraft {version}"), file.url, Hash::Sha1(file.sha1), Some(file.size));
                Ok(Build { label: String::new(), java, jvm: vec![], file, installer: false })
            }
            Source::Fabric => {
                let (server, loaders, installers) =
                    tokio::try_join!(self.mojang_server(version), self.fabric("loader"), self.fabric("installer"))?;
                let stable = |list: Vec<FabricEntry>| list.into_iter().find(|e| e.stable).map(|e| e.version);
                let newest = stable(loaders).context("Fabric no ofrece ninguna versión estable ahora mismo.")?;
                let loader = loader.map_or(newest, Into::into);
                let installer = stable(installers).context("Fabric no ofrece ningún instalador ahora mismo.")?;
                let url = format!("{}/v2/versions/loader/{version}/{loader}/{installer}/server/jar", self.at.fabric);
                let file = Download::new(format!("Fabric {loader}"), url, Hash::Unknown, None);
                Ok(Build { label: loader, java: server.0, jvm: vec![], file, installer: false })
            }
            Source::Forge => {
                let wanted = match loader {
                    Some(loader) => loader.to_string(),
                    None => {
                        let promos = self.forge_promos().await?;
                        let of = |channel: &str| promos.get(&format!("{version}-{channel}")).cloned();
                        of("recommended").or_else(|| of("latest")).context("Forge no tiene nada para esa versión todavía.")?
                    }
                };
                let base = format!("{}/net/minecraftforge/forge", self.at.forge_maven);
                self.maven_build("Forge", &base, "forge", &format!("{version}-{wanted}"), version, wanted).await
            }
            Source::NeoForge => {
                let (artifact, prefix) = if version == NEO_AS_FORGE { ("forge", "1.20.1-") } else { ("neoforge", "") };
                let label = match loader {
                    Some(loader) => loader.to_string(),
                    None => {
                        let names = self.neoforge_names(artifact).await?;
                        let all = names.iter().filter_map(|n| Neo::parse(n.strip_prefix(prefix)?));
                        let fits = all.filter(|n| !prefix.is_empty() || n.game == version);
                        let best = fits.max_by_key(|n| (!n.testing, n.parts.clone()));
                        best.context("NeoForge no tiene nada para esa versión todavía.")?.name
                    }
                };
                let base = format!("{}/releases/net/neoforged/{artifact}", self.at.neoforge);
                self.maven_build("NeoForge", &base, artifact, &format!("{prefix}{label}"), version, label).await
            }
            Source::Own => bail!("Ese servidor lo trajiste tú y no se actualiza desde aquí."),
        }
    }

    /// Un instalador publicado con su huella al lado.
    async fn maven_build(
        &self,
        name: &str,
        base: &str,
        artifact: &str,
        full: &str,
        version: &str,
        label: String,
    ) -> Result<Build> {
        let url = format!("{base}/{full}/{artifact}-{full}-installer.jar");
        let sum = format!("{url}.sha1");
        let (server, sum) = tokio::try_join!(self.mojang_server(version), self.http.text(&sum))
            .with_context(|| format!("No se pudo preparar {name} {label}"))?;
        let file = Download::new(format!("{name} {label}"), url, Hash::Sha1(sum.trim().into()), None);
        Ok(Build { label, java: server.0, jvm: vec![], file, installer: true })
    }

    async fn forge_promos(&self) -> Result<BTreeMap<String, String>> {
        #[derive(Deserialize)]
        struct Promotions {
            promos: BTreeMap<String, String>,
        }
        let url = format!("{}/net/minecraftforge/forge/promotions_slim.json", self.at.forge);
        Ok(self.http.json::<Promotions>(&url).await?.promos)
    }

    async fn neoforge_names(&self, artifact: &str) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Versions {
            versions: Vec<String>,
        }
        let url = format!("{}/api/maven/versions/releases/net/neoforged/{artifact}", self.at.neoforge);
        Ok(self.http.json::<Versions>(&url).await?.versions)
    }

    async fn paper_build(&self, version: &str) -> Result<Build> {
        #[derive(Deserialize)]
        struct Info {
            version: InfoVersion,
        }
        #[derive(Deserialize)]
        struct InfoVersion {
            java: InfoJava,
        }
        #[derive(Deserialize)]
        struct InfoJava {
            version: InfoMinimum,
            flags: InfoFlags,
        }
        #[derive(Deserialize)]
        struct InfoMinimum {
            minimum: u32,
        }
        #[derive(Deserialize)]
        struct InfoFlags {
            recommended: Vec<String>,
        }
        let base = format!("{}/v3/projects/paper/versions/{version}", self.at.paper);
        let builds_url = format!("{base}/builds");
        let (info, builds) = tokio::try_join!(self.http.json::<Info>(&base), self.http.json::<Vec<PaperBuild>>(&builds_url))?;
        let index = builds.iter().position(|b| b.channel == "STABLE").unwrap_or(0);
        let mut build = builds.into_iter().nth(index).context("Paper no tiene nada para esa versión todavía.")?;
        let file = build.downloads.remove("server:default").context("Paper no ofrece el servidor para esa versión.")?;
        let java = info.version.java;
        Ok(Build {
            label: build.id.to_string(),
            java: java.version.minimum,
            // Esa opción reserva toda la memoria de golpe. Tiene sentido en un
            // servidor dedicado, no en el PC donde también se juega.
            jvm: java.flags.recommended.into_iter().filter(|f| !f.contains("AlwaysPreTouch")).collect(),
            file: Download::new(format!("Paper {version}"), file.url, Hash::Sha256(file.checksums.sha256), Some(file.size)),
            installer: false,
        })
    }

    async fn manifest(&self) -> Result<Manifest> {
        self.http.json(&format!("{}/mc/game/version_manifest_v2.json", self.at.mojang)).await
    }

    async fn mojang_server(&self, version: &str) -> Result<(u32, MojangFile)> {
        let manifest = self.manifest().await?;
        let entry = manifest
            .versions
            .into_iter()
            .find(|v| v.id == version)
            .with_context(|| format!("Mojang no tiene la versión {version}."))?;
        let mut info: MojangVersion = self.http.json(&entry.url).await?;
        let server = info.downloads.remove("server").context("Mojang no ofrece servidor para esa versión.")?;
        Ok((info.java_version.map_or(8, |j| j.major_version), server))
    }

    async fn fabric(&self, what: &str) -> Result<Vec<FabricEntry>> {
        self.http.json(&format!("{}/v2/versions/{what}", self.at.fabric)).await
    }

    /// El Java de Eclipse Temurin para este PC.
    pub async fn java(&self, major: u32) -> Result<Download> {
        #[derive(Deserialize)]
        struct Asset {
            binary: Binary,
        }
        #[derive(Deserialize)]
        struct Binary {
            package: Package,
        }
        #[derive(Deserialize)]
        struct Package {
            checksum: String,
            link: String,
            size: u64,
        }
        let os = if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "mac"
        } else {
            "linux"
        };
        let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x64" };
        let url = format!(
            "{}/v3/assets/latest/{major}/hotspot?architecture={arch}&image_type=jre&os={os}&vendor=eclipse",
            self.at.adoptium
        );
        let assets: Vec<Asset> = self.http.json(&url).await?;
        let package = assets.into_iter().next().with_context(|| format!("No hay Java {major} para este PC."))?.binary.package;
        Ok(Download::new(format!("Java {major}"), package.link, Hash::Sha256(package.checksum), Some(package.size)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neoforge_dice_para_que_minecraft_es() {
        for (name, game, testing) in [
            ("20.2.93", "1.20.2", false),
            ("21.0.167", "1.21", false),
            ("21.1.200", "1.21.1", false),
            ("21.11.3-beta", "1.21.11", true),
            ("26.4.0.34-beta", "26.4", true),
            ("26.4.1.5", "26.4.1", false),
        ] {
            let neo = Neo::parse(name).unwrap();
            assert_eq!((neo.game.as_str(), neo.testing), (game, testing), "{name}");
        }
        for odd in ["0.25w14craftmine.3-beta", "26.1.0.0-alpha.1+snapshot-1", "", "21"] {
            assert!(Neo::parse(odd).is_none(), "{odd}");
        }
    }
}
