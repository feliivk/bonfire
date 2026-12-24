//! The real window against download sites and a fake Minecraft, to test it without internet and
//! without touching the user's servers. The scripts in `rehearsals/` drive it; the first argument
//! is its folder.
//!
//! Variables:
//! - `REHEARSAL_BROWSER`: extra arguments for the browser, such as the port it is driven through.
//! - `REHEARSAL_FRIEND=port`: also opens the bonfire of a friend who invited us.
//! - `REHEARSAL_NETWORK=internet`: uses the real network instead of staying on this PC.
//! - `REHEARSAL_SLOW=ms`: how long each chunk of a download takes.
//! - `REHEARSAL_PORTS=n`: servers use the ports following that one, so that two rehearsals at once
//!   do not fight over the same one.
//! - `REHEARSAL_LANGUAGE=de`: the language of the window. English if nothing is said.
//! - `REHEARSAL_PC=1`: leaves in `pc` a server like the ones set up by hand and another launcher's
//!   instance.
//!
//! Files in the folder, which can be changed on the fly:
//! - `friend.txt`: an order for the friend.
//! - `code.txt`: the friend's code, when the real network is used.
//! - `pick.txt`: the path that gets "picked" the next time one is asked for.
//! - `broken`: while it exists, downloads arrive damaged.
//! - `down`: while it exists, the sites answer with an error.
//! - `bluemap`: that plugin is now out for 26.4, and the modpack released another version.
//! - `browser.txt`: the last page or folder that would be opened.
//! - `menu.txt`: what the last right-click menu would offer.
//! - `pc`: where servers and instances the user already had are looked for. The fake launcher is
//!   there too, noting in `opened.txt` what it is asked.
//! - `arrive.txt`: what the browser "downloads" to `Downloads`: a modpack, a map or a mod.
//! - `Downloads`: the folder being watched.
//! - `Startup`: what Windows would open when the PC starts.
//! - `Desktop`: where the shortcuts end up.
//! - `window.txt`: what Windows does to the window: `close`, `minimize`, `restore`, `where`,
//!   which answers where it is, the same as on minimizing it, `shut-down`, `alt`, which is
//!   releasing that key, or `menu N`, that option of the icon next to the clock. A click on it
//!   cannot be imitated: it is ignored if it is behind the arrow.

#[path = "../../engine/tests/origin/mod.rs"]
mod origin;

use engine::addons::Installed;
use engine::art::Flame;
use engine::land::Land;
use engine::programs::Program;
use engine::sources::Endpoints;
use engine::{Config, Engine, Nearby, NewServer, NewWay, Phase, Places};
use origin::Origin;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::sleep;

static ENDPOINTS: OnceLock<Endpoints> = OnceLock::new();

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

fn dir() -> PathBuf {
    PathBuf::from(std::env::args().nth(1).expect("the folder is missing"))
}

fn config(dir: &Path) -> Config {
    Config {
        dir: dir.to_path_buf(),
        endpoints: ENDPOINTS.get().unwrap().clone(),
        network: match std::env::var("REHEARSAL_NETWORK").as_deref() {
            Ok("internet") => tunnel::Network::Internet,
            _ => tunnel::Network::Local,
        },
        helper: origin::fake_server(),
        system_java: false,
        places: places(),
    }
}

fn places() -> Places {
    let here = dir().join("pc");
    Places {
        servers: vec![here.clone()],
        launchers: vec![here.join("instances")],
        installed: None,
        saves: Some(here.join("saves")),
        downloads: Some(dir().join("Downloads")),
        desktop: Some(dir().join("Desktop")),
        startup: Some(dir().join("Startup")),
        programs: Some(programs),
        // A rehearsal does not show up in the Minecraft of whoever is playing.
        nearby: Nearby::Nobody,
        bin: false,
    }
}

