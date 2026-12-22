//! La ventana de verdad contra sitios de descarga y un Minecraft de mentira,
//! para probarla sin internet y sin tocar los servidores del usuario:
//!
//!   cargo build -p motor --example falso
//!   cargo run -p fogata --example ensayo -- carpeta
//!
//! `ENSAYO_NAVEGADOR` añade argumentos al navegador, como el puerto por el que
//! se maneja. Con `ENSAYO_AMIGO=puerto` abre además la Fogata de un amigo que
//! nos invitó, y obedece lo que se escriba en `amigo.txt`. Mientras exista el
//! archivo `rotos`, las descargas llegan dañadas. `ENSAYO_RED=internet` usa la
//! red de verdad en vez de quedarse en este PC. Con el archivo `bluemap`, ese
//! plugin ya salió para la 26.4.

#[path = "../../motor/tests/origen/mod.rs"]
mod origen;

use motor::art::Flame;
use motor::sources::Endpoints;
use motor::{Config, Engine, NewServer, Phase};
use origen::Origin;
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
    PathBuf::from(std::env::args().nth(1).expect("falta la carpeta"))
}

fn config(dir: &Path) -> Config {
    Config {
        dir: dir.to_path_buf(),
        endpoints: ENDPOINTS.get().unwrap().clone(),
        network: match std::env::var("ENSAYO_RED").as_deref() {
            Ok("internet") => tunel::Network::Internet,
            _ => tunel::Network::Local,
        },
        helper: origen::fake_server(),
        system_java: false,
    }
}

fn main() {
    if motor::interrupt_if_asked() {
        return;
    }
    // Los sitios viven en su propio hilo: `run` prepara el suyo y no vuelve.
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let slow = Duration::from_millis(number("ENSAYO_LENTO").unwrap_or(0));
            let origin = Origin::start(0, slow).await;
            tell.send(origin.endpoints()).unwrap();
            loop {
                origin.corrupt.store(dir().join("rotos").exists(), Ordering::Relaxed);
                origin.late.store(dir().join("bluemap").exists(), Ordering::Relaxed);
                sleep(Duration::from_millis(50)).await;
            }
        })
    });
    let _ = ENDPOINTS.set(told.recv().unwrap());
    fogata::run(
        config(&dir().join("Fogata")),
        Some(fogata::Rehearsal {
            browser_args: std::env::var("ENSAYO_NAVEGADOR").unwrap_or_default(),
            started: |me| {
                if number("ENSAYO_AMIGO").is_some() {
                    tokio::spawn(friend(me));
                }
            },
        }),
    )
}

async fn friend(me: Engine) {
    let host = Engine::open(config(&dir().join("amigo"))).await.unwrap();
    let new = NewServer {
        name: "La isla de Marta".into(),
        flame: Flame::Lavanda,
        game: "minecraft".into(),
        kind: "paper".into(),
        version: "26.3".into(),
        settings: Default::default(),
        memory: 1024,
        world: None,
        terms: true,
    };
    let id = host.create(new).unwrap();
    // Que no se pelee por el puerto con los demás ensayos.
    host.edit(&id, |r| r.port = number("ENSAYO_AMIGO").unwrap() as u16).unwrap();
    while host.snapshot().servers[0].phase != Phase::Off {
        sleep(Duration::from_millis(50)).await;
    }
    let code = host.invite(&id, "Yo").await.unwrap();
    // En un solo PC, nuestro túnel ocuparía el puerto de su servidor apagado.
    let taken = std::net::TcpListener::bind(("127.0.0.1", number("ENSAYO_AMIGO").unwrap() as u16)).unwrap();
    me.join_at(&code, host.host_addr(&id)).unwrap();
    while me.snapshot().guests[0].news.is_none() {
        sleep(Duration::from_millis(50)).await;
    }
    drop(taken);
    let orders = dir().join("amigo.txt");
    loop {
        sleep(Duration::from_millis(100)).await;
        let Ok(order) = std::fs::read_to_string(&orders) else { continue };
        let _ = std::fs::remove_file(&orders);
        match order.trim() {
            "encender" => host.start(&id).await.unwrap(),
            "apagar" => host.stop(&id).await.unwrap(),
            "permitir" => host.allow(&id, Some("Yo"), |a| a.can_start = true).unwrap(),
            "quitar" => host.revoke(&id, "Yo").await.unwrap(),
            "cerrar" => host.shutdown().await,
            other => eprintln!("orden desconocida: {other}"),
        }
    }
}
