//! The whole engine against a fake Minecraft and fake download sites.

mod common;

use chrono::Datelike;
use common::origin::{Origin, put, side_mods};
use common::*;
use engine::art::Flame;
use engine::backup::Reason;
use engine::land::Land;
use engine::profile::Value;
use engine::providers::{Provider, Query};
use engine::schedule::Schedule;
use engine::*;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread")]
async fn from_creating_to_playing_with_a_friend() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("house"), Folder::new("friend"));
    let engine = open(&home.0, &origin).await.unwrap();

    let releases = engine.releases("minecraft", "paper").await.unwrap();
    let list: Vec<(&str, bool)> = releases.iter().map(|r| (r.version.as_str(), r.testing)).collect();
    assert_eq!(list, [("26.4.1", true), ("26.4", true), ("26.3", false), ("26.2.1", false), ("26.1", false), ("1.21.11", false)]);
    let downloads = engine.downloads("minecraft", "paper", "26.3").await.unwrap();
    assert_eq!(downloads.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["Paper 26.3", "Java 25"]);

    // Without accepting the terms nothing is created.
    let error = engine.create(NewServer { terms: false, ..basic("Island") }).unwrap_err();
    assert!(error.to_string().contains("terms"), "{error}");
    let template = engine.templates("minecraft").remove(0);
    let mut new = basic("Island of Ñandú");
    if let NewWay::Scratch { settings, .. } = &mut new.way {
        *settings = template.settings;
    }
    let id = installed(&engine, new).await;
    assert_eq!(id, "island-of-nandu");
    let files = engine.server_folder(&id).unwrap();
    assert!(text(files.join("server.jar")).starts_with("jar of paper-26.3-8.jar"), "the stable one, not the last one");

    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let properties = text(files.join("server.properties"));
    for line in
        ["white-list=false", "server-ip=127.0.0.1", "difficulty=normal", "spawn-protection=0", "motd=A bonfire among friends"]
    {
        assert!(properties.lines().any(|l| l == line), "{line} is missing in\n{properties}");
    }
    ordered(&files, "gamerule players_sleeping_percentage 1").await;
    let orders = ordered(&files, "gamerule spawn_phantoms false").await;
    assert!(!orders.contains("keep_inventory"), "what did not change is not sent: {orders}");
    assert_eq!(image::open(files.join("server-icon.png")).unwrap().to_rgba8().dimensions(), (64, 64));

    // The owner joins from this PC and is an operator.
    let _me = play(&on.address, "Steve").await;
    ordered(&files, "op Steve").await;

    // A friend joins from another PC with their code.
    let code = engine.invite(&id, " Ana ").await.unwrap();
    assert_eq!(engine.invite(&id, "Ana").await.unwrap(), code);
    let own = engine.join(&code).unwrap_err().to_string();
    assert!(own.contains("your own server"), "{own}");
    let friend = open(&away.0, &origin).await.unwrap();
    // The first time, a folder is where the invitations are written, and hers cannot be saved.
    let in_the_way = files.parent().unwrap().join("amigos.tmp");
    std::fs::create_dir(&in_the_way).unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let told =
        |s: &Snapshot| matches!(&s.guests[0].phase, GuestPhase::Away(Some(why)) if why.contains("couldn't save your access"));
    until(&friend, "the reason", told).await;
    std::fs::remove_dir(&in_the_way).unwrap();
    friend.retry_guest(guest).unwrap();
    let ready = |s: &Snapshot| s.guests.first().is_some_and(|g| g.news.as_ref().is_some_and(|n| n.players == ["Steve"]));
    let seen = until(&friend, "the news from the host", ready).await.guests.remove(0);
    assert_eq!((seen.name.as_str(), seen.version.as_str()), ("Island of Ñandú", "26.3"));
    assert_eq!((seen.flame, seen.land), (Flame::Soul, Land::Coast), "sees the same place as their friend");
    let address = seen.address.unwrap();
    assert_ne!(address, on.address, "on a single PC they cannot use the same port");
    let her = play(&address, "AnaMC").await;
    let now = until(&engine, "Ana playing", |s| s.servers[0].friends[0].playing.is_some()).await.servers.remove(0);
    assert_eq!(now.players[1], Player { name: "AnaMC".into(), who: Who::Friend("Ana".into()) });

    engine.allow(&id, Some("Ana"), |a| a.operator = true).unwrap();
    ordered(&files, "op AnaMC").await;
    drop(her);
    until(&engine, "Ana left", |s| s.servers[0].players.len() == 1).await;

    // One setting takes effect right away and another asks for a restart.
    engine.set(&id, "conservar", Value::Bool(true)).unwrap();
    ordered(&files, "gamerule keep_inventory true").await;
    assert!(!engine.snapshot().servers[0].restart_needed);
    engine.set(&id, "jugadores", Value::Int(4)).unwrap();
    assert!(engine.snapshot().servers[0].restart_needed);
    assert!(engine.set(&id, "jugadores", Value::Int(4000)).is_err());
    assert!(engine.set(&id, "mensaje", Value::Text("hello\nstop".into())).is_err());

    // Removing their access cuts them off and they stop being an operator.
    engine.revoke(&id, "Ana").await.unwrap();
    ordered(&files, "deop AnaMC").await;
    until(&friend, "the end", |s| matches!(&s.guests[0].phase, GuestPhase::Ended(why) if why.contains("took away"))).await;
    // Pasting the same code is trying again, not another server on the list.
    assert_eq!(friend.join(&code).unwrap(), guest);
    until(&friend, "the answer", |s| matches!(&s.guests[0].phase, GuestPhase::Ended(why) if why.contains("doesn't exist"))).await;
    friend.forget(guest).await.unwrap();
    assert!(friend.snapshot().guests.is_empty());

    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;
    assert!(TcpStream::connect(&on.address).await.is_err());
    let events: Vec<What> = engine.snapshot().servers.remove(0).events.into_iter().rev().map(|e| e.what).collect();
    assert_eq!(events[..3], [What::Created, What::On, What::Joined { player: "Steve".into(), friend: None }]);
    assert_eq!(events.last(), Some(&What::Off));
}