fn programs() -> Vec<Program> {
    if number("REHEARSAL_PC").is_none() {
        return vec![];
    }
    let one =
        |name: &str, file: &str| Program { name: name.into(), path: Some(dir().join("pc").join(file)), ..Program::default() };
    vec![one("Modrinth App", "modrinth.exe"), one("Prism Launcher", "prismlauncher.exe")]
}

/// What the user's browser would download from a page.
fn arrive(name: &str) {
    let body = match name {
        "server-pack.zip" => origin::pc::server_pack("1.0"),
        "Cursed Walking v3.4 Server Pack.zip" => origin::pc::server_pack("2.0"),
        "modpack.zip" => origin::pc::client_pack(),
        "The tower v2.zip" => origin::pc::map("The tower"),
        mod_ => {
            let (slug, version) = mod_.trim_end_matches(".jar").rsplit_once('-').unwrap();
            origin::addon(slug, version)
        }
    };
    // Like the real ones: first half done and with another name.
    let (half, whole) = (dir().join("Downloads").join(format!("{name}.crdownload")), dir().join("Downloads").join(name));
    std::fs::create_dir_all(half.parent().unwrap()).unwrap();
    std::fs::write(&half, body).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    std::fs::rename(half, whole).unwrap();
}

/// Sends this same program the messages Windows would send it. The reply is left in
/// `window-said.txt`.
#[cfg(windows)]
fn windows_does(what: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let own = |class: &str| {
        let (class, mut hwnd) = (wide(class), std::ptr::null_mut());
        loop {
            // SAFETY: the name ends in zero and stays alive during the call.
            hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), hwnd, class.as_ptr(), std::ptr::null()) };
            let mut pid = 0;
            // SAFETY: only writes the number to `pid`.
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if hwnd.is_null() || pid == std::process::id() {
                return hwnd;
            }
        }
    };
    let (window, icon) = (own("BonfireVentana"), own("tray_icon_app"));
    // SAFETY: they are messages without pointers for this program's windows.
    let said = unsafe {
        match what.split_once(' ') {
            Some(("menu", n)) => SendMessageW(icon, WM_COMMAND, n.parse().unwrap(), 0),
            _ if what == "close" => PostMessageW(window, WM_CLOSE, 0, 0) as isize,
            _ if what == "minimize" || what == "where" => {
                if what == "minimize" {
                    SendMessageW(window, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
                    // Next to the clock the page is what takes it there, which takes a bit longer.
                    std::thread::sleep(Duration::from_millis(600));
                }
                let place = if IsIconic(window) != 0 {
                    "taskbar"
                } else if IsWindowVisible(window) == 0 {
                    "clock"
                } else {
                    "shown"
                };
                std::fs::write(dir().join("window-said.txt"), place).unwrap();
                return;
            }
            _ if what == "restore" => ShowWindow(window, SW_SHOWNOACTIVATE) as isize,
            _ if what == "shut-down" => SendMessageW(window, WM_QUERYENDSESSION, 0, 0),
            // What the browser sends, which keeps waiting for the reply.
            _ if what == "alt" => {
                let answered = SendMessageTimeoutW(window, WM_SYSCOMMAND, SC_KEYMENU as usize, 0, SMTO_NORMAL, 2000, &mut 0);
                isize::from(answered != 0)
            }
            _ => panic!("unknown order: {what}"),
        }
    };
    std::fs::write(dir().join("window-said.txt"), said.to_string()).unwrap();
}

/// Rehearsals only run on Windows, but this has to compile everywhere.
#[cfg(not(windows))]
fn windows_does(_: &str) {}

/// What the script picked in place of the Windows window.
fn picked() -> Option<PathBuf> {
    let file = dir().join("pick.txt");
    let path = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(file);
    Some(path.trim().into())
}

