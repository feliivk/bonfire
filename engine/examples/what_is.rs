//! Dice qué ve bonfire en una carpeta, un zip, un modpack o la instancia de otro
//! launcher, sin tocarlo:
//!
//! `cargo run -p engine --example what_is -- C:\ruta\del\servidor`
//!
//! Sin nada, enseña los servidores y las instancias que encuentra en este PC.

use engine::detect::{inspect, nearby};
use engine::profile::builtin;
use engine::{Found, Places};
use std::path::PathBuf;
use std::time::Instant;

fn show(found: &Found) {
    println!("{} · {:?} · {}", found.name, found.shape, found.path.display());
    println!("  {} {} {}", found.kind, found.version, found.loader.as_deref().unwrap_or("sin cargador"));
    println!(
        "  mundo «{}» ({}), {} mods, {} MB",
        found.world,
        if found.has_world { "está" } else { "no está" },
        found.mods,
        found.size >> 20
    );
    println!("  puerto {:?}, memoria {:?} MB, red de casa {}", found.port, found.memory, found.lan);
    println!("  encendido {}, condiciones aceptadas {}", found.running, found.accepted);
    match &found.build {
        Some(build) => println!("  ya montado: Java {} o más, {}", build.java, build.start.join(" ")),
        None => println!("  hay que montarlo"),
    }
    if let Some(pack) = &found.pack {
        println!("  modpack: {} {} de {}", pack.title, pack.version, pack.provider.name());
    }
    if !found.saves.is_empty() {
        println!("  mundos del jugador: {}", found.saves.len());
    }
    println!("  Java propio: {:?}", found.advanced.java);
    println!("  opciones: {}", found.advanced.jvm.as_deref().unwrap_or("las de siempre"));
    println!("  ajustes reconocidos: {:?}", found.settings.keys().collect::<Vec<_>>());
    // Solo los nombres: entre los valores puede haber contraseñas.
    println!("  otras propiedades: {:?}", found.advanced.properties.keys().collect::<Vec<_>>());
}

fn main() -> anyhow::Result<()> {
    let games = builtin()?;
    let before = Instant::now();
    match std::env::args().nth(1) {
        Some(path) => show(&inspect(&PathBuf::from(path), &games[0])?),
        None => {
            let places = Places::usual();
            println!("descargas en {:?}", places.downloads);
            let inside = |home: &PathBuf| std::fs::read_dir(home).into_iter().flatten().flatten().map(|e| e.path());
            let instances = places.launchers.iter().flat_map(inside).filter(|p| p.is_dir());
            for path in nearby(&places.servers).into_iter().chain(instances) {
                match inspect(&path, &games[0]) {
                    Ok(found) => show(&found),
                    Err(e) => println!("{}: {e:#}", path.display()),
                }
            }
        }
    }
    println!("({} ms)", before.elapsed().as_millis());
    Ok(())
}
