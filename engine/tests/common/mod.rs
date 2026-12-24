//! What all the tests of the whole engine use.

// Each test file uses only a part.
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
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tunnel::Network;

pub const LIMIT: Duration = Duration::from_secs(25);

/// After 25565 come the ones a server tries when its own is taken. And from 32768 on, Linux hands
/// them out to any connection, which could take one a test was about to open.
const FIRST: u16 = 25700;
const RANGES: u16 = 35;
const WIDE: u16 = 200;
const _: () = assert!(FIRST > 25565 + 100 && FIRST + RANGES * WIDE <= 32768);

/// Tests run at the same time, and some in another process. Each process takes a range of ports: as
/// long as it holds the first one open, the range is its alone.
static PORTS: LazyLock<(TcpListener, AtomicU16)> = LazyLock::new(|| {
    let starts = (0..RANGES).map(|n| FIRST + ((std::process::id() / 4) as u16 % RANGES + n) % RANGES * WIDE);
    let mut free = starts.filter_map(|p| Some((TcpListener::bind(("127.0.0.1", p)).ok()?, AtomicU16::new(p + 5))));
    free.next().expect("all the port ranges are taken")
});

/// Leaves a gap up to the next: on a single PC, the guest uses the adjacent one.
pub fn port() -> u16 {
    loop {
        let port = PORTS.1.fetch_add(5, Ordering::Relaxed);
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// A folder that is deleted when the test ends.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Folder {
        // With the same name in two tests, one would delete what the other is using.
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("bonfire-{}-{made}-{name}", std::process::id()));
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

/// With the folders of someone who already plays.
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
    NewServer { name: name.into(), flame: Flame::Soul, land: Land::Coast, group, game, memory: 1024, terms: true, way }
}

pub fn scratch(name: &str, kind: &str, version: &str) -> NewServer {
    let way = NewWay::Scratch { kind: kind.into(), version: version.into(), settings: BTreeMap::new(), world: None };
    new(name, way)
}

pub fn basic(name: &str) -> NewServer {
    scratch(name, "paper", "26.3")
}

/// Creates the server and waits for it to be installed.
pub async fn installed(engine: &Engine, new: NewServer) -> String {
    let id = engine.create(new).unwrap();
    ready(engine, &id).await;
    engine.edit(&id, |r| r.port = port()).unwrap();
    id
}

/// A file nobody can read while it lasts. On Windows it is enough for another program to be using
/// it. On Linux that does not prevent it, so the permission is removed.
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

/// Waits for it to finish being set up.
pub async fn ready(engine: &Engine, id: &str) -> ServerView {
    let done = |s: &Snapshot| s.servers.iter().any(|v| v.id == id && v.phase != Phase::Installing && v.job.is_none());
    until(engine, "the installation", done).await;
    let now = view(engine, id);
    assert_eq!(now.phase, Phase::Off);
    now
}

/// Waits for the snapshot to meet something and returns it.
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
            let consoles: String = now.servers.iter().map(|s| format!("── console of {}\n{}", s.id, said(&s.id))).collect();
            panic!("never came: {what}\n{now:#?}\n{consoles}")
        }
    }
}

/// Waits for the first server to be like this.
pub async fn phase(engine: &Engine, wanted: Phase) -> ServerView {
    let what = format!("{wanted:?}");
    until(engine, &what, |s| s.servers.first().is_some_and(|v| v.phase == wanted && v.job.is_none())).await.servers.remove(0)
}

pub async fn play(address: &str, name: &str) -> BufReader<TcpStream> {
    let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
    stream.write_all(format!("{name}\n").as_bytes()).await.unwrap();
    let mut hello = String::new();
    timeout(LIMIT, stream.read_line(&mut hello)).await.unwrap().unwrap();
    assert_eq!(hello, "hello\n");
    stream
}

/// Gets to the door and is not let through.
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

/// Waits for the server to receive that command.
pub async fn ordered(files: &Path, order: &str) -> String {
    for _ in 0..200 {
        let all = text(files.join("orders.txt"));
        if all.lines().any(|l| l == order) {
            return all;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the command “{order}” never came: {}", text(files.join("orders.txt")));
}

/// What the launcher was asked for.
pub async fn opened(folder: &Path) -> String {
    let note = folder.join("opened.txt");
    for _ in 0..200 {
        let told = text(note.clone());
        if told.ends_with('.') {
            std::fs::remove_file(&note).unwrap();
            return told;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the launcher did not open");
}
