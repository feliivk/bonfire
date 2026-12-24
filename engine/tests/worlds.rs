//! The world a server starts with: a new one, one already owned or a downloaded map.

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
async fn carries_on_a_world_with_the_rules_it_had() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("follow"), Folder::new("worlds"));
    let saves = disk.0.join("saves");
    pc::world(&saves.join("house"), "The lake house", "1.20.1");
    put(&saves.join("house"), "DIM-1/region/r.0.0.mca", "lava");
    put(&saves, "loose.txt", "it is not a world");
    let places = Places { saves: Some(saves.clone()), launchers: vec![pc::prism(&disk.0)], ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();
    let list = async || {
        let all = engine.worlds("minecraft").await;
        all.into_iter().map(|w| (w.name, w.place)).collect::<Vec<_>>()
    };
    let of = |name: &str, place: &str| (name.to_string(), place.to_string());
    let elsewhere = [of("The lake house", ""), of("One from the future", "Cursed Walking"), of("The shelter", "Cursed Walking")];
    let mut found = list().await;
    found.sort_by_key(|w| elsewhere.iter().position(|e| e == w));
    assert_eq!(found, elsewhere);

    // The server's version calls its rules something else.
    let id = installed(&engine, with_world("House", "26.3", &[], saves.join("house"))).await;
    assert_eq!(chosen(&engine, &id, "conservar"), Some(Value::Bool(true)));
    assert_eq!((chosen(&engine, &id, "dificultad"), chosen(&engine, &id, "modo")), (word("hard"), word("survival")));
    let files = engine.server_folder(&id).unwrap();
    assert_eq!(text(files.join("world/DIM-1/region/r.0.0.mca")), "lava");
    assert!(!files.join("world/session.lock").exists());
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;
    let orders = text(files.join("orders.txt"));
    assert!(!orders.contains("keep_inventory"), "it was already set: {orders}");
    assert!(text(files.join("server.properties")).contains("difficulty=hard"));
    assert!(list().await.contains(&of("House", "Another server")), "works for another server too");

    // What is chosen in the window wins, and the game has to be told.
    let id = installed(&engine, with_world("Another", "26.3", &[("conservar", Value::Bool(false))], saves.join("house"))).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    ordered(&files, "gamerule keep_inventory false").await;
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;

    let old = engine.create(with_world("Old", "1.20", &[], saves.join("house"))).unwrap_err();
    assert!(old.to_string().contains("1.20.1"), "{old}");
    engine.shutdown().await;
}