fn main() {
    bonfire::trust_only_windows();
    if engine::interrupt_if_asked() {
        return;
    }
    // The sites live on their own thread: `run` sets up its own and does not return.
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let slow = Duration::from_millis(number("REHEARSAL_SLOW").unwrap_or(0));
            let origin = Origin::start(0, slow).await;
            // Like the real one, which only looks for updates in its folder. The key is the test
            // one, which anyone knows: see `update-app.mjs`.
            let keys = vec!["ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c".into()];
            tell.send(Endpoints { news: None, keys, ..origin.endpoints() }).unwrap();
            loop {
                origin.corrupt.store(dir().join("broken").exists(), Ordering::Relaxed);
                origin.late.store(dir().join("bluemap").exists(), Ordering::Relaxed);
                origin.down.store(dir().join("down").exists(), Ordering::Relaxed);
                if let Ok(name) = std::fs::read_to_string(dir().join("arrive.txt")) {
                    let _ = std::fs::remove_file(dir().join("arrive.txt"));
                    std::thread::spawn(move || arrive(name.trim()));
                }
                if let Ok(what) = std::fs::read_to_string(dir().join("window.txt")) {
                    let _ = std::fs::remove_file(dir().join("window.txt"));
                    windows_does(what.trim());
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
    });
    let _ = ENDPOINTS.set(told.recv().unwrap());
    for folder in ["Startup", "Desktop"] {
        std::fs::create_dir_all(dir().join(folder)).unwrap();
    }
    // Whatever this computer speaks, the scripts look for the texts of one language.
    let prefs = dir().join("bonfire/ajustes.json");
    if !prefs.exists() {
        let language = std::env::var("REHEARSAL_LANGUAGE").unwrap_or("en-US".into());
        std::fs::create_dir_all(prefs.parent().unwrap()).unwrap();
        std::fs::write(prefs, format!("{{\"language\":\"{language}\"}}")).unwrap();
    }
    if number("REHEARSAL_PC").is_some() {
        let files = origin::handmade(&dir().join("pc/Servers"));
        // Listen on this PC only: otherwise, Windows asks for permission.
        let properties = std::fs::read_to_string(files.join("server.properties")).unwrap();
        std::fs::write(files.join("server.properties"), properties + "server-ip=127.0.0.1\n").unwrap();
        origin::pc::prism(&dir().join("pc"));
        for program in programs() {
            std::fs::copy(origin::fake_server(), program.path.unwrap()).unwrap();
        }
    }
    bonfire::run(
        config(&dir().join("bonfire")),
        Some(bonfire::Rehearsal {
            browser_args: std::env::var("REHEARSAL_BROWSER").unwrap_or_default(),
            started: |me| {
                if let Some(first) = number("REHEARSAL_PORTS") {
                    tokio::spawn(own_ports(me.clone(), first as u16));
                }
                if number("REHEARSAL_FRIEND").is_some() {
                    tokio::spawn(friend(me));
                }
            },
            picks: picked,
            opens: |what| std::fs::write(dir().join("browser.txt"), what).unwrap(),
            menus: |what| std::fs::write(dir().join("menu.txt"), what).unwrap(),
            again: vec![std::env::args().nth(1).unwrap()],
        }),
    )
}

/// Changes each server's port as soon as it is created.
async fn own_ports(me: Engine, first: u16) {
    loop {
        for (at, server) in me.snapshot().servers.iter().enumerate() {
            if server.record.port < first {
                let _ = me.edit(&server.id, |r| r.port = first + at as u16);
            }
        }
        sleep(Duration::from_millis(20)).await;
    }
}