#[tokio::test(flavor = "multi_thread")]
async fn backups_with_the_server_on_and_going_back() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("copias"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Backups")).await;
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let files = engine.server_folder(&id).unwrap();

    engine.backup(&id).await.unwrap();
    let orders = ordered(&files, "save-on").await;
    let order: Vec<&str> = orders.lines().filter(|l| l.starts_with("save")).collect();
    assert_eq!(order, ["save-off", "save-all flush", "save-on"]);
    let copy = engine.snapshot().servers[0].backups[0].clone();
    assert_eq!((copy.reason, copy.version.as_str()), (Reason::Manual, "26.3"));

    // With the server on, nothing is restored.
    assert!(engine.restore(&id, &copy.file, false).await.is_err());
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;
    std::fs::write(files.join("world/level.dat"), "broken").unwrap();
    engine.restore(&id, &copy.file, false).await.unwrap();
    assert_eq!(text(files.join("world/level.dat")), "new world");
    assert!(files.join("server.jar").exists());
    let reasons = || engine.snapshot().servers[0].backups.iter().map(|b| b.reason).collect::<Vec<_>>();
    assert_eq!(reasons(), [Reason::Safety, Reason::Manual]);
    // What there is now is already saved: no need for another one just like it.
    engine.restore(&id, &copy.file, false).await.unwrap();
    assert_eq!(reasons(), [Reason::Safety, Reason::Manual]);
    // Unless it has been deleted from Explorer. With the window open, bonfire still has it on its
    // list.
    let safe = view(&engine, &id).backups[0].file.clone();
    let kept = home.0.join("copias").join(&id);
    std::fs::rename(kept.join(&copy.file), kept.join("outside.zip")).unwrap();
    engine.restore(&id, &safe, false).await.unwrap();
    assert_eq!((text(files.join("world/level.dat")).as_str(), reasons()), ("broken", vec![Reason::Safety; 2]));
    std::fs::rename(kept.join("outside.zip"), kept.join(&copy.file)).unwrap();
    std::fs::remove_file(kept.join(&view(&engine, &id).backups[0].file)).unwrap();
    engine.restore(&id, &copy.file, false).await.unwrap();
    assert_eq!(text(files.join("world/level.dat")), "new world");

    // The PC's clock was ahead, and the current backup comes out as the oldest.
    for day in 1..=6 {
        put(&home.0, &format!("copias/{id}/2099-01-0{day}_10-00-00_previa_26.3.zip"), "from tomorrow");
    }
    // Since it was made, the world changed folder: on going back, it is the one from then.
    engine.set_property(&id, "level-name", Value::Text("other".into())).unwrap();
    assert_eq!(view(&engine, &id).record.world, "other");
    engine.restore(&id, &copy.file, false).await.unwrap();
    let now = view(&engine, &id);
    assert_eq!(now.record.world, "world");
    let count =
        |future: bool| now.backups.iter().filter(|b| b.reason == Reason::Safety && (b.at.year() == 2099) == future).count();
    assert_eq!((count(false), count(true)), (2, 3), "tomorrow's are left over, not today's");
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    assert!(text(files.join("server.properties")).contains("level-name=world"));
    engine.shutdown().await;
    assert_eq!(engine.snapshot().servers[0].phase, Phase::Off);
}

