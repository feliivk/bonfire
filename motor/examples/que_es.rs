//! Dice qué ve bonfire en una carpeta, un zip o un modpack, sin tocarlo:
//!
//! `cargo run -p motor --example que_es -- C:\ruta\del\servidor`
//!
//! Sin nada, enseña los servidores que encuentra solo en este PC.

use motor::Found;
use motor::detect::{drives, inspect, nearby};
use motor::profile::builtin;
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
            for path in nearby(std::env::home_dir().as_deref(), &drives()) {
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
