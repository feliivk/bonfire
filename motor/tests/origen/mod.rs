//! Paper, Mojang, Fabric, Adoptium y Modrinth de mentira: contestan con la
//! misma forma que los de verdad, en pequeño y sin salir de este PC.

use motor::sources::Endpoints;
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use zip::write::SimpleFileOptions;

pub struct Origin {
    pub url: String,
    /// Mientras sea cierto, los archivos llegan cambiados.
    #[allow(dead_code)]
    pub corrupt: Arc<AtomicBool>,
    /// BlueMap ya salió para la versión nueva.
    #[allow(dead_code)]
    pub late: Arc<AtomicBool>,
}

struct Site {
    url: String,
    java: Vec<u8>,
    corrupt: Arc<AtomicBool>,
    late: Arc<AtomicBool>,
    /// Pausa entre trozos, para ver el avance de las descargas.
    slow: Duration,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// El programa compilado de `examples/falso.rs`.
pub fn fake_server() -> PathBuf {
    let here = std::env::current_exe().unwrap();
    let debug = here.ancestors().find(|d| d.join("examples").is_dir()).unwrap();
    debug.join("examples").join(format!("falso{}", std::env::consts::EXE_SUFFIX))
}

/// Un paquete de Java cuyo «java» es el servidor de mentira.
fn java_zip(program: &Path) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).unix_permissions(0o755);
    zip.start_file("jdk-25.0.1+8-jre/release", options).unwrap();
    zip.write_all(b"JAVA_VERSION=\"25.0.1\"\n").unwrap();
    let name = if cfg!(windows) { "java.exe" } else { "java" };
    zip.start_file(format!("jdk-25.0.1+8-jre/bin/{name}"), options).unwrap();
    zip.write_all(&std::fs::read(program).expect("compila antes el ejemplo «falso»")).unwrap();
    zip.finish().unwrap().into_inner()
}

impl Origin {
    pub async fn start(port: u16, slow: Duration) -> Origin {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (corrupt, late) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let java = java_zip(&fake_server());
        let site = Arc::new(Site { url: url.clone(), java, corrupt: corrupt.clone(), late: late.clone(), slow });
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(site.clone().serve(stream));
            }
        });
        Origin { url, corrupt, late }
    }

    pub fn endpoints(&self) -> Endpoints {
        Endpoints {
            paper: self.url.clone(),
            mojang: self.url.clone(),
            fabric: self.url.clone(),
            adoptium: self.url.clone(),
            modrinth: self.url.clone(),
        }
    }
}

const PAPER: [(&str, &str); 6] =
    [("26.4.1", "ALPHA"), ("26.4", "ALPHA"), ("26.3", "STABLE"), ("26.2.1", "STABLE"), ("26.1", "STABLE"), ("1.21.11", "STABLE")];

/// Lo que ofrece Modrinth: título, descripción, tipo y si hace falta en los dos lados.
const PROJECTS: [(&str, &str, &str, &str, &str); 6] = [
    ("chunky", "Chunky", "Genera el terreno por adelantado para que explorar no dé tirones.", "plugin", "unsupported"),
    ("voicechat", "Simple Voice Chat", "Habla con quien tengas cerca dentro del juego.", "plugin", "required"),
    ("bluemap", "BlueMap", "Un mapa 3D del mundo que se abre en el navegador.", "plugin", "unsupported"),
    ("biblioteca", "Biblioteca común", "Piezas que usan otros plugins.", "plugin", "unsupported"),
    ("lithium", "Lithium", "Hace que el servidor trabaje menos sin cambiar el juego.", "mod", "unsupported"),
    ("create", "Create", "Máquinas, engranajes y trenes.", "mod", "required"),
];

impl Site {
    fn jar(&self, name: &str) -> Vec<u8> {
        format!("jar de {name}").repeat(20_000).into_bytes()
    }

    async fn serve(self: Arc<Self>, mut stream: TcpStream) {
        let mut head = vec![];
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match stream.read(&mut byte).await {
                Ok(1) => head.push(byte[0]),
                _ => return,
            }
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let target = head.split(' ').nth(1).unwrap_or("/");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let (status, body, file) = match self.file(path) {
            Some(bytes) => ("200 OK", bytes, true),
            None => match self.answer(path, query) {
                Some(value) => ("200 OK", value.to_string().into_bytes(), false),
                None => ("404 Not Found", b"{}".to_vec(), false),
            },
        };
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = stream.write_all(head.as_bytes()).await;
        for chunk in body.chunks(1 << 16) {
            if stream.write_all(chunk).await.is_err() {
                return;
            }
            if file && !self.slow.is_zero() {
                tokio::time::sleep(self.slow).await;
            }
        }
        let _ = stream.shutdown().await;
    }

    fn file(&self, path: &str) -> Option<Vec<u8>> {
        let mut bytes = match path.strip_prefix("/archivos/") {
            Some("java.zip") => self.java.clone(),
            Some(name) => self.jar(name),
            None if path == "/v2/versions/loader/26.3/0.20.1/2.0.0/server/jar" => self.jar("fabric"),
            None => return None,
        };
        if self.corrupt.load(Ordering::Relaxed) {
            bytes[0] ^= 1;
        }
        Some(bytes)
    }

