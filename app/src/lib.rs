//! La ventana de bonfire. Lo que hace de verdad está en `motor`.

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

use motor::shortcut::{HIDDEN, Order};
use motor::{AlreadyOpen, Config, Engine, files, update};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::OnceLock;
use std::time::Duration;

static ENGINE: OnceLock<Engine> = OnceLock::new();
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

fn engine() -> &'static Engine {
    ENGINE.get().expect("el motor se abre antes que la ventana")
}

/// Dónde está este programa. Se pregunta al abrirlo, porque al actualizarse
/// cambia de nombre.
fn program() -> &'static Path {
    PROGRAM.get_or_init(|| std::env::current_exe().unwrap_or_else(|_| "bonfire".into()))
}

/// La configuración de siempre: los sitios de verdad y la carpeta del usuario.
pub fn usual() -> Config {
    Config {
        dir: files::Dirs::usual(),
        endpoints: Default::default(),
        network: Default::default(),
        helper: program().into(),
        system_java: true,
        places: motor::Places::usual(),
    }
}

/// Para probar la ventana sin nadie delante: queda fuera de la pantalla y se
/// maneja desde otro programa.
pub struct Rehearsal {
    /// Argumentos de más para el navegador, como el puerto de depuración.
    pub browser_args: String,
    pub started: fn(Engine),
    /// Lo que se elige cuando se pide una carpeta o un archivo.
    pub picks: fn() -> Option<PathBuf>,
    /// Las páginas que se abrirían en el navegador.
    pub browser: fn(&str),
    /// Con qué se vuelve a abrir al actualizarse.
    pub again: Vec<String>,
}

/// Abre el motor y la ventana. No vuelve: al cerrarla termina el programa.
pub fn run(config: Config, rehearsal: Option<Rehearsal>) -> ! {
    if rehearsal.is_some() {
        window::stay_aside();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Si lo abrió la versión anterior para que la releve, que termine de cerrarse.
    let before = args.iter().skip_while(|a| *a != window::AFTER).nth(1);
    if let Some(pid) = before.and_then(|pid| pid.parse().ok()) {
        update::wait_for(pid, Duration::from_secs(30));
    }
    update::tidy(program());
    let hidden = args.iter().any(|a| a == HIDDEN);
    let (folder, order) = (config.dir.clone(), Order::read(args));

    let runtime = tokio::runtime::Runtime::new().expect("no se pudo preparar el programa");
    let _inside = runtime.enter();
    let opened = files::adopt_old(&folder).and_then(|()| runtime.block_on(Engine::open(config)));
    match opened {
        Ok(engine) => _ = ENGINE.set(engine),
        // Al encender el PC no hay nada que enseñar si ya estaba abierto.
        Err(e) if e.is::<AlreadyOpen>() && hidden => exit(0),
        Err(e) if e.is::<AlreadyOpen>() => {
            if !window::bring_to_front(&folder, order.as_ref()) {
                window::complain(&e.to_string());
            }
            exit(0);
        }
        Err(e) => {
            window::complain(&format!("No se pudo abrir bonfire.\n\n{e:#}"));
            exit(1);
        }
    }
    engine().mend_startup(program());
    if let Some(order) = order {
        window::give(order);
    }
    if let Some(rehearsal) = &rehearsal {
        let _ = pick::ANSWER.set(rehearsal.picks);
        let _ = ui::BROWSER.set(rehearsal.browser);
        let _ = window::AGAIN.set(rehearsal.again.clone());
        (rehearsal.started)(engine().clone());
    }
    window::launch(app::App, hidden, rehearsal.map(|r| r.browser_args))
}
