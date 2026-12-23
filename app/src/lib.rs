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
        places: engine::Places::usual(),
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
    /// Las páginas y carpetas que se abrirían.
    pub opens: fn(&str),
    /// Lo que ofrecería el menú del botón derecho.
    pub menus: fn(&str),
    /// Con qué se vuelve a abrir al actualizarse.
    pub again: Vec<String>,
}

/// Sin consola, un fallo se llevaría la ventana sin decir nada. Queda apuntado en
/// un archivo, en el sitio del que hubiera de otra vez.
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
        // Los de otros hilos no cierran el programa.
        if first && std::thread::current().id() == own {
            window::complain(&format!(
                "Algo falló en bonfire. Si la ventana se cierra, vuelve a abrirla: lo que estaba encendido sigue encendido.\n\n\
                 El fallo quedó apuntado en {}",
                path.display()
            ));
        }
    }));
}

/// Abre el motor y la ventana. No vuelve: al cerrarla termina el programa.
pub fn run(config: Config, rehearsal: Option<Rehearsal>) -> ! {
    if rehearsal.is_some() {
        window::stay_aside();
    }
    tell_of_crashes(&config.dir);
    if !window::can_open() {
        exit(1);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Si lo abrió la versión anterior para que la releve, que termine de cerrarse.
    let before = args.iter().skip_while(|a| *a != window::AFTER).nth(1);
    let updated = before.is_some();
    if let Some(pid) = before.and_then(|pid| pid.parse().ok()) {
        update::wait_for(pid, Duration::from_secs(30));
    }
    let hidden = args.iter().any(|a| a == HIDDEN);
    let (folder, order) = (config.dir.clone(), Order::read(args));

    // No se suelta nunca. Si algo falla en la ventana, soltarlo esperaría a que se
    // apagaran los servidores: el programa ni terminaría ni dejaría abrir otro.
    let runtime = Box::leak(Box::new(tokio::runtime::Runtime::new().expect("no se pudo preparar el programa")));
    let _inside = runtime.enter();
    let opened = files::adopt_old(&folder).and_then(|()| runtime.block_on(Engine::open(config)));
    match opened {
        Ok(engine) => _ = ENGINE.set(engine),
        // Al encender el PC no hay nada que enseñar si ya estaba abierto.
        Err(e) if e.is::<AlreadyOpen>() && hidden => exit(0),
        Err(e) if e.is::<AlreadyOpen>() => {
            // Puede estar abriéndose todavía, sin ventana a la que pedirle nada.
            let until = Instant::now() + Duration::from_secs(15);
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
            // Solo si se acaba de actualizar: en Descargas, un archivo con ese nombre
            // puede haberlo dejado cualquier página.
            let back = if updated && old.is_file() {
                format!("\n\nLa versión de antes sigue en {}. Quítale el .viejo del nombre para volver a ella.", old.display())
            } else {
                String::new()
            };
            window::complain(&format!("No se pudo abrir bonfire.\n\n{}{back}", engine::explain(&e)));
            exit(1);
        }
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