/// Copied while the game writes it, a world would come out with parts from two moments.
#[tokio::test(flavor = "multi_thread")]
async fn a_world_open_somewhere_else_is_not_copied() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("playing"), Folder::new("wants-it"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Playing")).await;
    let files = engine.server_folder(&id).unwrap();
    pc::world(&files.join("world"), "The lake house", "26.3");
    put(&files, "start.bat", "java -jar server.jar nogui");
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;

    // To another bonfire, that server is just a folder: only the world's lock says it is on.
    let other = open(&away.0, &origin).await.unwrap();
    let lock = files.join("world/session.lock");
    let usual = lock.metadata().unwrap().permissions();
    if cfg!(unix) {
        // Another user's server lets this one read and nothing else.
        let mut locked = usual.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&lock, locked).unwrap();
    }
    let found = other.look("minecraft", &files).await.unwrap();
    std::fs::set_permissions(&lock, usual).unwrap();
    assert!(found.running);
    let refused = other.create(new("Copy", NewWay::Import(Box::new(found)))).unwrap_err().to_string();
    assert!(refused.contains("That server is on"), "{refused}");
    let follow = || with_world("House", "26.3", &[], files.join("world"));
    let refused = other.create(follow()).unwrap_err().to_string();
    assert!(refused.contains("“The lake house” is open"), "{refused}");
    assert!(other.snapshot().servers.is_empty());

    // The lock file is still there with the server off, and holds nobody back.
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;
    assert!(lock.exists());
    assert!(!other.look("minecraft", &files).await.unwrap().running);
    installed(&other, follow()).await;
    engine.shutdown().await;
    other.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn starts_with_a_downloaded_map() {
    let (origin, home, down) = (Origin::start(0, Duration::ZERO).await, Folder::new("map"), Folder::new("mapas"));
    put(&down.0, "The tower v2.zip", pc::map("The tower"));
    put(&down.0, "server-pack.zip", pc::server_pack("1.0"));
    let places = Places { downloads: Some(down.0.clone()), ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();
    let file = down.0.join("The tower v2.zip");

    // Each thing shows up only where it is useful, whatever is looked at first.
    for _ in 0..2 {
        let (servers, maps) = (engine.arrivals("minecraft").await.list, engine.arrived_worlds("minecraft").await.list);
        assert_eq!((servers.len(), maps.len()), (1, 1));
        let Arrived::World(world) = &maps[0].what else { panic!("{maps:?}") };
        assert_eq!((world.name.as_str(), world.version.as_deref(), &world.folder), ("The tower", Some("1.20.1"), &file));
    }
    let lost = engine.look("minecraft", &file).await.unwrap_err();
    assert!(lost.to_string().contains("a world, not a server"), "{lost}");

    let id = installed(&engine, with_world("Tower", "1.20.1", &[], file.clone())).await;
    let files = engine.server_folder(&id).unwrap();
    assert!(files.join("world/level.dat").exists() && files.join("world/datapacks/rules.zip").exists());
    assert!(!files.join("world/README.txt").exists() && file.exists());
    // As its maker left it, and with what almost everyone needs.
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
async fn a_new_world_comes_out_as_asked() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("new"));
    let engine = open(&home.0, &origin).await.unwrap();
    let wanted = [
        ("semilla", Value::Text("hello".into())),
        ("terreno", Value::Text("minecraft:large_biomes".into())),
        ("estructuras", Value::Bool(false)),
        ("borde", Value::Text("2500".into())),
        ("una_vida", Value::Bool(true)),
    ];
    let settings: BTreeMap<String, Value> = wanted.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let way = NewWay::Scratch { kind: "vanilla".into(), version: "26.3".into(), settings, world: None };
    let id = installed(&engine, new("Small", way)).await;
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let lines = text(engine.server_folder(&id).unwrap().join("server.properties"));
    let expected = [
        "level-seed=hello",
        "level-type=minecraft\\:large_biomes",
        "generate-structures=false",
        "max-world-size=2500",
        "hardcore=true",
    ];
    for line in expected {
        assert!(lines.contains(line) || lines.contains(&line.replace('\\', "")), "{line} is missing: {lines}");
    }
    // The terrain is already made; the border can be moved.
    assert!(engine.set(&id, "estructuras", Value::Bool(true)).is_err());
    engine.set(&id, "borde", Value::Text("5000".into())).unwrap();
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_setting_does_not_overwrite_hand_edits() {
    let (origin, before, after) = (Origin::start(0, Duration::ZERO).await, Folder::new("by-hand"), Folder::new("by-hand-2"));
    let first = open(&before.0, &origin).await.unwrap();
    let id = installed(&first, basic("From before")).await;
    first.set(&id, "jugadores", Value::Int(6)).unwrap();
    first.shutdown().await;

    // The same server, opened with the next version.
    let home = after.0.join("servidores").join(&id);
    let own = "max-world-size=3000\ngenerate-structures=false\nview-distance=16\nmax-players=99\nmotd=A bonfire among friends\n";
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
    assert_eq!(record.settings.get("jugadores"), Some(&Value::Int(6)), "what was chosen in the window wins");
    // It is not one of the options, so it stays as it was.
    assert_eq!(record.advanced.properties.get("max-world-size").map(String::as_str), Some("3000"));
    assert!(!record.settings.contains_key("borde") && !record.settings.contains_key("mensaje"));
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let lines = text(file);
    for line in ["max-world-size=3000", "generate-structures=false", "view-distance=16", "max-players=6"] {
        assert!(lines.contains(line), "{line} is missing: {lines}");
    }
    engine.shutdown().await;
}

/// Deleting is the only thing that takes away a whole world with all its backups.
#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_server_takes_only_its_own() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("delete"));
    let engine = open(&home.0, &origin).await.unwrap();
    let (keep, gone) = (installed(&engine, basic("Keep")).await, installed(&engine, basic("Gone")).await);
    let copies = |id: &str| -> Vec<String> {
        let all = std::fs::read_dir(home.0.join("copias").join(id)).into_iter().flatten().flatten();
        let mut names: Vec<String> = all.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    };
    let level = |id: &str| text(home.0.join("servidores").join(id).join("servidor/world/level.dat"));
    for id in [&keep, &gone] {
        put(&engine.server_folder(id).unwrap(), "world/level.dat", id.as_str());
        engine.backup(id).await.unwrap();
        engine.backup(id).await.unwrap();
    }
    let (kept, both) = (copies(&keep), copies(&gone));
    assert_eq!((kept.len(), both.len()), (2, 2));

    // While it is on, nothing of it is touched.
    engine.start(&gone).await.unwrap();
    until(&engine, "it turns on", |s| s.servers.iter().any(|v| v.id == gone && v.phase == Phase::On)).await;
    let error = engine.delete(&gone).await.unwrap_err().to_string();
    assert!(error.contains("Turn off the server"), "{error}");
    assert_eq!((level(&gone), copies(&gone)), (gone.clone(), both.clone()));
    engine.stop(&gone).await.unwrap();
    // It writes it down after everything else, and only then are its files let go.
    until(&engine, "it turns off", |s| s.servers.iter().any(|v| v.id == gone && v.events[0].what == What::Off)).await;

    // A backup goes on its own, and once it is gone deleting it again is no failure.
    for _ in 0..2 {
        engine.delete_backup(&gone, &both[0]).await.unwrap();
        assert_eq!((copies(&gone), view(&engine, &gone).backups.len()), (both[1..].to_vec(), 1));
    }
    assert_eq!(level(&gone), gone);

    engine.delete(&gone).await.unwrap();
    assert!(!home.0.join("servidores").join(&gone).exists() && !home.0.join("copias").join(&gone).exists());
    assert_eq!(engine.snapshot().servers.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), [&keep]);
    assert_eq!((level(&keep), copies(&keep)), (keep.clone(), kept));
    assert!(engine.delete(&gone).await.is_err(), "there is no such server any more");
    engine.shutdown().await;
}
