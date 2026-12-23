//! El mundo con el que empieza un servidor: uno nuevo, uno que ya se tenía o un
//! mapa descargado.

mod common;

use common::origin::{Origin, pc, put};
use common::*;
use engine::profile::Value;
use engine::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

fn with_world(name: &str, version: &str, settings: &[(&str, Value)], world: PathBuf) -> NewServer {
    let settings = settings.iter().map(|(key, value)| (key.to_string(), value.clone())).collect();
    new(name, NewWay::Scratch { kind: "vanilla".into(), version: version.into(), settings, world: Some(world) })
}

fn chosen(engine: &Engine, id: &str, key: &str) -> Option<Value> {
    view(engine, id).record.settings.get(key).cloned()
}

fn word(text: &str) -> Option<Value> {
    Some(Value::Text(text.into()))
}

#[tokio::test(flavor = "multi_thread")]
async fn sigue_un_mundo_con_las_reglas_que_tenia() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("seguir"), Folder::new("mundos"));
    let saves = disk.0.join("saves");
    pc::world(&saves.join("casa"), "La casa del lago", "1.20.1");
    put(&saves.join("casa"), "DIM-1/region/r.0.0.mca", "lava");
    put(&saves, "suelto.txt", "no es un mundo");
    let places = Places { saves: Some(saves.clone()), launchers: vec![pc::prism(&disk.0)], ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();
    let list = async || {
        let all = engine.worlds("minecraft").await;
        all.into_iter().map(|w| (w.name, w.place)).collect::<Vec<_>>()
    };
    let of = |name: &str, place: &str| (name.to_string(), place.to_string());
    let elsewhere = [of("La casa del lago", ""), of("Uno del futuro", "Cursed Walking"), of("El refugio", "Cursed Walking")];
    let mut found = list().await;
    found.sort_by_key(|w| elsewhere.iter().position(|e| e == w));
    assert_eq!(found, elsewhere);

    // La versión del servidor llama de otra manera a sus reglas.
    let id = installed(&engine, with_world("Casa", "26.3", &[], saves.join("casa"))).await;
    assert_eq!(chosen(&engine, &id, "conservar"), Some(Value::Bool(true)));
    assert_eq!((chosen(&engine, &id, "dificultad"), chosen(&engine, &id, "modo")), (word("hard"), word("survival")));
    let files = engine.server_folder(&id).unwrap();
    assert_eq!(text(files.join("world/DIM-1/region/r.0.0.mca")), "lava");
    assert!(!files.join("world/session.lock").exists());
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;
    let orders = text(files.join("ordenes.txt"));
    assert!(!orders.contains("keep_inventory"), "ya estaba puesta: {orders}");
    assert!(text(files.join("server.properties")).contains("difficulty=hard"));
    assert!(list().await.contains(&of("Casa", "Otro servidor")), "también vale para otro servidor");

    // Lo que se elige en la ventana manda, y hay que decírselo al juego.
    let id = installed(&engine, with_world("Otra", "26.3", &[("conservar", Value::Bool(false))], saves.join("casa"))).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    ordered(&files, "gamerule keep_inventory false").await;
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;

    let old = engine.create(with_world("Vieja", "1.20", &[], saves.join("casa"))).unwrap_err();
    assert!(old.to_string().contains("1.20.1"), "{old}");
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn empieza_con_un_mapa_descargado() {
    let (origin, home, down) = (Origin::start(0, Duration::ZERO).await, Folder::new("mapa"), Folder::new("mapas"));
    put(&down.0, "La torre v2.zip", pc::map("La torre"));
    put(&down.0, "server-pack.zip", pc::server_pack("1.0"));
    let places = Places { downloads: Some(down.0.clone()), ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();
    let file = down.0.join("La torre v2.zip");

    // Cada cosa sale solo donde sirve, se mire primero lo que se mire.
    for _ in 0..2 {
        let (servers, maps) = (engine.arrivals("minecraft").await.list, engine.arrived_worlds("minecraft").await.list);
        assert_eq!((servers.len(), maps.len()), (1, 1));
        let Arrived::World(world) = &maps[0].what else { panic!("{maps:?}") };
        assert_eq!((world.name.as_str(), world.version.as_deref(), &world.folder), ("La torre", Some("1.20.1"), &file));
    }
    let lost = engine.look("minecraft", &file).await.unwrap_err();
    assert!(lost.to_string().contains("un mundo, no un servidor"), "{lost}");

    let id = installed(&engine, with_world("Torre", "1.20.1", &[], file.clone())).await;
    let files = engine.server_folder(&id).unwrap();
    assert!(files.join("world/level.dat").exists() && files.join("world/datapacks/reglas.zip").exists());
    assert!(!files.join("world/LEEME.txt").exists() && file.exists());
    // Como lo dejó quien lo hizo, y con lo que casi todos necesitan.
    assert_eq!(
        (chosen(&engine, &id, "modo"), chosen(&engine, &id, "bloques_comandos")),
        (word("adventure"), Some(Value::Bool(true)))
    );
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let lines = text(files.join("server.properties"));
    assert!(lines.contains("enable-command-block=true") && lines.contains("gamemode=adventure"), "{lines}");
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn un_mundo_nuevo_sale_como_se_pide() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("nuevo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let wanted = [
        ("semilla", Value::Text("hola".into())),
        ("terreno", Value::Text("minecraft:large_biomes".into())),
        ("estructuras", Value::Bool(false)),
        ("borde", Value::Text("2500".into())),
        ("una_vida", Value::Bool(true)),
    ];
    let settings: BTreeMap<String, Value> = wanted.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let way = NewWay::Scratch { kind: "vanilla".into(), version: "26.3".into(), settings, world: None };
    let id = installed(&engine, new("Pequeño", way)).await;
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let lines = text(engine.server_folder(&id).unwrap().join("server.properties"));
    let expected = [
        "level-seed=hola",
        "level-type=minecraft\\:large_biomes",
        "generate-structures=false",
        "max-world-size=2500",
        "hardcore=true",
    ];
    for line in expected {
        assert!(lines.contains(line) || lines.contains(&line.replace('\\', "")), "falta {line}: {lines}");
    }
    // El terreno ya está hecho; el borde se puede mover.
    assert!(engine.set(&id, "estructuras", Value::Bool(true)).is_err());
    engine.set(&id, "borde", Value::Text("5000".into())).unwrap();
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn un_ajuste_nuevo_no_pisa_lo_escrito_a_mano() {
    let (origin, before, after) = (Origin::start(0, Duration::ZERO).await, Folder::new("a-mano"), Folder::new("a-mano-2"));
    let first = open(&before.0, &origin).await.unwrap();
    let id = installed(&first, basic("De antes")).await;
    first.set(&id, "jugadores", Value::Int(6)).unwrap();
    first.shutdown().await;

    // El mismo servidor, abierto con la versión siguiente.
    let home = after.0.join("servidores").join(&id);
    let own = "max-world-size=3000\ngenerate-structures=false\nview-distance=16\nmax-players=99\nmotd=Una fogata entre amigos\n";
    put(&home, "servidor/server.properties", own);
    for file in ["bonfire.json", "servidor/server.jar", "servidor/eula.txt"] {
        std::fs::copy(before.0.join("servidores").join(&id).join(file), home.join(file)).unwrap();
    }
    let file = home.join("servidor/server.properties");
    let engine = open(&after.0, &origin).await.unwrap();
    let record = view(&engine, &id).record;
    assert_eq!(
        (record.settings.get("estructuras"), record.settings.get("vista")),
        (Some(&Value::Bool(false)), Some(&Value::Int(16)))
    );
    assert_eq!(record.settings.get("jugadores"), Some(&Value::Int(6)), "lo elegido en la ventana manda");
    // No es una de las opciones, así que se queda como estaba.
    assert_eq!(record.advanced.properties.get("max-world-size").map(String::as_str), Some("3000"));
    assert!(!record.settings.contains_key("borde") && !record.settings.contains_key("mensaje"));
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let lines = text(file);
    for line in ["max-world-size=3000", "generate-structures=false", "view-distance=16", "max-players=6"] {
        assert!(lines.contains(line), "falta {line}: {lines}");
    }
    engine.shutdown().await;
}
