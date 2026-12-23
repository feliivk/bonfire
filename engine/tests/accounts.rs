//! Who is who: which account each one joins with and which one is given permission.

mod common;

use common::origin::Origin;
use common::*;
use engine::profile::Value;
use engine::*;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// Another PC with an invite for that name, and the address it comes in through.
async fn guest(engine: &Engine, origin: &Origin, away: &Folder, id: &str, name: &str) -> (Engine, String) {
    let friend = open(&away.0, origin).await.unwrap();
    let code = engine.invite(id, name).await.unwrap();
    friend.join_at(&code, engine.host_addr(id)).unwrap();
    let there = until(&friend, "the address", |s| s.guests.first().is_some_and(|g| g.address.is_some())).await;
    (friend, there.guests[0].address.clone().unwrap())
}

async fn empty(engine: &Engine) {
    until(engine, "nobody is left", |s| s.servers[0].players.is_empty()).await;
}

/// Joins for a moment and leaves.
async fn visit(engine: &Engine, address: &str, name: &str) {
    let inside = play(address, name).await;
    until(engine, "they join", |s| s.servers[0].players.iter().any(|p| p.name == name)).await;
    drop(inside);
    empty(engine).await;
}

/// The commands the server has received.
fn orders(engine: &Engine, id: &str) -> Vec<String> {
    text(engine.server_folder(id).unwrap().join("orders.txt")).lines().map(String::from).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_player_manages_to_type_gives_no_permissions() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("pretend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Pretend")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let me = play(&on.address, "Steve").await;
    ordered(&files, "op Steve").await;

    // A named horse that moves strangely, and a line just like the game's from a place where there
    // is nobody.
    for line in [
        "WARN Ana[/127.0.0.1:1] logged in with entity id (vehicle of Ana) moved wrongly! 0.31",
        "INFO Ana[/127.0.0.1:1] logged in with entity id 7 at ([world]0.5, 64.0, 0.5)",
        "INFO both are here",
    ] {
        engine.command(&id, &format!("write {line}")).unwrap();
    }
    until(&engine, "the lines", |_| engine.lines(&id, 0).iter().any(|l| l.text == "both are here")).await;
    let owner = view(&engine, &id).record.owner.clone();
    assert_eq!((owner.player.as_deref(), owner.pending), (Some("Steve"), None));

    // Someone in the house really plays on this PC, with another account.
    drop(me);
    until(&engine, "they leave", |s| s.servers[0].players.iter().all(|p| p.name != "Steve")).await;
    let _her = play(&on.address, "Ana").await;
    until(&engine, "the other account", |s| s.servers[0].record.owner.pending.as_deref() == Some("Ana")).await;
    let all = orders(&engine, &id);
    assert!(!all.iter().any(|o| o == "op Ana" || o == "deop Steve"), "{all:?}");

    engine.accept_account(&id, None).unwrap();
    ordered(&files, "op Ana").await;
    ordered(&files, "deop Steve").await;
    let owner = view(&engine, &id).record.owner.clone();
    assert_eq!((owner.player.as_deref(), owner.pending), (Some("Ana"), None));
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_account_checks_the_name_is_not_enough() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("names"), Folder::new("names-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Names")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.set(&id, "cuentas", Value::Bool(false)).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let (friend, address) = guest(&engine, &origin, &away, &id, "Luis").await;

    let me = play(&on.address, "Steve").await;
    ordered(&files, "op Steve").await;
    drop(me);
    // Is in charge only while playing from here.
    ordered(&files, "deop Steve").await;

    let _luis = play(&address, "Steve").await;
    let posed = What::Posed { player: "Steve".into(), friend: Some("Luis".into()) };
    until(&engine, "the notice", |s| s.servers[0].events.iter().any(|e| e.what == posed)).await;
    empty(&engine).await;
    let all = orders(&engine, &id);
    assert!(all.iter().any(|o| o.starts_with("kick Steve ")), "{all:?}");
    assert_eq!(all.iter().filter(|o| *o == "op Steve").count(), 1, "{all:?}");
    assert_eq!(view(&engine, &id).record.friends["Luis"].player, None, "it does not become their account");
    // With their own they can play.
    let _luis = play(&address, "Luis_1").await;
    until(&engine, "Luis", |s| s.servers[0].friends[0].playing.as_deref() == Some("Luis_1")).await;
    engine.shutdown().await;
    friend.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_to_a_backup_does_not_bring_back_permissions() {
    let (origin, home, away) =
        (Origin::start(0, Duration::ZERO).await, Folder::new("permissions"), Folder::new("permissions-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Permissions")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let (friend, address) = guest(&engine, &origin, &away, &id, "Luis").await;
    engine.allow(&id, Some("Luis"), |a| a.operator = true).unwrap();
    let luis = play(&address, "Luis_1").await;
    ordered(&files, "op Luis_1").await;
    engine.backup(&id).await.unwrap();

    // They misbehaved.
    engine.ban(&id, "Luis_1", true).await.unwrap();
    empty(&engine).await;
    drop(luis);
    engine.revoke(&id, "Luis").await.unwrap();
    ordered(&files, "deop Luis_1").await;
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;
    let copy = view(&engine, &id).backups[0].file.clone();
    engine.restore(&id, &copy, false).await.unwrap();
    assert!(!text(files.join("ops.json")).contains("Luis_1"));
    assert!(text(files.join("banned-players.json")).contains("Luis_1"));
    engine.shutdown().await;
    friend.shutdown().await;
}

/// The operators the game has noted, with their account type.
fn operators(files: &Path) -> Vec<(String, char)> {
    let all: Vec<serde_json::Value> = serde_json::from_str(&text(files.join("ops.json"))).unwrap_or_default();
    let kind = |one: &serde_json::Value| one["uuid"].as_str().and_then(|id| id.split('-').nth(2)?.chars().next());
    all.iter().map(|one| (one["name"].as_str().unwrap().into(), kind(one).unwrap())).collect()
}

async fn settled(files: &Path, wanted: &[(&str, char)]) {
    let wanted: Vec<(String, char)> = wanted.iter().map(|(name, kind)| (name.to_string(), *kind)).collect();
    for _ in 0..200 {
        if operators(files) == wanted {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the operators are {:?}, and not {wanted:?}: {}", operators(files), text(files.join("orders.txt")));
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_first_from_their_other_pc_also_rules_on_this_one() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("another-pc"), Folder::new("another-pc-2"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Two PCs")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let (friend, address) = guest(&engine, &origin, &away, &id, "Notebook").await;
    visit(&engine, &address, "Steve").await;
    assert_eq!(view(&engine, &id).record.friends["Notebook"].player.as_deref(), Some("Steve"));

    // It could be a visiting friend: it is asked, and until then they are given nothing.
    let me = play(&on.address, "Steve").await;
    until(&engine, "the question", |s| s.servers[0].record.owner.pending.as_deref() == Some("Steve")).await;
    assert!(operators(&files).is_empty() && !orders(&engine, &id).contains(&"op Steve".to_string()));
    engine.accept_account(&id, None).unwrap();
    settled(&files, &[("Steve", '4')]).await;

    // Joining through the other invite, which gives no permission, does not take it away.
    drop(me);
    empty(&engine).await;
    visit(&engine, &address, "Steve").await;
    let all = orders(&engine, &id);
    assert_eq!(all.iter().filter(|o| o.ends_with("op Steve")).count(), 1, "{all:?}");

    // A change and its opposite, with the game busy: the last one counts.
    std::fs::write(files.join("slow.txt"), "300").unwrap();
    engine.allow(&id, None, |a| a.operator = false).unwrap();
    engine.allow(&id, None, |a| a.operator = true).unwrap();
    ordered(&files, "deop Steve").await;
    settled(&files, &[("Steve", '4')]).await;
    engine.shutdown().await;
    friend.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_permission_follows_the_account_even_if_checks_change() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("switch-accounts"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Cambio")).await;
    let files = engine.server_folder(&id).unwrap();
    let turn = async |checked: bool| {
        if view(&engine, &id).phase == Phase::On {
            engine.stop(&id).await.unwrap();
            phase(&engine, Phase::Off).await;
        }
        engine.set(&id, "cuentas", Value::Bool(checked)).unwrap();
        engine.start(&id).await.unwrap();
        phase(&engine, Phase::On).await.address
    };
    let _me = play(&turn(true).await, "Steve").await;
    settled(&files, &[("Steve", '4')]).await;

    // Without checking them, nobody has it until they join. Even if it closed with that person
    // inside: whoever arrived first with their name would be one.
    let address = turn(false).await;
    assert_eq!(operators(&files), []);
    let _me = play(&address, "Steve").await;
    settled(&files, &[("Steve", '3')]).await;
    let address = turn(false).await;
    assert_eq!(operators(&files), []);
    let _me = play(&address, "Steve").await;
    settled(&files, &[("Steve", '3')]).await;

    // On return, the game still remembers the previous account, and that one is no good.
    let address = turn(true).await;
    let _me = play(&address, "Steve").await;
    until(&engine, "the permission of the good one", |_| operators(&files).contains(&("Steve".into(), '4'))).await;
    assert!(view(&engine, &id).record.owner.operator);
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn impersonating_who_is_in_charge_leaves_no_extra_operator() {
    let (origin, home, away) =
        (Origin::start(0, Duration::ZERO).await, Folder::new("pretend-2"), Folder::new("pretend-2-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Pretend more")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.set(&id, "cuentas", Value::Bool(false)).unwrap();
    // Eva was given it by hand, a long time ago.
    let eva = r#"[{ "uuid": "5627dd98-e6be-3c21-b8a8-e92344183641", "name": "Eva" }]"#;
    std::fs::write(files.join("ops.json"), eva).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let (friend, address) = guest(&engine, &origin, &away, &id, "Luis").await;
    let _me = play(&on.address, "Steve").await;
    settled(&files, &[("Eva", '3'), ("Steve", '3')]).await;

    // The game kicks out whoever was already there with that name, and leaves them its permission
    // for a moment.
    std::fs::write(files.join("slow.txt"), "250").unwrap();
    let mut luis = play(&address, "Steve").await;
    luis.write_all(b"/op Bad\n").await.unwrap();
    until(&engine, "they get it", |_| operators(&files).iter().any(|(name, _)| name == "Bad")).await;
    settled(&files, &[("Eva", '3')]).await;
    empty(&engine).await;

    // The owner comes back, and has it again.
    let _me = play(&on.address, "Steve").await;
    settled(&files, &[("Eva", '3'), ("Steve", '3')]).await;
    // From another PC at home it is not known who it is: they can play, but without the permission.
    let port = on.address.rsplit(':').next().unwrap().parse().unwrap();
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.9:0".parse().unwrap()).unwrap();
    let mut other = socket.connect(([127, 0, 0, 1], port).into()).await.unwrap();
    other.write_all(b"Steve\n/op Bad\n").await.unwrap();
    settled(&files, &[("Eva", '3')]).await;
    let inside = &view(&engine, &id).players;
    assert!(inside.iter().any(|p| p.name == "Steve" && p.who == Who::Unknown), "{inside:?}");
    engine.shutdown().await;
    friend.shutdown().await;
}
