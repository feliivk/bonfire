//! La ventana de Fogata. Lo que hace de verdad está en `motor`.

mod addons;
mod app;
mod backups;
mod camp;
mod console;
mod create;
mod friends;
mod guest;
mod pics;
mod server;
mod settings;
mod ui;
mod window;
mod words;

use motor::{AlreadyOpen, Config, Engine};
use std::process::exit;
use std::sync::OnceLock;

static ENGINE: OnceLock<Engine> = OnceLock::new();

fn engine() -> &'static Engine {
    ENGINE.get().expect("el motor se abre antes que la ventana")
}

/// La configuración de siempre: los sitios de verdad y la carpeta del usuario.
pub fn usual() -> Config {
    Config {
        dir: motor::files::Dirs::usual(),
        endpoints: Default::default(),
        network: Default::default(),
        helper: std::env::current_exe().unwrap_or_else(|_| "fogata".into()),
        system_java: true,
    }
}

/// Para probar la ventana sin nadie delante: queda fuera de la pantalla y se
/// maneja desde otro programa.
pub struct Rehearsal {
    /// Argumentos de más para el navegador, como el puerto de depuración.
    pub browser_args: String,
    pub started: fn(Engine),
}

/// Abre el motor y la ventana. No vuelve: al cerrarla termina el programa.
pub fn run(config: Config, rehearsal: Option<Rehearsal>) -> ! {
    let runtime = tokio::runtime::Runtime::new().expect("no se pudo preparar el programa");
    let _inside = runtime.enter();
    match runtime.block_on(Engine::open(config)) {
        Ok(engine) => _ = ENGINE.set(engine),
        Err(e) if e.is::<AlreadyOpen>() => {
            if !window::bring_to_front() {
                window::complain(&e.to_string());
            }
            exit(0);
        }
        Err(e) => {
            window::complain(&format!("No se pudo abrir Fogata.\n\n{e:#}"));
            exit(1);
        }
    }
    if let Some(rehearsal) = &rehearsal {
        (rehearsal.started)(engine().clone());
    }
    window::launch(app::App, rehearsal.map(|r| r.browser_args))
}
