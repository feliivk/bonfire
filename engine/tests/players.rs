//! Quién juega en un servidor: cuánto, cómo sacarlo y cómo devolverle lo suyo.

mod common;

use common::origin::{Origin, put};
use common::*;
use engine::*;
use std::io::Read;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

async fn regular(engine: &Engine, id: &str, name: &str) -> Regular {
    engine.regulars(id).await.unwrap().into_iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no sale {name}"))
}

/// Entra, dice algo y se va. Vuelve cuando el servidor ya guardó lo que llevaba.
async fn visit(engine: &Engine, address: &str, name: &str, says: &str) {
    let mut there = play(address, name).await;
    until(engine, "que entre", |s| s.servers[0].players.iter().any(|p| p.name == name)).await;
    there.write_all(format!("{says}\n").as_bytes()).await.unwrap();
    drop(there);
    until(engine, "que salga", |s| s.servers[0].players.iter().all(|p| p.name != name)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
}

fn items(things: &Things) -> Vec<(&str, u32)> {
    things.items.iter().map(|(name, many)| (name.as_str(), *many)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quien_perdio_sus_cosas_se_le_devuelven() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("cosas"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Cosas")).await;
    assert!(engine.regulars(&id).await.unwrap().is_empty());
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;

    visit(&engine, &on.address, "Steve", "hola").await;
    let steve = regular(&engine, &id, "Steve").await;
    assert!(steve.owner && steve.things && !steve.banned && steve.since.is_none() && steve.last.is_some());
    assert_eq!(steve.played, Duration::from_secs(75 * 60), "manda lo que cuenta el juego");
    engine.backup(&id).await.unwrap();

    // Muere sin nada que recoger.
    visit(&engine, &on.address, "Steve", "muero").await;
    let lost = engine.belongings(&id, "Steve").await.unwrap();
    let now = lost.now.clone().unwrap();
    assert_eq!((now.level, now.items.len()), (0, 0));
    let [copy] = &lost.kept[..] else { panic!("{:?}", lost.kept) };
    assert_eq!(copy.things.level, 31);
    let had = [("Diamond Sword", 1), ("Diamond Pickaxe", 1), ("Cooked Beef", 23), ("Torch", 81), ("Diamond", 9)];
    assert_eq!(items(&copy.things), had, "los montones de lo mismo se suman");

    // Está jugando: sale un momento, porque al salir el juego guardaría encima.
    let _still = play(&on.address, "Steve").await;
    until(&engine, "Steve", |s| matches!(&s.servers[0].events[0].what, What::Joined { .. })).await;
    assert!(regular(&engine, &id, "Steve").await.since.is_some());
    engine.give_back(&id, "Steve", &copy.from).await.unwrap();
    assert!(view(&engine, &id).players.is_empty());
    let orders = text(engine.server_folder(&id).unwrap().join("ordenes.txt"));
    assert!(orders.lines().any(|l| l.starts_with("kick Steve Te están devolviendo")), "{orders}");
    let back = engine.belongings(&id, "Steve").await.unwrap();
    assert_eq!(back.now.as_ref(), Some(&copy.things));
    // De su cofre de ender ya había sacado los escombros: no salen dos veces.
    let saved = std::fs::read_dir(engine.server_folder(&id).unwrap().join("world/playerdata")).unwrap().flatten().next().unwrap();
    let mut raw = vec![];
    flate2::read::GzDecoder::new(std::fs::File::open(saved.path()).unwrap()).read_to_end(&mut raw).unwrap();
    let raw = String::from_utf8_lossy(&raw);
    assert!(raw.contains("ender_pearl") && !raw.contains("ancient_debris"));
    let [undo] = &back.kept[..] else { panic!("la copia lleva lo mismo que ahora: {:?}", back.kept) };
    assert!(matches!(undo.from, Keeper::Before(_)));
    assert_eq!(Some(&undo.things), lost.now.as_ref());
    assert_eq!(view(&engine, &id).events[0].what, What::GaveBack("Steve".into()));

    // Y se deshace.
    engine.give_back(&id, "Steve", &undo.from).await.unwrap();
    assert_eq!(engine.belongings(&id, "Steve").await.unwrap().now.unwrap().level, 0);

    let error = engine.give_back(&id, "Steve", &Keeper::Before("../../bonfire.json".into())).await.unwrap_err().to_string();
    assert!(error.contains("no hay nada de Steve"), "{error}");
    let error = engine.give_back(&id, "Steve", &Keeper::Backup("../../../ajustes.json".into())).await.unwrap_err();
    assert!(!error.to_string().is_empty());
    let error = engine.belongings(&id, "Nadie").await.unwrap_err().to_string();
    assert!(error.contains("no guarda nada de Nadie"), "{error}");
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn echa_y_veta_a_quien_molesta() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("echar"), Folder::new("echar-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Echar")).await;
    let error = engine.ban(&id, "Ana", true).await.unwrap_err().to_string();
    assert!(error.contains("Enciende el servidor"), "{error}");
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let friend = open(&away.0, &origin).await.unwrap();
    let code = engine.invite(&id, "Ana").await.unwrap();
    friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let there = until(&friend, "la dirección", |s| s.guests.first().is_some_and(|g| g.address.is_some())).await;
    let address = there.guests[0].address.clone().unwrap();
    visit(&engine, &on.address, "Steve", "hola").await;

    let _her = play(&address, "AnaMC").await;
    until(&engine, "Ana jugando", |s| s.servers[0].players.len() == 1).await;
    let all = engine.regulars(&id).await.unwrap();
    let order: Vec<&str> = all.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(order, ["AnaMC", "Steve"], "primero quien está jugando");
    assert_eq!((all[0].friend.as_deref(), all[0].owner, all[1].owner), (Some("Ana"), false, true));

    engine.kick(&id, "AnaMC").await.unwrap();
    until(&engine, "que se vaya", |s| s.servers[0].players.is_empty()).await;
    assert!(engine.kick(&id, "AnaMC").await.unwrap_err().to_string().contains("ya no está jugando"));
    // Echar no cierra la puerta.
    let _again = play(&address, "AnaMC").await;
    until(&engine, "Ana jugando", |s| s.servers[0].players.len() == 1).await;

    engine.ban(&id, "AnaMC", true).await.unwrap();
    until(&engine, "que se vaya", |s| s.servers[0].players.is_empty()).await;
    knock(&address, "AnaMC").await;
    assert!(regular(&engine, &id, "AnaMC").await.banned);
    engine.ban(&id, "AnaMC", false).await.unwrap();
    assert!(!regular(&engine, &id, "AnaMC").await.banned);
    let events: Vec<What> = view(&engine, &id).events.into_iter().map(|e| e.what).collect();
    for what in [What::Kicked("AnaMC".into()), What::Banned("AnaMC".into()), What::Pardoned("AnaMC".into())] {
        assert!(events.contains(&what), "falta {what:?}");
    }

    // Vetar a quien nunca entró también vale. Y un nombre no lleva otra orden dentro.
    engine.ban(&id, "Molesto", true).await.unwrap();
    let bad = regular(&engine, &id, "Molesto").await;
    assert!(bad.banned && !bad.things && bad.last.is_none());
    for trick in ["@a", "Ana stop", "Ana\nstop", ""] {
        assert!(engine.ban(&id, trick, true).await.is_err(), "«{trick}»");
    }
    let orders = text(engine.server_folder(&id).unwrap().join("ordenes.txt"));
    assert!(!orders.contains("ban @a") && !orders.lines().any(|l| l == "stop"), "{orders}");

    // Al quitarle el acceso sigue en la lista, sin invitación.
    engine.revoke(&id, "Ana").await.unwrap();
    let gone = regular(&engine, &id, "AnaMC").await;
    assert_eq!((gone.friend, gone.last.is_some()), (None, true));
    engine.shutdown().await;
    friend.shutdown().await;

    // Lo jugado se recuerda la próxima vez.
    let later = Folder::new("echar-luego");
    for file in ["bonfire.json", "jugadores.json"] {
        let path = format!("servidores/{id}/{file}");
        put(&later.0, &path, std::fs::read(home.0.join(&path)).unwrap());
    }
    let engine = open(&later.0, &origin).await.unwrap();
    let all = engine.regulars(&id).await.unwrap();
    let names: Vec<&str> = all.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["AnaMC", "Steve"], "sin el mundo, queda lo que apuntó bonfire");
    assert!(all.iter().all(|r| r.last.is_some() && r.since.is_none() && !r.things), "{all:?}");
    engine.shutdown().await;
}