/// A plugin may have its database locked, and that is no reason for everything else to go without a
/// backup.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn what_could_not_be_backed_up_is_said_once() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("locked"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Locked")).await;
    let files = engine.server_folder(&id).unwrap();
    put(&files, "world/level.dat", "realm");
    put(&files, "plugins/map/x.mv.db", "data");
    let held = std::fs::File::options().read(true).write(true).open(files.join("plugins/map/x.mv.db")).unwrap();
    held.lock().unwrap();
    let last = || view(&engine, &id).events[0].what.clone();
    engine.backup(&id).await.unwrap();
    assert_eq!(last(), What::BackupWithout(vec!["plugins/map/x.mv.db".into()]));
    engine.backup(&id).await.unwrap();
    assert_eq!(last(), What::Backup);
    drop(held);
    // What is not in the current backup cannot be deleted on going back to another.
    let rights = |file: std::path::PathBuf, args: [&str; 2]| {
        assert!(std::process::Command::new("icacls").arg(file).args(args).output().unwrap().status.success());
    };
    let copy = view(&engine, &id).backups[0].file.clone();
    rights(files.join("plugins/map/x.mv.db"), ["/deny", "*S-1-1-0:(RD)"]);
    let aside = engine.restore(&id, &copy, false).await.unwrap().unwrap();
    rights(aside.join("plugins/map/x.mv.db"), ["/remove:d", "*S-1-1-0"]);
    assert_eq!((text(aside.join("plugins/map/x.mv.db")).as_str(), files.join("plugins/map").exists()), ("data", false));

    // Without being able to save the current one, it is not swapped for a backup's, unless asked.
    // Then it is set aside.
    put(&files, "world/level.dat", "another day");
    let world = std::fs::File::options().read(true).write(true).open(files.join("world/level.dat")).unwrap();
    world.lock().unwrap();
    let copy = view(&engine, &id).backups[0].file.clone();
    let error = engine.restore(&id, &copy, false).await.unwrap_err();
    assert!(error.downcast_ref::<NotSaved>().is_some_and(|e| e.0.contains("world/level.dat")), "{error:#}");
    assert_eq!(view(&engine, &id).backups.len(), 3);
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_the_allowlist_leaves_out_gets_let_in() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("list"), Folder::new("allowlist-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Guests only")).await;
    engine.set(&id, "lista_blanca", Value::Bool(true)).unwrap();
    let error = engine.admit(&id, "Steve_1", true).await.unwrap_err().to_string();
    assert!(error.contains("Turn on the server"), "{error}");
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;

    let friend = open(&away.0, &origin).await.unwrap();
    let code = engine.invite(&id, "Ana").await.unwrap();
    friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let there = until(&friend, "the address", |s| s.guests.first().is_some_and(|g| g.address.is_some())).await;
    let address = there.guests[0].address.clone().unwrap();
    knock(&address, "Steve_1").await;
    let first = What::Refused { player: "Steve_1".into(), friend: Some("Ana".into()) };
    // The log is the last thing written: once it is there, the rest is too.
    let told = |s: &Snapshot| s.servers[0].events.first().is_some_and(|e| e.what == first);
    let shut = until(&engine, "who was left out", told).await.servers.remove(0);
    assert_eq!(shut.refused, [Player { name: "Steve_1".into(), who: Who::Friend("Ana".into()) }]);
    // Insisting does not fill up the log.
    knock(&address, "Steve_1").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(view(&engine, &id).events.iter().filter(|e| e.what == first).count(), 1);

    let error = engine.admit(&id, "Nobody", true).await.unwrap_err().to_string();
    assert!(error.contains("didn't find “Nobody”"), "{error}");
    assert!(engine.admit(&id, "@a", true).await.is_err(), "no commands through the name");
    engine.admit(&id, " Steve_1 ", true).await.unwrap();
    assert_eq!(engine.allowed(&id).unwrap(), ["Steve_1"]);
    assert!(view(&engine, &id).refused.is_empty(), "nobody is waiting any more");
    let _he = play(&address, "Steve_1").await;
    until(&engine, "playing", |s| s.servers[0].players.len() == 1).await;
    engine.admit(&id, "Steve_1", false).await.unwrap();
    assert!(engine.allowed(&id).unwrap().is_empty());
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_friend_with_permission_turns_it_on() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("asks"), Folder::new("asks-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Night")).await;
    let code = engine.invite(&id, "Luis").await.unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    // On a single PC, the friend's tunnel would take the port of the server that is off.
    let port = engine.snapshot().servers[0].record.port;
    let taken = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    until(&friend, "news", |s| s.guests[0].news.is_some()).await;
    nobody_gets_to(&friend, &taken).await;
    drop(taken);

    let error = friend.ask_to_start(guest).await.unwrap_err().to_string();
    assert!(error.contains("hasn't given you permission"), "{error}");
    engine.allow(&id, Some("Luis"), |a| a.can_start = true).unwrap();
    until(&friend, "the permission", |s| s.guests[0].news.as_ref().is_some_and(|n| n.can_start)).await;
    friend.ask_to_start(guest).await.unwrap();
    let on = |s: &Snapshot| s.guests[0].news.as_ref().is_some_and(|n| n.state == HostState::On);
    until(&friend, "it turns on", on).await;
    assert!(engine.snapshot().servers[0].events.iter().any(|e| e.what == What::OnBy("Luis".into())));

    // Off again, the port may go to any other program.
    engine.stop(&id).await.unwrap();
    let off = |s: &Snapshot| s.guests[0].news.as_ref().is_some_and(|n| n.state == HostState::Off);
    until(&friend, "it turns off", off).await;
    let port = view(&engine, &id).record.port;
    nobody_gets_to(&friend, &std::net::TcpListener::bind(("127.0.0.1", port)).unwrap()).await;
    engine.shutdown().await;
    // With the host's window closed, the friend sees them as away and keeps trying.
    until(&friend, "absent", |s| s.guests[0].phase != GuestPhase::Online).await;
}