async fn friend(me: Engine) {
    let host = Engine::open(config(&dir().join("friend"))).await.unwrap();
    let new = NewServer {
        name: "Isle of Marta".into(),
        flame: Flame::Lavender,
        land: Land::Blossom,
        group: String::new(),
        game: "minecraft".into(),
        memory: 1024,
        terms: true,
        way: NewWay::Scratch { kind: "paper".into(), version: "26.3".into(), settings: Default::default(), world: None },
    };
    let id = host.create(new).unwrap();
    // So it does not fight over the port with the other rehearsals.
    host.edit(&id, |r| r.port = number("REHEARSAL_FRIEND").unwrap() as u16).unwrap();
    while host.snapshot().servers[0].phase != Phase::Off {
        sleep(Duration::from_millis(50)).await;
    }
    let code = host.invite(&id, "Yo").await.unwrap();
    // On a single PC, our tunnel would take the port of their server that is off.
    let taken = std::net::TcpListener::bind(("127.0.0.1", number("REHEARSAL_FRIEND").unwrap() as u16)).unwrap();
    if std::env::var("REHEARSAL_NETWORK").is_ok() {
        std::fs::write(dir().join("code.txt"), &code).unwrap();
    } else {
        me.join_at(&code, host.host_addr(&id)).unwrap();
    }
    while me.snapshot().guests.first().is_none_or(|g| g.news.is_none()) {
        sleep(Duration::from_millis(50)).await;
    }
    drop(taken);
    let orders = dir().join("friend.txt");
    // Where the invitations are written before replacing the old ones.
    let in_the_way = host.server_folder(&id).unwrap().parent().unwrap().join("amigos.tmp");
    loop {
        sleep(Duration::from_millis(100)).await;
        let Ok(order) = std::fs::read_to_string(&orders) else { continue };
        let _ = std::fs::remove_file(&orders);
        match order.trim() {
            "turn on" => host.start(&id).await.unwrap(),
            "turn off" => host.stop(&id).await.unwrap(),
            "allow" => host.allow(&id, Some("Yo"), |a| a.can_start = true).unwrap(),
            "remove" => host.revoke(&id, "Yo").await.unwrap(),
            "mods" => many(&host, &id).await.unwrap(),
            "voice" => side_mods(&host.server_folder(&id).unwrap(), number("REHEARSAL_FRIEND").unwrap()),
            // We join as somebody else, and their disk does not take the access.
            "full" => {
                let code = host.invite(&id, "Otro").await.unwrap();
                std::fs::create_dir_all(&in_the_way).unwrap();
                me.join_at(&code, host.host_addr(&id)).unwrap();
            }
            "room" => std::fs::remove_dir(&in_the_way).unwrap(),
            "close" => host.shutdown().await,
            other => eprintln!("unknown order: {other}"),
        }
    }
}

/// What the voice mod and the map mod leave written about their ports.
fn side_mods(files: &Path, port: u64) {
    origin::side_mods(files);
    for (file, body) in [
        ("plugins/voicechat/voicechat-server.properties", format!("port={}\n", port + 2)),
        ("plugins/BlueMap/webserver.conf", format!("port: {}\n", port + 3)),
    ] {
        std::fs::create_dir_all(files.join(file).parent().unwrap()).unwrap();
        std::fs::write(files.join(file), body).unwrap();
    }
}

/// As many mods as a modpack brings. Only one is on Modrinth.
async fn many(host: &Engine, id: &str) -> anyhow::Result<()> {
    let files = host.server_folder(id)?.join("mods");
    std::fs::create_dir_all(&files)?;
    let one = |i| Installed {
        title: format!("Test mod with a normal name {i}"),
        file: format!("{i}.jar"),
        upload: if i == 1 { "create-1.0".into() } else { String::new() },
        friends: true,
        ..Default::default()
    };
    let all: Vec<Installed> = (1..=105).map(one).collect();
    all.iter().try_for_each(|a| std::fs::write(files.join(&a.file), ""))?;
    host.edit(id, |r| {
        r.kind = "fabric".into();
        r.build.iter_mut().for_each(|b| b.label = "0.20.1".into());
        r.addons = all;
    })?;
    // On adding one more, the folder is looked at again, and the friend finds out.
    let extra = dir().join("own.jar");
    std::fs::write(&extra, origin::packed(&[("fabric.mod.json", br#"{"id":"own","version":"1","name":"Homemade"}"#)]))?;
    host.add_addon_file(id, &extra).await
}