    fn answer(&self, path: &str, query: &str) -> Option<Value> {
        let link = |name: &str| format!("{}/archivos/{name}", self.url);
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        Some(match parts[..] {
            ["v3", "projects", "paper"] => json!({ "versions": {
                "26.4": ["26.4.1", "26.4.1-rc-1", "26.4"],
                "26.3": ["26.3", "26.3-pre-2"],
                "26.2": ["26.2.1"],
                "26.1": ["26.1"],
                "1.21": ["1.21.11", "1.21.11-rc3"],
                "1.12": ["1.12.2"],
            }}),
            ["v3", "projects", "paper", "versions", version, "builds", "latest"] => {
                let (_, channel) = PAPER.iter().find(|(v, _)| *v == version)?;
                json!({ "id": 9, "channel": channel })
            }
            ["v3", "projects", "paper", "versions", version, "builds"] => {
                let (_, channel) = PAPER.iter().find(|(v, _)| *v == version)?;
                let build = |id: u32, channel: &str| {
                    let name = format!("paper-{version}-{id}.jar");
                    let jar = self.jar(&name);
                    json!({ "id": id, "channel": channel, "downloads": { "server:default": {
                        "name": name, "size": jar.len(), "url": link(&name),
                        "checksums": { "sha256": hex(&Sha256::digest(&jar)) },
                    }}})
                };
                json!([build(9, "ALPHA"), build(8, channel)])
            }
            ["v3", "projects", "paper", "versions", version] if PAPER.iter().any(|(v, _)| *v == version) => {
                json!({ "version": { "id": version, "java": {
                    "version": { "minimum": 25 },
                    "flags": { "recommended": ["-XX:+AlwaysPreTouch", "-XX:+UseG1GC"] },
                }}})
            }
            ["mc", "game", "version_manifest_v2.json"] => json!({ "versions": (["26.4.1", "26.4", "26.3"]).map(|v| {
                json!({ "id": v, "type": "release", "url": format!("{}/mc/{v}", self.url) })
            })}),
            ["mc", version] => {
                let name = format!("minecraft-{version}.jar");
                let jar = self.jar(&name);
                json!({ "javaVersion": { "majorVersion": 25 }, "downloads": { "server": {
                    "sha1": hex(&Sha1::digest(&jar)), "size": jar.len(), "url": link(&name),
                }}})
            }
            ["v2", "versions", "game"] => json!([
                { "version": "26.4.1", "stable": true },
                { "version": "26.4.1-rc-1", "stable": false },
                { "version": "26.3", "stable": true },
            ]),
            ["v2", "versions", "loader"] => {
                json!([{ "version": "0.21.0-beta", "stable": false }, { "version": "0.20.1", "stable": true }])
            }
            ["v2", "versions", "installer"] => {
                json!([{ "version": "2.0.1", "stable": false }, { "version": "2.0.0", "stable": true }])
            }
            ["v3", "assets", "latest", "25", "hotspot"] => json!([{ "binary": { "package": {
                "checksum": hex(&Sha256::digest(&self.java)), "size": self.java.len(),
                "link": link("java.zip"), "name": "java.zip",
            }}}]),
            ["v2", "search"] => {
                let kind = if query.contains("project_type%3Amod") { "mod" } else { "plugin" };
                let text = query.split('&').find_map(|p| p.strip_prefix("query=")).unwrap_or("").to_lowercase();
                let hits: Vec<Value> = PROJECTS
                    .iter()
                    .filter(|p| p.3 == kind && p.1.to_lowercase().contains(&text))
                    .enumerate()
                    .map(|(i, p)| {
                        json!({
                            "project_id": format!("id-{}", p.0), "slug": p.0, "title": p.1, "description": p.2,
                            "author": "alguien", "downloads": 4_200_000 / (i * i + 1), "client_side": p.4,
                        })
                    })
                    .collect();
                json!({ "hits": hits })
            }
            ["v2", "project", id, "version"] => {
                let slug = id.trim_start_matches("id-");
                PROJECTS.iter().find(|p| p.0 == slug)?;
                if slug == "bluemap" && query.contains("26.4") && !self.late.load(Ordering::Relaxed) {
                    return Some(json!([]));
                }
                let number = if query.contains("26.4") { "2.0" } else { "1.0" };
                let name = format!("{slug}-{number}.jar");
                let needs = match slug {
                    "voicechat" => json!([
                        { "project_id": "id-biblioteca", "dependency_type": "required" },
                        { "project_id": "id-chunky", "dependency_type": "optional" },
                    ]),
                    // Se necesitan una a otra: no debe quedarse dando vueltas.
                    "biblioteca" => json!([{ "project_id": "id-voicechat", "dependency_type": "required" }]),
                    _ => json!([]),
                };
                json!([{
                    "id": format!("{slug}-{number}"), "project_id": id, "version_number": number,
                    "version_type": "release", "dependencies": needs,
                    "files": [{ "url": link(&name), "filename": name, "primary": true,
                        "hashes": { "sha512": hex(&Sha512::digest(self.jar(&name))) } }],
                }])
            }
            ["v2", "project", id] => {
                let project = PROJECTS.iter().find(|p| p.0 == id.trim_start_matches("id-"))?;
                json!({ "title": project.1, "client_side": project.4 })
            }
            _ => return None,
        })
    }
}
