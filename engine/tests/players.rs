//! Who plays on a server: how much, how to remove them and how to give them back their things.

mod common;

use common::origin::{Origin, put};
use common::*;
use engine::*;
use std::io::Read;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

async fn regular(engine: &Engine, id: &str, name: &str) -> Regular {
    engine.regulars(id).await.unwrap().into_iter().find(|r| r.name == name).unwrap_or_else(|| panic!("{name} does not come up"))
}

/// Joins, says something and leaves. Comes back once the server has saved what they were carrying.
async fn visit(engine: &Engine, address: &str, name: &str, says: &str) {
    let id = engine.snapshot().servers.remove(0).id;
    let before = engine.lines(&id, 0).last().map_or(0, |line| line.number);
    let mut there = play(address, name).await;
    until(engine, "they join", |s| s.servers[0].players.iter().any(|p| p.name == name)).await;
    there.write_all(format!("{says}\n").as_bytes()).await.unwrap();
    drop(there);
    // They are off the list before anything is saved. This is said once it is.
    let gone = format!("{name} left the game");
    until(engine, "they leave", |_| engine.lines(&id, before).iter().any(|line| line.text == gone)).await;
}

fn items(things: &Things) -> Vec<(&str, u32)> {
    things.items.iter().map(|(name, many)| (name.as_str(), *many)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_lost_their_things_gets_them_back() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("things"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Things")).await;
    assert!(engine.regulars(&id).await.unwrap().is_empty());
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;

    visit(&engine, &on.address, "Steve", "hello").await;
    let steve = regular(&engine, &id, "Steve").await;
    assert!(steve.owner && steve.things && !steve.banned && steve.since.is_none() && steve.last.is_some());
    assert_eq!(steve.played, Duration::from_secs(75 * 60), "what the game counts is what matters");
    engine.backup(&id).await.unwrap();

    // Dies with nothing to pick up.
    visit(&engine, &on.address, "Steve", "die").await;
    let lost = engine.belongings(&id, "Steve").await.unwrap();
    let now = lost.now.clone().unwrap();
    assert_eq!((now.level, now.items.len()), (0, 0));
    let [copy] = &lost.kept[..] else { panic!("{:?}", lost.kept) };
    assert_eq!(copy.things.level, 31);
    let had = [("Diamond Sword", 1), ("Diamond Pickaxe", 1), ("Cooked Beef", 23), ("Torch", 81), ("Diamond", 9)];
    assert_eq!(items(&copy.things), had, "stacks of the same thing are added up");

    // Is playing: leaves for a moment, because on leaving the game would save over it.
    let _still = play(&on.address, "Steve").await;
    until(&engine, "Steve", |s| matches!(&s.servers[0].events[0].what, What::Joined { .. })).await;
    assert!(regular(&engine, &id, "Steve").await.since.is_some());
    engine.give_back(&id, "Steve", &copy.from).await.unwrap();
    assert!(view(&engine, &id).players.is_empty());
    let orders = text(engine.server_folder(&id).unwrap().join("orders.txt"));
    assert!(orders.lines().any(|l| l.starts_with("kick Steve Your things are being given back")), "{orders}");
    let back = engine.belongings(&id, "Steve").await.unwrap();
    assert_eq!(back.now.as_ref(), Some(&copy.things));
    // They had already taken the debris out of their ender chest: it does not come out twice.
    let saved = std::fs::read_dir(engine.server_folder(&id).unwrap().join("world/playerdata")).unwrap().flatten().next().unwrap();
    let mut raw = vec![];
    flate2::read::GzDecoder::new(std::fs::File::open(saved.path()).unwrap()).read_to_end(&mut raw).unwrap();
    let raw = String::from_utf8_lossy(&raw);
    assert!(raw.contains("ender_pearl") && !raw.contains("ancient_debris"));
    let [undo] = &back.kept[..] else { panic!("the backup has the same as now: {:?}", back.kept) };
    assert!(matches!(undo.from, Keeper::Before(_)));
    assert_eq!(Some(&undo.things), lost.now.as_ref());
    assert_eq!(view(&engine, &id).events[0].what, What::GaveBack("Steve".into()));

    // And it is undone.
    engine.give_back(&id, "Steve", &undo.from).await.unwrap();
    assert_eq!(engine.belongings(&id, "Steve").await.unwrap().now.unwrap().level, 0);

    let error = engine.give_back(&id, "Steve", &Keeper::Before("../../bonfire.json".into())).await.unwrap_err().to_string();
    assert!(error.contains("There is nothing from Steve"), "{error}");
    let error = engine.give_back(&id, "Steve", &Keeper::Backup("../../../ajustes.json".into())).await.unwrap_err();
    assert!(!error.to_string().is_empty());
    let error = engine.belongings(&id, "Nobody").await.unwrap_err().to_string();
    assert!(error.contains("has nothing saved for Nobody"), "{error}");
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn kicks_and_bans_whoever_is_a_nuisance() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("kick"), Folder::new("kick-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Kick")).await;
    let error = engine.ban(&id, "Ana", true).await.unwrap_err().to_string();
    assert!(error.contains("Turn on the server"), "{error}");
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let friend = open(&away.0, &origin).await.unwrap();
    let code = engine.invite(&id, "Ana").await.unwrap();
    friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let there = until(&friend, "the address", |s| s.guests.first().is_some_and(|g| g.address.is_some())).await;
    let address = there.guests[0].address.clone().unwrap();
    visit(&engine, &on.address, "Steve", "hello").await;

    let _her = play(&address, "AnaMC").await;
    // The log is written after noting when they came.
    let came = |s: &Snapshot| matches!(&s.servers[0].events[0].what, What::Joined { player, .. } if player == "AnaMC");
    until(&engine, "Ana playing", came).await;
    let all = engine.regulars(&id).await.unwrap();
    let order: Vec<&str> = all.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(order, ["AnaMC", "Steve"], "whoever is playing goes first");
    assert_eq!((all[0].friend.as_deref(), all[0].owner, all[1].owner), (Some("Ana"), false, true));

    engine.kick(&id, "AnaMC").await.unwrap();
    until(&engine, "they leave", |s| s.servers[0].players.is_empty()).await;
    assert!(engine.kick(&id, "AnaMC").await.unwrap_err().to_string().contains("is no longer playing"));
    // Kicking does not close the door.
    let _again = play(&address, "AnaMC").await;
    until(&engine, "Ana playing", |s| s.servers[0].players.len() == 1).await;

    engine.ban(&id, "AnaMC", true).await.unwrap();
    until(&engine, "they leave", |s| s.servers[0].players.is_empty()).await;
    knock(&address, "AnaMC").await;
    assert!(regular(&engine, &id, "AnaMC").await.banned);
    engine.ban(&id, "AnaMC", false).await.unwrap();
    assert!(!regular(&engine, &id, "AnaMC").await.banned);
    let events: Vec<What> = view(&engine, &id).events.into_iter().map(|e| e.what).collect();
    for what in [What::Kicked("AnaMC".into()), What::Banned("AnaMC".into()), What::Pardoned("AnaMC".into())] {
        assert!(events.contains(&what), "{what:?} is missing");
    }

    // Banning someone who never joined also works. And a name does not carry another command
    // inside.
    engine.ban(&id, "Annoying", true).await.unwrap();
    let bad = regular(&engine, &id, "Annoying").await;
    assert!(bad.banned && !bad.things && bad.last.is_none());
    for trick in ["@a", "Ana stop", "Ana\nstop", ""] {
        assert!(engine.ban(&id, trick, true).await.is_err(), "“{trick}”");
    }
    let orders = text(engine.server_folder(&id).unwrap().join("orders.txt"));
    assert!(!orders.contains("ban @a") && !orders.lines().any(|l| l == "stop"), "{orders}");

    // After their access is removed they stay on the list, without an invite.
    engine.revoke(&id, "Ana").await.unwrap();
    let gone = regular(&engine, &id, "AnaMC").await;
    assert_eq!((gone.friend, gone.last.is_some()), (None, true));
    engine.shutdown().await;
    friend.shutdown().await;

    // What was played is remembered next time.
    let later = Folder::new("kick-later");
    for file in ["bonfire.json", "jugadores.json"] {
        let path = format!("servidores/{id}/{file}");
        put(&later.0, &path, std::fs::read(home.0.join(&path)).unwrap());
    }
    let engine = open(&later.0, &origin).await.unwrap();
    let all = engine.regulars(&id).await.unwrap();
    let names: Vec<&str> = all.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["AnaMC", "Steve"], "without the world, what bonfire wrote down is left");
    assert!(all.iter().all(|r| r.last.is_some() && r.since.is_none() && !r.things), "{all:?}");
    engine.shutdown().await;
}
