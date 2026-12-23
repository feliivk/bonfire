//! The bonfire window. What it really does is in `motor`.

mod about;
mod addons;
mod advanced;
mod allowlist;
mod app;
mod backups;
mod camp;
mod console;
mod create;
mod friends;
mod guest;
mod home;
mod import;
mod instance;
mod kit;
#[cfg(windows)]
mod menus;
mod packs;
mod pick;
mod pics;
mod play;
mod players;
mod power;
mod prefs;
mod renew;
mod scratch;
mod server;
mod settings;
mod shop;
mod tray;
mod ui;
mod window;
mod words;
mod world;

use engine::shortcut::{HIDDEN, Order};
use engine::{AlreadyOpen, Config, Engine, files, update};
use i18n::t;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub use window::trust_only_windows;

static ENGINE: OnceLock<Engine> = OnceLock::new();
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

fn engine() -> &'static Engine {
    ENGINE.get().expect("the engine opens before the window")
}

/// Where this program is. Asked on opening it, because updating changes its name.
fn program() -> &'static Path {
    PROGRAM.get_or_init(|| std::env::current_exe().unwrap_or_else(|_| "bonfire".into()))
}

/// The usual configuration: the real places and the user's folder.
pub fn usual() -> Config {
    Config {
        dir: files::Dirs::usual(),
        endpoints: Default::default(),
        network: Default::default(),
        helper: program().into(),
        system_java: true,
        places: engine::Places::usual(),
    }
}

/// For testing the window with nobody in front of it: it stays off screen and is driven from
/// another program.
pub struct Rehearsal {
    /// Extra arguments for the browser, such as the debugging port.
    pub browser_args: String,
    pub started: fn(Engine),
    /// What gets picked when a folder or a file is asked for.
    pub picks: fn() -> Option<PathBuf>,
    /// The pages and folders that would be opened.
    pub opens: fn(&str),
    /// What the right-click menu would offer.
    pub menus: fn(&str),
    /// What it reopens with after updating.
    pub again: Vec<String>,
}

/// Without a console, a failure would take the window down without a word. It is written to a file,
/// replacing any from a previous time.
fn tell_of_crashes(folder: &Path) {
    static NOTES: Mutex<Option<File>> = Mutex::new(None);
    let (path, own, before) = (folder.join("fallo.txt"), std::thread::current().id(), std::panic::take_hook());
    std::panic::set_hook(Box::new(move |what| {
        before(what);
        let mut notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
        let first = notes.is_none();
        *notes = notes.take().or_else(|| File::create(&path).ok());
        if let Some(file) = notes.as_mut() {
            let _ = writeln!(file, "bonfire {}, {}\n{what}\n", update::VERSION, chrono::Local::now().format("%F %T"));
        }
        drop(notes);
        // Those from other threads do not close the program.
        if first && std::thread::current().id() == own {
            window::complain(&t!(
                "Something failed in bonfire. If the window closes, open it again: what was on is still on.\n\nThe failure is written down in {path}",
                path = path.display()
            ));
        }
    }));
}

/// Opens the engine and the window. It does not return: closing it ends the program.
pub fn run(config: Config, rehearsal: Option<Rehearsal>) -> ! {
    if rehearsal.is_some() {
        window::stay_aside();
    }
    // Before anything else: even what cannot open has to say why.
    let language = engine::prefs::language_of(&config.dir);
    language.speak();
    tell_of_crashes(&config.dir);
    if !window::can_open() {
        exit(1);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // If the previous version opened it to take over, let that one finish closing.
    let before = args.iter().skip_while(|a| *a != window::AFTER).nth(1);
    let updated = before.is_some();
    if let Some(pid) = before.and_then(|pid| pid.parse().ok()) {
        update::wait_for(pid, Duration::from_secs(30));
    }
    let hidden = args.iter().any(|a| a == HIDDEN);
    let (folder, order) = (config.dir.clone(), Order::read(args));

    // Never dropped. If something fails in the window, dropping it would wait for the servers to
    // turn off: the program would neither exit nor let another one open.
    let runtime = Box::leak(Box::new(tokio::runtime::Runtime::new().expect("the program could not get ready")));
    let _inside = runtime.enter();
    let opened = files::adopt_old(&folder).and_then(|()| runtime.block_on(Engine::open(config)));
    match opened {
        Ok(engine) => _ = ENGINE.set(engine),
        // When the PC starts there is nothing to show if it was already open.
        Err(e) if e.is::<AlreadyOpen>() && hidden => exit(0),
        Err(e) if e.is::<AlreadyOpen>() => {
            // It may still be opening, with no window to ask anything of. Outside Windows there is no
            // way to ask, and waiting would only look as if nothing had been opened.
            let until = Instant::now() + Duration::from_secs(if cfg!(windows) { 15 } else { 0 });
            while !window::bring_to_front(&folder, order.as_ref()) {
                if Instant::now() > until {
                    window::complain(&e.to_string());
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            exit(0);
        }
        Err(e) => {
            let old = update::aside(program());
            // Only if it was just updated: in Downloads, any page may have left a file with that
            // name.
            let back = if updated && old.is_file() {
                t!(
                    "\n\nThe previous version is still in {path}. Remove .viejo from its name to go back to it.",
                    path = old.display()
                )
            } else {
                String::new()
            };
            window::complain(&t!("Couldn't open bonfire.\n\n{explain}{back}", explain = engine::explain(&e)));
            exit(1);
        }
    }
    if engine().prefs().language.is_empty() {
        let _ = engine().set_prefs(|p| p.language = language.code().into());
    }
    engine().mend_startup(program());
    if let Some(order) = order {
        window::give(order);
    }
    if let Some(rehearsal) = &rehearsal {
        let _ = pick::ANSWER.set(rehearsal.picks);
        let _ = ui::OPENS.set(rehearsal.opens);
        #[cfg(windows)]
        let _ = menus::TOLD.set(rehearsal.menus);
        let _ = window::AGAIN.set(rehearsal.again.clone());
        (rehearsal.started)(engine().clone());
    }
    window::launch(app::App, hidden, rehearsal.map(|r| r.browser_args))
}
