//! Los sitios de descarga, de mentira: Paper, Mojang, Fabric, Forge, NeoForge,
//! Adoptium, Modrinth y Hangar. Contestan con la misma forma que los de verdad,
//! en pequeño y sin salir de este PC.

// Lo usan las pruebas y el ensayo de la ventana, y cada uno solo una parte.
#![allow(dead_code)]

pub mod pc;
mod tienda;

use ed25519_dalek::{Signer, SigningKey};
use motor::sources::Endpoints;
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tienda::Shelf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use zip::write::SimpleFileOptions;

#[allow(unused_imports)]
pub use tienda::{addon, side_mods};

pub struct Origin {
    pub url: String,
    /// Mientras sea cierto, los archivos llegan cambiados.
    pub corrupt: Arc<AtomicBool>,
    /// BlueMap ya salió para la versión nueva.
    pub late: Arc<AtomicBool>,
    /// Ya se publicó otra versión de bonfire.
    pub released: Arc<AtomicBool>,
    /// Mientras sea cierto, a lo que se pregunta se contesta con un error.
    pub down: Arc<AtomicBool>,
}

struct Site {
    url: String,
    /// El programa que hace de Java, de instalador y de servidor.
    program: Vec<u8>,
    shelf: Shelf,
    corrupt: Arc<AtomicBool>,
    late: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
    down: Arc<AtomicBool>,
    /// Pausa entre trozos, para ver el avance de las descargas.
    slow: Duration,
}

/// Lo que se pide, ya separado.
struct Request {
    path: String,
    query: String,
    body: Value,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// La clave de las pruebas, para firmar una versión nueva de mentira.
fn signing() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

/// El programa compilado de `examples/falso.rs`.
pub fn fake_server() -> PathBuf {
    let here = std::env::current_exe().unwrap();
    let debug = here.ancestors().find(|d| d.join("examples").is_dir()).unwrap();
    debug.join("examples").join(format!("falso{}", std::env::consts::EXE_SUFFIX))
}

/// Archivos dentro de un zip, siempre iguales byte a byte.
pub fn packed(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    let date = zip::DateTime::from_date_and_time(2026, 11, 20, 18, 30, 0).unwrap();
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(date)
        .unix_permissions(0o755);
    for (name, body) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Un paquete de Java cuyo «java» es el servidor de mentira.
fn java_zip(major: &str, program: &[u8]) -> Vec<u8> {
    let home = format!("jdk-{major}.0.1+8-jre");
    let name = if cfg!(windows) { "java.exe" } else { "java" };
    let release = format!("JAVA_VERSION=\"{major}.0.1\"\n");
    packed(&[(&format!("{home}/release"), release.as_bytes()), (&format!("{home}/bin/{name}"), program)])
}

/// Un Java de mentira ya descomprimido. Devuelve el programa.
pub fn java_home(dir: &Path, major: &str) -> PathBuf {
    let program = dir.join("bin").join(format!("java{}", std::env::consts::EXE_SUFFIX));
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(dir.join("release"), format!("JAVA_VERSION=\"{major}.0.1\"\n")).unwrap();
    std::fs::copy(fake_server(), &program).unwrap();
    program
}

/// Un servidor cualquiera: no hace falta que sea un jar de verdad.
fn jar(name: &str) -> Vec<u8> {
    format!("jar de {name}").repeat(20_000).into_bytes()
}

impl Origin {
    pub async fn start(port: u16, slow: Duration) -> Origin {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let off = || Arc::new(AtomicBool::new(false));
        let (corrupt, late, released, down) = (off(), off(), off(), off());
        let site = Arc::new(Site {
            url: url.clone(),
            program: std::fs::read(fake_server()).expect("compila antes el ejemplo «falso»"),
            shelf: Shelf::new(&url),
            corrupt: corrupt.clone(),
            late: late.clone(),
            released: released.clone(),
            down: down.clone(),
            slow,
        });
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(site.clone().serve(stream));
            }
        });
        Origin { url, corrupt, late, released, down }
    }

    pub fn endpoints(&self) -> Endpoints {
        let here = || self.url.clone();
        Endpoints {
            paper: here(),
            mojang: here(),
            fabric: here(),
            forge: here(),
            forge_maven: here(),
            neoforge: here(),
            adoptium: here(),
            modrinth: here(),
            hangar: here(),
            news: Some(format!("{}/novedades.json", self.url)),
            keys: vec![hex(signing().verifying_key().as_bytes())],
        }
    }
}

const PAPER: [(&str, &str); 6] =
    [("26.4.1", "ALPHA"), ("26.4", "ALPHA"), ("26.3", "STABLE"), ("26.2.1", "STABLE"), ("26.1", "STABLE"), ("1.21.11", "STABLE")];

