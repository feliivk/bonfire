//! Lo que usan todas las pruebas del motor entero.

// Cada archivo de pruebas usa solo una parte.
#![allow(dead_code)]

#[path = "../origin/mod.rs"]
pub mod origin;

use engine::art::Flame;
use engine::land::Land;
use engine::*;
use origin::Origin;
use std::collections::BTreeMap;
use std::fs::File;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tunnel::Network;

pub const LIMIT: Duration = Duration::from_secs(25);

/// Las pruebas corren a la vez, y algunas en otro proceso. Cada proceso se queda
/// con un tramo de puertos: mientras tenga abierto el primero, es solo suyo.
static PORTS: LazyLock<(TcpListener, AtomicU16)> = LazyLock::new(|| {
    let starts = (0..100).map(|n| 27100 + ((std::process::id() / 4 + n) % 100) as u16 * 120);
    let mut free = starts.filter_map(|p| Some((TcpListener::bind(("127.0.0.1", p)).ok()?, AtomicU16::new(p + 5))));
    free.next().expect("todos los tramos de puertos están ocupados")
});

/// Deja hueco hasta el siguiente: en un solo PC, el invitado usa el de al lado.
pub fn port() -> u16 {
    loop {
        let port = PORTS.1.fetch_add(5, Ordering::Relaxed);
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// Una carpeta que se borra al terminar la prueba.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("bonfire-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Folder(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub async fn open(dir: &Path, origin: &Origin) -> anyhow::Result<Engine> {
    open_at(dir, origin, Places::default()).await
}

/// Con las carpetas de alguien que ya juega.
pub async fn open_at(dir: &Path, origin: &Origin, places: Places) -> anyhow::Result<Engine> {
    Engine::open(Config {
        dir: dir.to_path_buf(),
        endpoints: origin.endpoints(),
        network: Network::Local,
        helper: origin::fake_server(),
        system_java: false,
        places,
    })
    .await
}

pub fn new(name: &str, way: NewWay) -> NewServer {
    let (group, game) = (String::new(), "minecraft".into());
    NewServer { name: name.into(), flame: Flame::Alma, land: Land::Costa, group, game, memory: 1024, terms: true, way }
}

pub fn scratch(name: &str, kind: &str, version: &str) -> NewServer {
    let way = NewWay::Scratch { kind: kind.into(), version: version.into(), settings: BTreeMap::new(), world: None };
    new(name, way)
}

pub fn basic(name: &str) -> NewServer {
    scratch(name, "paper", "26.3")
}

/// Crea el servidor y espera a que esté instalado.
pub async fn installed(engine: &Engine, new: NewServer) -> String {
    let id = engine.create(new).unwrap();
    ready(engine, &id).await;
    engine.edit(&id, |r| r.port = port()).unwrap();
    id
}

/// Un archivo que nadie puede leer mientras dure. En Windows basta con que lo use otro
/// programa. En Linux eso no lo impide, y se le quita el permiso.
pub struct Held(File);

pub fn held(path: &Path) -> Held {
    let held = Held(File::options().read(true).write(true).open(path).unwrap());
    #[cfg(windows)]
    held.0.lock().unwrap();
    #[cfg(unix)]
    held.permit(0o000);
    held
}

#[cfg(unix)]
impl Held {
    fn permit(&self, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        self.0.set_permissions(std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        self.permit(0o644);
    }
}

pub fn view(engine: &Engine, id: &str) -> ServerView {
    engine.snapshot().servers.into_iter().find(|s| s.id == id).unwrap()
}

/// Espera a que termine de montarse.
pub async fn ready(engine: &Engine, id: &str) -> ServerView {
    let done = |s: &Snapshot| s.servers.iter().any(|v| v.id == id && v.phase != Phase::Installing && v.job.is_none());
    until(engine, "la instalación", done).await;
    let now = view(engine, id);
    assert_eq!(now.phase, Phase::Off);
    now
}

/// Espera a que la foto cumpla algo y la devuelve.
pub async fn until(engine: &Engine, what: &str, check: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let mut changes = engine.changes();
    let wait = async {
        loop {
            let now = engine.snapshot();
            if check(&now) {
                return now;
            }
            changes.changed().await.unwrap();
        }
    };
    match timeout(LIMIT, wait).await {
        Ok(now) => now,
        Err(_) => {
            let now = engine.snapshot();
            let said = |id: &str| engine.lines(id, 0).into_iter().map(|l| format!("{} {}\n", l.time, l.text)).collect::<String>();
            let consoles: String = now.servers.iter().map(|s| format!("── consola de {}\n{}", s.id, said(&s.id))).collect();
            panic!("no llegó: {what}\n{now:#?}\n{consoles}")
        }
    }
}

/// Espera a que el primer servidor esté así.
pub async fn phase(engine: &Engine, wanted: Phase) -> ServerView {
    let what = format!("{wanted:?}");
    until(engine, &what, |s| s.servers.first().is_some_and(|v| v.phase == wanted && v.job.is_none())).await.servers.remove(0)
}

pub async fn play(address: &str, name: &str) -> BufReader<TcpStream> {
    let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
    stream.write_all(format!("{name}\n").as_bytes()).await.unwrap();
    let mut hello = String::new();
    timeout(LIMIT, stream.read_line(&mut hello)).await.unwrap().unwrap();
    assert_eq!(hello, "hola\n");
    stream
}

/// Llega hasta la puerta y no lo dejan pasar.
pub async fn knock(address: &str, name: &str) {
    let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
    stream.write_all(format!("{name}\n").as_bytes()).await.unwrap();
    let mut hello = String::new();
    timeout(LIMIT, stream.read_line(&mut hello)).await.unwrap().unwrap();
    assert_eq!(hello, "");
}

pub fn text(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Espera a que el servidor reciba esa orden.
pub async fn ordered(files: &Path, order: &str) -> String {
    for _ in 0..200 {
        let all = text(files.join("ordenes.txt"));
        if all.lines().any(|l| l == order) {
            return all;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no llegó la orden «{order}»: {}", text(files.join("ordenes.txt")));
}