/// A friend tries to get in with the server off, and `other` is the program that has its port now.
async fn nobody_gets_to(friend: &Engine, other: &std::net::TcpListener) {
    let address = friend.snapshot().guests[0].address.clone().unwrap();
    let mut visit = TcpStream::connect(address).await.unwrap();
    // It may be cut off before finishing writing, and that is fine too.
    let _ = visit.write_all(b"hello").await;
    let heard = timeout(LIMIT, visit.read(&mut [0; 8])).await.expect("they are left waiting");
    assert!(matches!(heard, Ok(0) | Err(_)), "someone answered them");
    other.set_nonblocking(true).unwrap();
    let arrived = other.accept().map(|_| "a friend").map_err(|e| e.kind());
    assert_eq!(arrived, Err(std::io::ErrorKind::WouldBlock), "they got to another program");
}

#[tokio::test(flavor = "multi_thread")]
async fn asking_many_times_is_asking_once() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("insists"), Folder::new("insists-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Insists")).await;
    let code = engine.invite(&id, "Luis").await.unwrap();
    engine.allow(&id, Some("Luis"), |a| a.can_start = true).unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    // As above: on a single PC, their tunnel would take the port of the server that is off.
    let taken = std::net::TcpListener::bind(("127.0.0.1", view(&engine, &id).record.port)).unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    until(&friend, "news", |s| s.guests[0].news.is_some()).await;
    drop(taken);

    // While a mod is being installed it cannot be turned on: it waits until that ends.
    let found = engine.search_addons(&id, &[Provider::Modrinth], Query::of("")).await.unwrap().found;
    let chunky = found.into_iter().find(|h| h.slug == "chunky").unwrap();
    origin.hold.store(true, Ordering::Relaxed);
    let busy = tokio::spawn({
        let (engine, id) = (engine.clone(), id.clone());
        async move { engine.add_addon(&id, &chunky, None).await }
    });
    until(&engine, "the work", |s| s.servers[0].job.is_some()).await;
    for _ in 0..6 {
        friend.ask_to_start(guest).await.unwrap();
    }
    assert_eq!(view(&engine, &id).phase, Phase::Off, "goes on with the mod");
    origin.hold.store(false, Ordering::Relaxed);
    busy.await.unwrap().unwrap();
    let on = phase(&engine, Phase::On).await;
    assert_eq!(on.events.iter().filter(|e| e.what == What::OnBy("Luis".into())).count(), 1, "{:?}", on.events);
    engine.stop(&id).await.unwrap();
    let off = |s: &Snapshot| s.guests[0].news.as_ref().is_some_and(|n| n.state == HostState::Off);
    until(&friend, "it turns off", off).await;
    // And another day they are heeded again.
    friend.ask_to_start(guest).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.shutdown().await;
    friend.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_chat_and_map_get_through_too() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("voice"), Folder::new("voice-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Voice")).await;
    let code = engine.invite(&id, "Luis").await.unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let before = until(&friend, "the connection", |s| s.guests[0].news.is_some()).await.guests.remove(0);
    assert_eq!(before.sides, []);

    // Mods write their port the first time they start.
    let numbers = (port(), port());
    let voice = UdpSocket::bind(("127.0.0.1", numbers.0)).await.unwrap();
    let map = TcpListener::bind(("127.0.0.1", numbers.1)).await.unwrap();
    let files = engine.server_folder(&id).unwrap();
    // Of the one already removed only its file is left, and its port is for nobody.
    put(&files, "plugins/dynmap/configuration.txt", format!("webserver-port: {}\n", port()));
    side_mods(&files);
    for (file, body) in [
        ("plugins/voicechat/voicechat-server.properties", format!("# port=1\nport={}\nbind_address=\n", numbers.0)),
        ("plugins/BlueMap/webserver.conf", format!("enabled: true\n  port: {}\n", numbers.1)),
    ] {
        std::fs::create_dir_all(files.join(file).parent().unwrap()).unwrap();
        std::fs::write(files.join(file), body).unwrap();
    }
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let now = until(&friend, "the new ports", |s| s.guests[0].sides.len() == 2).await.guests.remove(0);
    assert_eq!(now.address, before.address, "the address of the game does not change");
    assert_eq!((now.sides[0].name.as_str(), now.sides[1].name.as_str()), ("Voice chat", "Map"));
    // On a single PC the server already has the number, and the game would not hear it.
    assert!(now.sides[0].blocked && now.sides[0].page.is_none());

    let page = now.sides[1].page.clone().unwrap();
    let number = page.strip_prefix("http://friend-1.localhost:").expect("each friend, with their name").parse::<u16>().unwrap();
    let mut visit = TcpStream::connect(("127.0.0.1", number)).await.unwrap();
    visit.write_all(b"hello").await.unwrap();
    let (mut arrived, mut heard) = (map.accept().await.unwrap().0, [0; 5]);
    arrived.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"hello");
    let mouth = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut said = vec![0; 2000];
    let size = loop {
        mouth.send_to(&[7; 1100], ("127.0.0.1", numbers.0 + 1)).await.unwrap();
        if let Ok(Ok((size, _))) = timeout(Duration::from_millis(500), voice.recv_from(&mut said)).await {
            break size;
        }
    };
    assert_eq!(size, 1100, "the voice arrives complete");
    engine.shutdown().await;
    friend.shutdown().await;
}

