//! «Jugar»: el servidor sale solo en el juego, y el launcher se abre ya dentro.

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

/// Un PC que solo tiene Prism Launcher.
fn programs() -> Vec<Program> {
    LAUNCHER
        .get()
        .map(|path| Program { name: "Prism Launcher".into(), path: Some(path.clone()), app: None })
        .into_iter()
        .collect()
}

/// Espera a oír ese anuncio entre los que haya.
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
    timeout(LIMIT, listen).await.unwrap_or_else(|_| panic!("no se oyó: {wanted}"));
}

/// Lo que se le pidió al launcher.
async fn opened(folder: &Path) -> String {
    let note = folder.join("abierto.txt");
    for _ in 0..200 {
        let told = text(note.clone());
        if told.ends_with('.') {
            std::fs::remove_file(&note).unwrap();
            return told;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no se abrió el launcher");
}

#[tokio::test(flavor = "multi_thread")]
async fn el_servidor_sale_solo_y_el_juego_se_abre_dentro() {
    let origin = Origin::start(0, Duration::ZERO).await;
    let (home, away, pc) = (Folder::new("jugar"), Folder::new("jugar-amigo"), Folder::new("jugar-pc"));
    let prism = pc.0.join("PrismLauncher");
    put(&prism, "prismlauncher.cfg", "[General]\n");
    put(&prism, "instances/La de siempre/mmc-pack.json", r#"{"components":[{"uid":"net.minecraft","version":"26.3"}]}"#);
    put(&prism, "instances/La de siempre/instance.cfg", "[General]\nname=Con amigos\n");
    std::fs::copy(fake_server(), prism.join("prismlauncher.exe")).unwrap();
    LAUNCHER.set(prism.join("prismlauncher.exe")).unwrap();

    let ear = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let nearby = Nearby::At(ear.local_addr().unwrap().port());
    let places = Places { nearby, launchers: vec![prism.join("instances")], programs: Some(programs), ..Places::default() };
    let engine = open_at(&home.0, &origin, places.clone()).await.unwrap();
    let id = installed(&engine, basic("Noche [de] Ñandú")).await;
    let mine = Whose::Own(id.clone());
    let off = engine.play(&mine).await.unwrap_err().to_string();
    assert!(off.contains("Enciende el servidor"), "{off}");

    engine.start(&id).await.unwrap();
    let address = phase(&engine, Phase::On).await.address;
    let port = |address: &str| address.rsplit(':').next().unwrap().to_string();
    hear(&ear, &format!("[MOTD]Noche de Ñandú[/MOTD][AD]{}[/AD]", port(&address))).await;
    let way = engine.play(&mine).await.unwrap().expect("solo hay una, y sirve");
    assert_eq!((way.name.as_str(), way.launcher.as_str(), way.direct), ("Con amigos", "Prism Launcher", true));
    assert_eq!(opened(&prism).await, format!("--launch|La de siempre|--server|{address}."));

    // En el PC del amigo sale con la dirección que tiene allí.
    let code = engine.invite(&id, "Luis").await.unwrap();
    let friend = open_at(&away.0, &origin, places).await.unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let on = |s: &Snapshot| s.guests[0].news.as_ref().is_some_and(|n| n.state == HostState::On);
    let there = until(&friend, "la conexión", on).await.guests.remove(0).address.unwrap();
    assert_ne!(there, address);
    hear(&ear, &format!("[MOTD]Noche de Ñandú[/MOTD][AD]{}[/AD]", port(&there))).await;
    let theirs = Whose::Friend(guest);
    let ways = friend.ways(&theirs).await.unwrap();
    // El launcher también sale solo, para jugar con otra cosa.
    assert_eq!(ways.iter().map(|w| w.direct).collect::<Vec<_>>(), [true, false]);
    friend.play_with(&theirs, &ways[0].id).await.unwrap();
    assert_eq!(opened(&prism).await, format!("--launch|La de siempre|--server|{there}."));
    // Con otra igual de buena no se pregunta: se recuerda la que se eligió.
    put(&prism, "instances/Nueva/mmc-pack.json", r#"{"components":[{"uid":"net.minecraft","version":"26.3"}]}"#);
    put(&prism, "instances/Nueva/instance.cfg", "[General]\nlastLaunchTime=9\n");
    assert_eq!(friend.ways(&theirs).await.unwrap()[0].name, "Nueva");
    assert_eq!(friend.play(&theirs).await.unwrap().unwrap().name, "Con amigos");
    assert_eq!(opened(&prism).await, format!("--launch|La de siempre|--server|{there}."));

    // Exportado, no cuenta con qué se juega en este PC.
    engine.stop(&id).await.unwrap();
    let zip = home.0.join("fuera.zip");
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
