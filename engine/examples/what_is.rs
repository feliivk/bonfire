//! Says what bonfire sees in a folder, a zip, a modpack or another launcher's instance, without
//! touching it:
//!
//! `cargo run -p engine --example what_is -- C:\path\to\the\server`
//!
//! With nothing, it shows the servers and instances it finds on this PC.

use engine::detect::{inspect, nearby};
use engine::profile::builtin;
use engine::{Found, Places};
use std::path::PathBuf;
use std::time::Instant;

fn show(found: &Found) {
    println!("{} · {:?} · {}", found.name, found.shape, found.path.display());
    println!("  {} {} {}", found.kind, found.version, found.loader.as_deref().unwrap_or("no loader"));
    println!(
        "  world “{}” ({}), {} mods, {} MB",
        found.world,
        if found.has_world { "it is there" } else { "it is not there" },
        found.mods,
        found.size >> 20
    );
    println!("  port {:?}, memory {:?} MB, home network {}", found.port, found.memory, found.lan);
    println!("  on {}, terms aceptadas {}", found.running, found.accepted);
    match &found.build {
        Some(build) => println!("  already set up: Java {} or newer, {}", build.java, build.start.join(" ")),
        None => println!("  it has to be set up"),
    }
    if let Some(pack) = &found.pack {
        println!("  modpack: {} {} from {}", pack.title, pack.version, pack.provider.name());
    }
    if !found.saves.is_empty() {
        println!("  worlds of the player: {}", found.saves.len());
    }
    println!("  Java own: {:?}", found.advanced.java);
    println!("  opciones: {}", found.advanced.jvm.as_deref().unwrap_or("the usual ones"));
    println!("  settings reconocidos: {:?}", found.settings.keys().collect::<Vec<_>>());
    // Only the names: there may be passwords among the values.
    println!("  other properties: {:?}", found.advanced.properties.keys().collect::<Vec<_>>());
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
