//! "Play": the server shows up by itself in the game, and the launcher opens straight into it.

mod common;

use common::origin::{Origin, fake_server, put};
use common::*;
use engine::programs::Program;
use engine::*;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::time::timeout;

static LAUNCHER: OnceLock<PathBuf> = OnceLock::new();
/// Its instances, once it has been opened for the first time.
static INSTANCES: OnceLock<PathBuf> = OnceLock::new();

/// A PC that only has Prism Launcher.
fn programs() -> Vec<Program> {
    LAUNCHER
        .get()
        .map(|path| Program { name: "Prism Launcher".into(), path: Some(path.clone()), ..Program::default() })
        .into_iter()
        .collect()
}

/// Waits to hear that announcement among whatever there is.
async fn hear(ear: &UdpSocket, wanted: &str) {
    let mut said = [0; 500];
    let listen = async {
        loop {
            let (size, from) = ear.recv_from(&mut said).await.unwrap();
            assert!(from.ip().is_loopback());
            if said[..size] == *wanted.as_bytes() {
                break;
            }
        }
    };
    timeout(LIMIT, listen).await.unwrap_or_else(|_| panic!("never heard: {wanted}"));
}

/// What the launcher was asked for.
async fn opened(folder: &Path) -> String {
    let note = folder.join("opened.txt");
    for _ in 0..200 {
        let told = text(note.clone());
        if told.ends_with('.') {
            std::fs::remove_file(&note).unwrap();
            return told;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the launcher did not open");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_shows_up_and_the_game_opens_inside_it() {
    let origin = Origin::start(0, Duration::ZERO).await;
    let (home, away, pc) = (Folder::new("play"), Folder::new("play-friend"), Folder::new("play-pc"));
    let prism = pc.0.join("PrismLauncher");
    put(&prism, "prismlauncher.cfg", "[General]\n");
    put(&prism, "instances/The usual one/mmc-pack.json", r#"{"components":[{"uid":"net.minecraft","version":"26.3"}]}"#);
    put(&prism, "instances/The usual one/instance.cfg", "[General]\nname=With friends\n");
    std::fs::copy(fake_server(), prism.join("prismlauncher.exe")).unwrap();
    LAUNCHER.set(prism.join("prismlauncher.exe")).unwrap();

    let ear = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let nearby = Nearby::At(ear.local_addr().unwrap().port());
    let places = Places {
        nearby,
        installed: Some(|| INSTANCES.get().cloned().into_iter().collect()),
        programs: Some(programs),
        ..Places::default()
    };
    let engine = open_at(&home.0, &origin, places.clone()).await.unwrap();
    let id = installed(&engine, basic("Night [of] Ñandú")).await;
    let mine = Whose::Own(id.clone());
    let off = engine.play(&mine).await.unwrap_err().to_string();
    assert!(off.contains("Turn on the server"), "{off}");

    engine.start(&id).await.unwrap();
    let address = phase(&engine, Phase::On).await.address;
    let port = |address: &str| address.rsplit(':').next().unwrap().to_string();
    hear(&ear, &format!("[MOTD]Night of Ñandú[/MOTD][AD]{}[/AD]", port(&address))).await;
    // Just installed, the launcher has no instances yet: they appear with bonfire already open.
    assert!(engine.ways(&mine).await.unwrap().iter().all(|w| !w.direct));
    INSTANCES.set(prism.join("instances")).unwrap();
    let way = engine.play(&mine).await.unwrap().expect("there is only one, and it works");
    assert_eq!((way.name.as_str(), way.launcher.as_str(), way.direct), ("With friends", "Prism Launcher", true));
    assert_eq!(opened(&prism).await, format!("--launch|The usual one|--server|{address}."));

    // On the friend's PC it shows up with the address it has there.
    let code = engine.invite(&id, "Luis").await.unwrap();
    let friend = open_at(&away.0, &origin, places).await.unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let on = |s: &Snapshot| s.guests[0].news.as_ref().is_some_and(|n| n.state == HostState::On);
    let there = until(&friend, "the connection", on).await.guests.remove(0).address.unwrap();
    assert_ne!(there, address);
    hear(&ear, &format!("[MOTD]Night of Ñandú[/MOTD][AD]{}[/AD]", port(&there))).await;
    let theirs = Whose::Friend(guest);
    let ways = friend.ways(&theirs).await.unwrap();
    // The launcher also opens alone, to play something else.
    assert_eq!(ways.iter().map(|w| w.direct).collect::<Vec<_>>(), [true, false]);
    friend.play_with(&theirs, &ways[0].id).await.unwrap();
    assert_eq!(opened(&prism).await, format!("--launch|The usual one|--server|{there}."));
    // With another just as good there is no asking: the chosen one is remembered.
    put(&prism, "instances/New/mmc-pack.json", r#"{"components":[{"uid":"net.minecraft","version":"26.3"}]}"#);
    put(&prism, "instances/New/instance.cfg", "[General]\nlastLaunchTime=9\n");
    assert_eq!(friend.ways(&theirs).await.unwrap()[0].name, "New");
    assert_eq!(friend.play(&theirs).await.unwrap().unwrap().name, "With friends");
    assert_eq!(opened(&prism).await, format!("--launch|The usual one|--server|{there}."));

    // Exported, what it is played with on this PC is not included.
    engine.stop(&id).await.unwrap();
    let zip = home.0.join("outside.zip");
    engine.export(&id, &zip, false).await.unwrap();
    let raw = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).and_then(|mut zip| {
        let mut out = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("bonfire.json")?, &mut out)?;
        Ok(out)
    });
    assert!(raw.unwrap().contains("\"played\": null"));
    engine.shutdown().await;
    friend.shutdown().await;
}
