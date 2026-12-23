//! Quién es quién: con qué cuenta entra cada uno y a cuál se le da permiso.

mod common;

use common::origin::Origin;
use common::*;
use engine::profile::Value;
use engine::*;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// Otro PC con una invitación para ese nombre, y la dirección por donde entra.
async fn guest(engine: &Engine, origin: &Origin, away: &Folder, id: &str, name: &str) -> (Engine, String) {
    let friend = open(&away.0, origin).await.unwrap();
    let code = engine.invite(id, name).await.unwrap();
    friend.join_at(&code, engine.host_addr(id)).unwrap();
    let there = until(&friend, "la dirección", |s| s.guests.first().is_some_and(|g| g.address.is_some())).await;
    (friend, there.guests[0].address.clone().unwrap())
}

async fn empty(engine: &Engine) {
    until(engine, "que no quede nadie", |s| s.servers[0].players.is_empty()).await;
}

/// Entra un momento y se va.
async fn visit(engine: &Engine, address: &str, name: &str) {
    let inside = play(address, name).await;
    until(engine, "que entre", |s| s.servers[0].players.iter().any(|p| p.name == name)).await;
    drop(inside);
    empty(engine).await;
}

/// Las órdenes que ha recibido el servidor.
fn orders(engine: &Engine, id: &str) -> Vec<String> {
    text(engine.server_folder(id).unwrap().join("ordenes.txt")).lines().map(String::from).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_que_un_jugador_consigue_escribir_no_da_permisos() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("fingir"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Fingir")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let me = play(&on.address, "Steve").await;
    ordered(&files, "op Steve").await;

    // Un caballo con nombre que se mueve raro, y una línea igual que la del juego
    // desde un sitio donde no hay nadie.
    for line in [
        "WARN Ana[/127.0.0.1:1] logged in with entity id (vehicle of Ana) moved wrongly! 0.31",
        "INFO Ana[/127.0.0.1:1] logged in with entity id 7 at ([world]0.5, 64.0, 0.5)",
        "INFO ya están las dos",
    ] {
        engine.command(&id, &format!("escribe {line}")).unwrap();
    }
    until(&engine, "las líneas", |_| engine.lines(&id, 0).iter().any(|l| l.text == "ya están las dos")).await;
    let owner = view(&engine, &id).record.owner.clone();
    assert_eq!((owner.player.as_deref(), owner.pending), (Some("Steve"), None));

    // Alguien de la casa juega de verdad en este PC, con otra cuenta.
    drop(me);
    until(&engine, "que salga", |s| s.servers[0].players.iter().all(|p| p.name != "Steve")).await;
    let _her = play(&on.address, "Ana").await;
    until(&engine, "la otra cuenta", |s| s.servers[0].record.owner.pending.as_deref() == Some("Ana")).await;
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
async fn sin_comprobar_las_cuentas_no_basta_con_el_nombre() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("nombres"), Folder::new("nombres-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Nombres")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.set(&id, "cuentas", Value::Bool(false)).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let (friend, address) = guest(&engine, &origin, &away, &id, "Luis").await;

    let me = play(&on.address, "Steve").await;
    ordered(&files, "op Steve").await;
    drop(me);
    // Manda solo mientras juega desde aquí.
    ordered(&files, "deop Steve").await;

    let _luis = play(&address, "Steve").await;
    let posed = What::Posed { player: "Steve".into(), friend: Some("Luis".into()) };
    until(&engine, "el aviso", |s| s.servers[0].events.iter().any(|e| e.what == posed)).await;
    empty(&engine).await;
    let all = orders(&engine, &id);
    assert!(all.iter().any(|o| o.starts_with("kick Steve ")), "{all:?}");
    assert_eq!(all.iter().filter(|o| *o == "op Steve").count(), 1, "{all:?}");
    assert_eq!(view(&engine, &id).record.friends["Luis"].player, None, "no pasa a ser su cuenta");
    // Con el suyo sí puede jugar.
    let _luis = play(&address, "Luis_1").await;
    until(&engine, "Luis", |s| s.servers[0].friends[0].playing.as_deref() == Some("Luis_1")).await;
    engine.shutdown().await;
    friend.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn volver_a_una_copia_no_devuelve_permisos() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("permisos"), Folder::new("permisos-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Permisos")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let (friend, address) = guest(&engine, &origin, &away, &id, "Luis").await;
    engine.allow(&id, Some("Luis"), |a| a.operator = true).unwrap();
    let luis = play(&address, "Luis_1").await;
    ordered(&files, "op Luis_1").await;
    engine.backup(&id).await.unwrap();

    // Se portó mal.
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

/// Los operadores que tiene apuntados el juego, con el tipo de su cuenta.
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
    panic!("son operadores {:?}, y no {wanted:?}: {}", operators(files), text(files.join("ordenes.txt")));
}

#[tokio::test(flavor = "multi_thread")]
async fn quien_entro_antes_desde_su_otro_pc_tambien_manda_en_este() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("otro-pc"), Folder::new("otro-pc-2"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Dos equipos")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let (friend, address) = guest(&engine, &origin, &away, &id, "Notebook").await;
    visit(&engine, &address, "Steve").await;
    assert_eq!(view(&engine, &id).record.friends["Notebook"].player.as_deref(), Some("Steve"));

    // Podría ser un amigo de visita: se pregunta, y hasta entonces no se le da nada.
    let me = play(&on.address, "Steve").await;
    until(&engine, "la pregunta", |s| s.servers[0].record.owner.pending.as_deref() == Some("Steve")).await;
    assert!(operators(&files).is_empty() && !orders(&engine, &id).contains(&"op Steve".to_string()));
    engine.accept_account(&id, None).unwrap();
    settled(&files, &[("Steve", '4')]).await;

    // Entrar por la otra invitación, que no da permiso, no se lo quita.
    drop(me);
    empty(&engine).await;
    visit(&engine, &address, "Steve").await;
    let all = orders(&engine, &id);
    assert_eq!(all.iter().filter(|o| o.ends_with("op Steve")).count(), 1, "{all:?}");

    // Un cambio y el contrario, con el juego atareado: vale el último.
    std::fs::write(files.join("lento.txt"), "300").unwrap();
    engine.allow(&id, None, |a| a.operator = false).unwrap();
    engine.allow(&id, None, |a| a.operator = true).unwrap();
    ordered(&files, "deop Steve").await;
    settled(&files, &[("Steve", '4')]).await;
    engine.shutdown().await;
    friend.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_permiso_sigue_a_la_cuenta_aunque_cambie_como_se_comprueba() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("cambio-cuentas"));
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

    // Sin comprobarlas, nadie lo tiene hasta que entra. Aunque se cerrara con esa
    // persona dentro: lo sería cualquiera que llegara antes con su nombre.
    let address = turn(false).await;
    assert_eq!(operators(&files), []);
    let _me = play(&address, "Steve").await;
    settled(&files, &[("Steve", '3')]).await;
    let address = turn(false).await;
    assert_eq!(operators(&files), []);
    let _me = play(&address, "Steve").await;
    settled(&files, &[("Steve", '3')]).await;

    // Al volver, el juego todavía recuerda la cuenta de antes, y esa no sirve.
    let address = turn(true).await;
    let _me = play(&address, "Steve").await;
    until(&engine, "el permiso de la buena", |_| operators(&files).contains(&("Steve".into(), '4'))).await;
    assert!(view(&engine, &id).record.owner.operator);
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn quien_se_hace_pasar_por_quien_manda_no_deja_otro_operador() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("fingir-2"), Folder::new("fingir-2-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Fingir más")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.set(&id, "cuentas", Value::Bool(false)).unwrap();
    // A Eva se lo dieron a mano, hace tiempo.
    let eva = r#"[{ "uuid": "5627dd98-e6be-3c21-b8a8-e92344183641", "name": "Eva" }]"#;
    std::fs::write(files.join("ops.json"), eva).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let (friend, address) = guest(&engine, &origin, &away, &id, "Luis").await;
    let _me = play(&on.address, "Steve").await;
    settled(&files, &[("Eva", '3'), ("Steve", '3')]).await;

    // El juego echa a quien ya estaba con ese nombre, y le deja su permiso un momento.
    std::fs::write(files.join("lento.txt"), "250").unwrap();
    let mut luis = play(&address, "Steve").await;
    luis.write_all(b"/op Malo\n").await.unwrap();
    until(&engine, "que lo consiga", |_| operators(&files).iter().any(|(name, _)| name == "Malo")).await;
    settled(&files, &[("Eva", '3')]).await;
    empty(&engine).await;

    // Quien lleva el servidor vuelve, y lo tiene otra vez.
    let _me = play(&on.address, "Steve").await;
    settled(&files, &[("Eva", '3'), ("Steve", '3')]).await;
    // Desde otro PC de casa no se sabe quién es: puede jugar, pero sin el permiso.
    let port = on.address.rsplit(':').next().unwrap().parse().unwrap();
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.9:0".parse().unwrap()).unwrap();
    let mut other = socket.connect(([127, 0, 0, 1], port).into()).await.unwrap();
    other.write_all(b"Steve\n/op Malo\n").await.unwrap();
    settled(&files, &[("Eva", '3')]).await;
    let inside = &view(&engine, &id).players;
    assert!(inside.iter().any(|p| p.name == "Steve" && p.who == Who::Unknown), "{inside:?}");
    engine.shutdown().await;
    friend.shutdown().await;
}