/// Minecraft always looks for voice on the same number, and the mod shuts the whole server down if
/// it cannot open it.
#[tokio::test(flavor = "multi_thread")]
async fn the_voice_port_is_for_the_own_server() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("voice-mine"), Folder::new("voice-theirs"));
    let (voice, map) = (port(), port());
    let talks = |engine: &Engine, id: &str, opens: Option<u16>| {
        let files = engine.server_folder(id).unwrap();
        side_mods(&files);
        for (file, body) in [
            ("plugins/voicechat/voicechat-server.properties", format!("port={}\n", opens.unwrap_or(voice))),
            ("plugins/BlueMap/webserver.conf", format!("port: {map}\n")),
        ] {
            std::fs::create_dir_all(files.join(file).parent().unwrap()).unwrap();
            std::fs::write(files.join(file), body).unwrap();
        }
        if let Some(port) = opens {
            std::fs::write(files.join("voice.txt"), port.to_string()).unwrap();
        }
    };
    // My friend's is on another PC: it opens nothing here.
    let friend = open(&away.0, &origin).await.unwrap();
    let theirs = installed(&friend, basic("Theirs")).await;
    talks(&friend, &theirs, None);
    let code = friend.invite(&theirs, "Yo").await.unwrap();
    friend.start(&theirs).await.unwrap();

    let me = open(&home.0, &origin).await.unwrap();
    me.join_at(&code, friend.host_addr(&theirs)).unwrap();
    let heard = |s: &Snapshot| s.guests[0].sides.first().is_some_and(|voice| !voice.blocked);
    let before = until(&me, "my friend's voice", heard).await.guests.remove(0);

    let (mine, other) = (installed(&me, basic("Mine")).await, installed(&me, basic("Other")).await);
    talks(&me, &mine, Some(voice));
    talks(&me, &other, Some(voice));
    me.start(&mine).await.unwrap();
    until(&me, "mine on", |_| view(&me, &mine).phase == Phase::On).await;
    // The voice of my friend gives up its port. The rest does not even notice.
    let gave_way = |s: &Snapshot| s.guests[0].sides[0].blocked;
    let now = until(&me, "my friend's voice lets go of the port", gave_way).await.guests.remove(0);
    assert_eq!((now.phase, now.address), (GuestPhase::Online, before.address), "I am still in the game");
    assert!(!now.sides[1].blocked && now.sides[1].page.is_some());
    assert_eq!(now.sides[1].page, before.sides[1].page);

    let why = me.start(&other).await.unwrap_err().to_string();
    assert!(why.contains("“Mine”") && why.contains(&voice.to_string()), "{why}");
    me.stop(&mine).await.unwrap();
    until(&me, "my friend's voice comes back", heard).await;

    // If some random program has it, the server closes and it is known why.
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    talks(&me, &other, Some(taken.local_addr().unwrap().port()));
    me.edit(&other, |r| r.restart = false).unwrap();
    me.start(&other).await.unwrap();
    until(&me, "the closing", |_| matches!(view(&me, &other).phase, Phase::Crashed(_))).await;
    let Phase::Crashed(trouble) = view(&me, &other).phase else { unreachable!() };
    assert_eq!(trouble.title, "The voice chat couldn't open its port");
    friend.shutdown().await;
    me.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn if_it_crashes_it_says_why_and_comes_back_by_itself() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("crashes"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Fragile")).await;
    let files = engine.server_folder(&id).unwrap();

    std::fs::write(files.join("fail.txt"), "java.lang.OutOfMemoryError: Java heap space").unwrap();
    engine.start(&id).await.unwrap();
    let crashed = |s: &Snapshot| matches!(s.servers[0].phase, Phase::Crashed(_));
    let now = until(&engine, "the crash", crashed).await;
    assert!(
        matches!(&now.servers[0].phase, Phase::Crashed(t) if t.title == "There is not enough memory"),
        "{:?}",
        now.servers[0].phase
    );
    std::fs::remove_file(files.join("fail.txt")).unwrap();

    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.command(&id, "/crash").unwrap();
    let now = until(&engine, "the second crash", crashed).await;
    assert!(matches!(&now.servers[0].phase, Phase::Crashed(t) if t.help.contains("on purpose")), "{:?}", now.servers[0].phase);
    phase(&engine, Phase::On).await;

    // It breaks, but does not say so on exiting: it is not a normal shutdown either.
    engine.command(&id, "crash clean").unwrap();
    let now = until(&engine, "the third crash", crashed).await;
    assert!(
        matches!(&now.servers[0].phase, Phase::Crashed(t) if t.help.contains("without saying so")),
        "{:?}",
        now.servers[0].phase
    );
    phase(&engine, Phase::On).await;

    // Typing "stop" in the console is a normal shutdown.
    engine.command(&id, "stop").unwrap();
    phase(&engine, Phase::Off).await;
    assert!(engine.command(&id, "list").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn if_it_breaks_and_does_not_close_bonfire_closes_it() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("hung"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Hung")).await;
    std::fs::write(engine.server_folder(&id).unwrap().join("hangs.txt"), "").unwrap();
    engine.start(&id).await.unwrap();
    let now = until(&engine, "the crash", |s| matches!(s.servers[0].phase, Phase::Crashed(_))).await;
    let Phase::Crashed(trouble) = &now.servers[0].phase else { unreachable!() };
    assert_eq!(trouble.title, "Java couldn't open its internal connection");
    assert_eq!(now.servers[0].record.process, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn if_it_saved_and_does_not_exit_it_is_closed_without_waiting() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("stuck"));
    let engine = open(&home.0, &origin).await.unwrap();
    // One of the old ones, which says so when it has saved everything.
    let id = installed(&engine, scratch("Stuck", "forge", "1.20.1")).await;
    std::fs::write(engine.server_folder(&id).unwrap().join("hangs-on-exit.txt"), "").unwrap();
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    // Typed in the game, so that bonfire does not know someone wanted to turn it off.
    engine.command(&id, "stop").unwrap();
    let now = until(&engine, "it closes", |s| s.servers[0].phase.idle()).await;
    assert_eq!(now.servers[0].phase, Phase::Off, "it is not a crash: it had already saved");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_one_left_running_is_turned_off_saving() {
    let (origin, before, after) = (Origin::start(0, Duration::ZERO).await, Folder::new("before"), Folder::new("after"));
    let first = open(&before.0, &origin).await.unwrap();
    let id = installed(&first, basic("Old")).await;
    first.start(&id).await.unwrap();
    phase(&first, Phase::On).await;

    // Another bonfire finds in its data a server it did not open.
    let dir = after.0.join("servidores").join(&id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(before.0.join("servidores").join(&id).join("bonfire.json"), dir.join("bonfire.json")).unwrap();
    let second = open(&after.0, &origin).await.unwrap();
    assert_eq!(second.snapshot().servers[0].phase, Phase::Orphan);
    assert!(second.start(&id).await.is_err());
    // And while it is open, nobody else can use its folder.
    assert!(open(&after.0, &origin).await.is_err_and(|e| e.is::<AlreadyOpen>()));

    second.stop(&id).await.unwrap();
    assert_eq!(second.snapshot().servers[0].phase, Phase::Off);
    phase(&first, Phase::Off).await;
    assert!(first.server_folder(&id).unwrap().join("clean-exit.txt").exists(), "it was closed by force");
}

#[tokio::test(flavor = "multi_thread")]
async fn if_the_port_is_taken_it_uses_another() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("port"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Busy")).await;
    let port = engine.snapshot().servers[0].record.port;
    let _other = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    assert_ne!(on.record.port, port);
    TcpStream::connect(&on.address).await.unwrap();
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_with_their_dependencies_and_version_change() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("plugins"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Mods")).await;

    let search = async |text: &str| engine.search_addons(&id, &[Provider::Modrinth], Query::of(text)).await.unwrap().found;
    let hits = search("").await;
    assert_eq!(hits.len(), 4);
    let voice = hits.iter().find(|h| h.slug == "voicechat").unwrap();
    assert!(voice.friends);
    assert_eq!(engine.add_addon(&id, voice, None).await.unwrap(), 1, "and its library");
    assert!(engine.add_addon(&id, voice, None).await.is_err(), "not twice");
    let map = search("bluemap").await.remove(0);
    engine.add_addon(&id, &map, None).await.unwrap();
    let state = |e: &Engine| {
        let server = e.snapshot().servers.remove(0);
        let mut all: Vec<_> = server.addons.iter().map(|a| (a.file.clone(), a.enabled)).collect();
        all.sort();
        all
    };
    assert_eq!(
        state(&engine),
        [("bluemap-1.0.jar".into(), true), ("library-1.0.jar".into(), true), ("voicechat-1.0.jar".into(), true)]
    );

    // While on they are not removed, because Windows does not allow deleting something open.
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    assert!(engine.remove_addon(&id, "bluemap-1.0.jar").await.is_err());
    assert!(engine.update(&id, "26.4.1").await.is_err());
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;

    assert!(engine.update(&id, "26.2.1").await.is_err(), "never backwards");
    // If the download fails, it stays on the previous one.
    let before = view(&engine, &id).record;
    origin.corrupt.store(true, Ordering::Relaxed);
    assert!(engine.update(&id, "26.4.1").await.is_err());
    origin.corrupt.store(false, Ordering::Relaxed);
    let after = view(&engine, &id).record;
    assert_eq!((&after.version, &after.build, &after.loader), (&before.version, &before.build, &before.loader));
    engine.enable_addon(&id, "voicechat-1.0.jar", false).unwrap();
    assert_eq!(engine.update(&id, "26.4.1").await.unwrap(), ["BlueMap"]);
    assert_eq!(
        state(&engine),
        [("bluemap-1.0.jar".into(), false), ("library-2.0.jar".into(), true), ("voicechat-2.0.jar".into(), false)]
    );

    // When the missing one comes out, it comes back by itself. The one the user turned off does
    // not.
    assert!(engine.update_addons(&id).await.unwrap().is_empty());
    origin.late.store(true, Ordering::Relaxed);
    assert_eq!(engine.update_addons(&id).await.unwrap(), ["BlueMap"]);
    assert_eq!(
        state(&engine),
        [("bluemap-2.0.jar".into(), true), ("library-2.0.jar".into(), true), ("voicechat-2.0.jar".into(), false)]
    );
    let server = engine.snapshot().servers.remove(0);
    assert_eq!((server.record.version.as_str(), server.backups[0].reason), ("26.4.1", Reason::Safety));

    // If the antivirus takes the program, it is downloaded again and nothing else changes.
    let program = engine.server_folder(&id).unwrap().join("server.jar");
    std::fs::remove_file(&program).unwrap();
    engine.reinstall(&id).await.unwrap();
    let again = view(&engine, &id);
    assert!(program.exists());
    assert_eq!((&again.record.build, again.backups.len()), (&server.record.build, server.backups.len()));
    engine.remove_addon(&id, "bluemap-2.0.jar").await.unwrap();
    assert_eq!(state(&engine).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_friends_list_is_set_aside_and_reported() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("damaged-list"));
    put(&home.0, "conexiones.json", "[{\"id\": 1, \"co");
    let engine = open(&home.0, &origin).await.unwrap();
    let now = engine.snapshot();
    assert!(now.guests.is_empty() && now.warnings.len() == 1 && now.warnings[0].contains("another code"), "{:?}", now.warnings);
    assert_eq!(text(home.0.join("conexiones.dañado.json")), "[{\"id\": 1, \"co");
    engine.shutdown().await;
}

/// Another program has it open for itself alone, as an antivirus does.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_busy_friends_list_is_not_deleted() {
    use std::os::windows::fs::OpenOptionsExt;
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("busy"), Folder::new("busy-friend"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Busy")).await;
    let code = engine.invite(&id, "Ana").await.unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    friend.join_at(&code, engine.host_addr(&id)).unwrap();
    until(&friend, "news", |s| s.guests[0].news.is_some()).await;
    friend.shutdown().await;
    let list = text(away.0.join("conexiones.json"));
    let hold = |name: &str| {
        put(&away.0.join(name), "conexiones.json", &list);
        let file = away.0.join(name).join("conexiones.json");
        std::fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap()
    };

    // If it lets go right away, it is not even noticed.
    let held = hold("one-moment");
    let letting = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        drop(held);
    });
    let friend = open(&away.0.join("one-moment"), &origin).await.unwrap();
    letting.await.unwrap();
    let now = friend.snapshot();
    assert!(now.guests.len() == 1 && now.warnings.is_empty(), "{:?}", now.warnings);
    friend.shutdown().await;

    // If not, it is said, and what was there is still there.
    let held = hold("all-the-time");
    let friend = open(&away.0.join("all-the-time"), &origin).await.unwrap();
    let now = friend.snapshot();
    assert!(now.guests.is_empty() && now.warnings[0].contains("another program"), "{:?}", now.warnings);
    drop(held);
    let error = friend.join_at(&code, None).unwrap_err().to_string();
    assert!(error.contains("open it again"), "{error}");
    friend.shutdown().await;
    assert_eq!(text(away.0.join("all-the-time/conexiones.json")), list);
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_download_is_not_installed() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("damaged"));
    let engine = open(&home.0, &origin).await.unwrap();
    origin.corrupt.store(true, Ordering::Relaxed);
    let id = engine.create(scratch("Damaged", "vanilla", "26.3")).unwrap();
    let failed = |s: &Snapshot| matches!(&s.servers[0].phase, Phase::NotInstalled(t) if t.help.contains("arrived damaged"));
    until(&engine, "the notice", failed).await;
    assert!(engine.start(&id).await.is_err());
    assert!(!engine.server_folder(&id).unwrap().join("server.jar").exists());
    origin.corrupt.store(false, Ordering::Relaxed);
    engine.retry(&id).await.unwrap();
    phase(&engine, Phase::Off).await;

    let other = engine.create(scratch("Damaged", "fabric", "26.3")).unwrap();
    assert_eq!(other, "damaged-2");
    until(&engine, "Fabric", |s| s.servers.iter().all(|v| v.phase == Phase::Off)).await;
    let ports: Vec<u16> = engine.snapshot().servers.iter().map(|s| s.record.port).collect();
    assert_ne!(ports[0], ports[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn follows_its_schedule() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("schedule"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Punctual")).await;
    let now = chrono::Local::now();
    let minute = |offset: i64| {
        use chrono::Timelike;
        (i64::from(now.hour() * 60 + now.minute()) + offset).rem_euclid(1440) as u16
    };
    let window = |on, off| Some(Schedule { days: [true; 7], on: minute(on), off: minute(off) });
    // Saving a schedule that has already started turns nothing on by surprise.
    engine.set_schedule(&id, window(-30, 30)).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(engine.snapshot().servers[0].phase, Phase::Off);
    // Opening the window within the schedule does.
    engine.edit(&id, |r| r.schedule_done = None).unwrap();
    phase(&engine, Phase::On).await;
    engine.edit(&id, |r| (r.schedule, r.schedule_done) = (window(-60, -1), None)).unwrap();
    phase(&engine, Phase::Off).await;
    // Removing it does not forget it: it is suggested if it is set again.
    engine.set_schedule(&id, None).unwrap();
    engine.set_schedule(&id, None).unwrap();
    let record = engine.snapshot().servers[0].record.clone();
    assert_eq!((record.schedule, record.schedule_before), (None, window(-60, -1)));
}
