//! Quién es quién: con qué cuenta entra cada uno y a cuál se le da permiso.

mod comun;

use comun::origen::Origin;
use comun::*;
use motor::profile::Value;
use motor::*;
use std::time::Duration;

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