/// Los Minecraft que ofrece Mojang y el Java que pide cada uno.
const MOJANG: [(&str, u32); 5] = [("26.4.1", 25), ("26.4", 25), ("26.3", 25), ("1.21.1", 21), ("1.20.1", 17)];

const INSTALLERS: [&str; 4] = [
    "/net/minecraftforge/forge/1.20.1-47.4.0/forge-1.20.1-47.4.0-installer.jar",
    "/net/minecraftforge/forge/1.20.1-47.4.10/forge-1.20.1-47.4.10-installer.jar",
    "/net/minecraftforge/forge/26.3-65.0.1/forge-26.3-65.0.1-installer.jar",
    "/releases/net/neoforged/neoforge/21.1.200/neoforge-21.1.200-installer.jar",
];

async fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut head = vec![];
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte).await {
            Ok(1) => head.push(byte[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let header = |name: &str| {
        let line = head.lines().find(|l| l.to_ascii_lowercase().starts_with(&format!("{name}:")))?;
        Some(line.split_once(':')?.1.trim().to_string())
    };
    let mut body = vec![0; header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0)];
    stream.read_exact(&mut body).await.ok()?;
    let target = head.split(' ').nth(1).unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Some(Request { path: path.into(), query: decode(query), body: serde_json::from_slice(&body).unwrap_or_default() })
}

fn decode(text: &str) -> String {
    let (raw, mut out, mut i) = (text.as_bytes(), vec![], 0);
    while i < raw.len() {
        let code = (raw[i] == b'%').then(|| u8::from_str_radix(text.get(i + 1..i + 3)?, 16).ok()).flatten();
        out.push(code.unwrap_or(raw[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

enum Reply {
    File(Vec<u8>),
    Json(Value),
    Nothing,
    Down,
}

impl From<Option<Value>> for Reply {
    fn from(value: Option<Value>) -> Reply {
        value.map_or(Reply::Nothing, Reply::Json)
    }
}

impl Site {
    async fn serve(self: Arc<Self>, mut stream: TcpStream) {
        let Some(request) = read_request(&mut stream).await else { return };
        let (status, body, file) = match self.reply(&request) {
            Reply::File(bytes) => ("200 OK", bytes, true),
            Reply::Json(value) => ("200 OK", value.to_string().into_bytes(), false),
            Reply::Nothing => ("404 Not Found", b"{}".to_vec(), false),
            Reply::Down => ("503 Service Unavailable", vec![], false),
        };
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = stream.write_all(head.as_bytes()).await;
        // En Linux el servidor falso ocupa veinte veces más, y no por eso hay que esperar más.
        for chunk in body.chunks((body.len() / 40).max(1 << 16)) {
            if stream.write_all(chunk).await.is_err() {
                return;
            }
            if file && !self.slow.is_zero() {
                tokio::time::sleep(self.slow).await;
            }
        }
        let _ = stream.shutdown().await;
    }

    fn reply(&self, request: &Request) -> Reply {
        let path = request.path.as_str();
        if let Some(mut bytes) = self.file(path) {
            if self.corrupt.load(Ordering::Relaxed) {
                bytes[0] ^= 1;
            }
            return Reply::File(bytes);
        }
        if self.down.load(Ordering::Relaxed) {
            return Reply::Down;
        }
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        let late = self.late.load(Ordering::Relaxed);
        self.program_lists(&parts).or_else(|| self.shelf.answer(&parts, &request.query, &request.body, late)).into()
    }

    fn file(&self, path: &str) -> Option<Vec<u8>> {
        let fabric = path.starts_with("/v2/versions/loader/26.3/") && path.ends_with("/server/jar");
        if fabric {
            return Some(packed(&[("META-INF/MANIFEST.MF", b"Main-Class: net.fabricmc.installer.ServerLauncher\n")]));
        }
        if INSTALLERS.contains(&path) {
            return Some(jar(path));
        }
        // La huella que publican junto a cada instalador.
        if let Some(installer) = path.strip_suffix(".sha1").filter(|p| INSTALLERS.contains(p)) {
            return Some(hex(&Sha1::digest(jar(installer))).into_bytes());
        }
        if path == "/bonfire-9.9.9.exe" && self.released.load(Ordering::Relaxed) {
            return Some(jar("bonfire nuevo"));
        }
        if let Some(name) = path.strip_prefix("/archivos/") {
            let major = name.strip_prefix("java-").and_then(|n| n.strip_suffix(".zip"));
            return Some(major.map_or_else(|| jar(name), |major| java_zip(major, &self.program)));
        }
        self.shelf.file(path)
    }

    /// Los programas de servidor y Java.
    fn program_lists(&self, parts: &[&str]) -> Option<Value> {
        let link = |name: &str| format!("{}/archivos/{name}", self.url);
        Some(match parts[..] {
            ["novedades.json"] if self.released.load(Ordering::Relaxed) => {
                let body = jar("bonfire nuevo");
                let (note, file, sha256) = ("Un cambio de mentira.", "bonfire-9.9.9.exe", hex(&Sha256::digest(&body)));
                let signed = format!("bonfire\n9.9.9\n{file}\n{}\n{sha256}\n{note}", body.len());
                json!({
                    "version": "9.9.9", "notes": [note], "file": file, "size": body.len(), "sha256": sha256,
                    "signature": hex(&signing().sign(signed.as_bytes()).to_bytes()),
                })
            }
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
                    let jar = jar(&name);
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
            ["mc", "game", "version_manifest_v2.json"] => json!({ "versions": MOJANG.map(|(v, _)| {
                json!({ "id": v, "type": "release", "url": format!("{}/mc/{v}", self.url) })
            })}),
            ["mc", version] => {
                let (_, java) = MOJANG.iter().find(|(v, _)| *v == version)?;
                let name = format!("minecraft-{version}.jar");
                let jar = jar(&name);
                json!({ "javaVersion": { "majorVersion": java }, "downloads": { "server": {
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
            ["net", "minecraftforge", "forge", "promotions_slim.json"] => json!({ "promos": {
                "1.20.1-latest": "47.4.0", "1.20.1-recommended": "47.4.0", "26.3-latest": "65.0.1",
            }}),
            ["api", "maven", "versions", "releases", "net", "neoforged", "neoforge"] => {
                json!({ "versions": ["21.1.199", "21.1.200", "26.4.1.2-beta"] })
            }
            ["v3", "assets", "latest", major, "hotspot"] => {
                let (name, java) = (format!("java-{major}.zip"), java_zip(major, &self.program));
                json!([{ "binary": { "package": {
                    "checksum": hex(&Sha256::digest(&java)), "size": java.len(), "link": link(&name), "name": name,
                }}}])
            }
            _ => return None,
        })
    }
}

pub const FORGE: &str = "libraries/net/minecraftforge/forge/1.20.1-47.4.0";

pub fn put(root: &Path, file: &str, body: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

/// Un servidor de Forge como los que se montan a mano, con su propio Java.
pub fn handmade(root: &Path) -> PathBuf {
    let (files, java) = (root.join("cursed-walking"), java_home(&root.join("java17"), "17"));
    let bat = format!(
        "@echo off\r\ncd /d \"%~dp0\"\r\n\"{}\" @user_jvm_args.txt @{FORGE}/{} nogui %*\r\npause\r\n",
        java.display(),
        motor::loaders::ARGS_FILE
    );
    put(&files, "iniciar-servidor.bat", &bat);
    put(&files, "iniciar.sh", bat.replace("\r\n", "\n").replace("%*", "\"$@\"").replace("%~dp0", "."));
    put(&files, "user_jvm_args.txt", "# Memoria\n-Xms3G\n-Xmx3G\n-XX:+UseG1GC\n");
    put(&files, &format!("{FORGE}/{}", motor::loaders::ARGS_FILE), "-cp todo.jar\n");
    put(&files, "server.jar", "no es un servidor");
    put(&files, "eula.txt", "#comentario\neula=true\n");
    let properties = "server-port=25565\nmax-players=6\nwhite-list=true\nview-distance=9\nmotd=Zombis\nlevel-name=mundo\n\
                      enable-rcon=true\nrcon.password=secreta\nresource-pack-prompt=Hola\n";
    put(&files, "server.properties", properties);
    put(&files, "whitelist.json", r#"[{ "uuid": "0-1", "name": "Steve" }]"#);
    put(&files, "mundo/level.dat", "mundo de siempre");
    put(&files, "mundo/region/r.0.0.mca", [9; 5000]);
    put(&files, "mundo/session.lock", "x");
    put(&files, "logs/latest.log", "privado");
    put(&files, "config/zombis.toml", "cuantos = 9");
    put(&files, "mods/create-1.0.jar", addon("create", "1.0"));
    put(&files, "mods/jei-1.0.jar", addon("jei", "1.0"));
    put(&files, "mods/sodium-1.0.jar.disabled", addon("sodium", "1.0"));
    put(
        &files,
        "mods/propio.jar",
        packed(&[("META-INF/mods.toml", b"[[mods]]\nmodId=\"propio\"\ndisplayName=\"Hecho en casa\"\n")]),
    );
    files
}
