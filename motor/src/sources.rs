//! De dónde salen los servidores: PaperMC, Mojang, Fabric y Java.

use crate::http::{Hash, Http};
use crate::profile::Source;
use crate::version::Version;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;

/// Las direcciones base. Las pruebas ponen aquí un servidor de mentira.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub paper: String,
    pub mojang: String,
    pub fabric: String,
    pub adoptium: String,
    pub modrinth: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            paper: "https://fill.papermc.io".into(),
            mojang: "https://piston-meta.mojang.com".into(),
            fabric: "https://meta.fabricmc.net".into(),
            adoptium: "https://api.adoptium.net".into(),
            modrinth: "https://api.modrinth.com".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Todavía no hay ninguna compilación estable.
    pub testing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub name: String,
    pub url: String,
    pub hash: Hash,
    pub size: Option<u64>,
}

/// Todo lo necesario para instalar una versión concreta.
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    pub label: String,
    pub java: u32,
    pub jvm: Vec<String>,
    pub jar: Download,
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

/// Cuántas versiones recientes se miran para saber si ya son estables.
const RECENT: usize = 4;

impl Sources {
    /// De la más nueva a la más vieja, sin versiones preliminares.
    pub async fn releases(&self, source: Source, oldest: &str) -> Result<Vec<Release>> {
        let names: Vec<String> = match source {
            Source::Paper => {
                #[derive(Deserialize)]
                struct Project {
                    versions: BTreeMap<String, Vec<String>>,
                }
                let url = format!("{}/v3/projects/paper", self.at.paper);
                let project: Project = self.http.json(&url).await?;
                project.versions.into_values().flatten().collect()
            }
            Source::Mojang => {
                let manifest = self.manifest().await?;
                manifest.versions.into_iter().filter(|v| v.kind == "release").map(|v| v.id).collect()
            }
            Source::Fabric => self.fabric("game").await?.into_iter().filter(|v| v.stable).map(|v| v.version).collect(),
        };
        let mut found: Vec<(Version, String)> = names
            .into_iter()
            .filter_map(|text| Some((Version::parse(&text)?, text)))
            .filter(|(v, _)| v.within(Some(oldest), None))
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found.dedup();
        let mut releases: Vec<Release> = found.into_iter().map(|(_, version)| Release { version, testing: false }).collect();

        if source == Source::Paper {
            for release in releases.iter_mut().take(RECENT) {
                #[derive(Deserialize)]
                struct Latest {
                    channel: String,
                }
                let url = format!("{}/v3/projects/paper/versions/{}/builds/latest", self.at.paper, release.version);
                // Una versión recién anunciada puede no tener nada todavía.
                release.testing = !matches!(self.http.json::<Latest>(&url).await, Ok(l) if l.channel == "STABLE");
                if !release.testing {
                    break;
                }
            }
        }
        ensure!(!releases.is_empty(), "No hay ninguna versión disponible ahora mismo.");
        Ok(releases)
    }

    pub async fn build(&self, source: Source, version: &str) -> Result<Build> {
        match source {
            Source::Paper => self.paper_build(version).await,
            Source::Mojang => {
                let (java, file) = self.mojang_server(version).await?;
                Ok(Build {
                    label: String::new(),
                    java,
                    jvm: vec![],
                    jar: Download {
                        name: format!("Minecraft {version}"),
                        url: file.url,
                        hash: Hash::Sha1(file.sha1),
                        size: Some(file.size),
                    },
                })
            }
            Source::Fabric => {
                let (server, loader, installer) =
                    tokio::try_join!(self.mojang_server(version), self.fabric("loader"), self.fabric("installer"))?;
                let stable = |list: Vec<FabricEntry>| list.into_iter().find(|e| e.stable).map(|e| e.version);
                let loader = stable(loader).context("Fabric no ofrece ninguna versión estable ahora mismo.")?;
                let installer = stable(installer).context("Fabric no ofrece ningún instalador ahora mismo.")?;
                Ok(Build {
                    jar: Download {
                        name: format!("Fabric {loader}"),
                        url: format!("{}/v2/versions/loader/{version}/{loader}/{installer}/server/jar", self.at.fabric),
                        hash: Hash::Unknown,
                        size: None,
                    },
                    label: loader,
                    java: server.0,
                    jvm: vec![],
                })
            }
        }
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
            jar: Download {
                name: format!("Paper {version}"),
                url: file.url,
                hash: Hash::Sha256(file.checksums.sha256),
                size: Some(file.size),
            },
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
        Ok(Download {
            name: format!("Java {major}"),
            url: package.link,
            hash: Hash::Sha256(package.checksum),
            size: Some(package.size),
        })
    }
}
