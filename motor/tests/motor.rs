//! El motor entero contra un Minecraft y unos sitios de descarga de mentira.

mod comun;

use chrono::Datelike;
use comun::origen::{Origin, put, side_mods};
use comun::*;
use motor::art::Flame;
use motor::backup::Reason;
use motor::land::Land;
use motor::profile::Value;
use motor::providers::{Provider, Query};
use motor::schedule::Schedule;
use motor::*;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread")]
async fn de_crear_a_jugar_con_un_amigo() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("casa"), Folder::new("amigo"));
    let engine = open(&home.0, &origin).await.unwrap();

    let releases = engine.releases("minecraft", "paper").await.unwrap();
    let list: Vec<(&str, bool)> = releases.iter().map(|r| (r.version.as_str(), r.testing)).collect();
    assert_eq!(list, [("26.4.1", true), ("26.4", true), ("26.3", false), ("26.2.1", false), ("26.1", false), ("1.21.11", false)]);
    let downloads = engine.downloads("minecraft", "paper", "26.3").await.unwrap();
    assert_eq!(downloads.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["Paper 26.3", "Java 25"]);

    // Sin aceptar las condiciones no se crea nada.
    let error = engine.create(NewServer { terms: false, ..basic("Isla") }).unwrap_err();
    assert!(error.to_string().contains("condiciones"), "{error}");
    let template = engine.templates("minecraft").remove(0);
    let mut new = basic("Isla de Ñandú");
    if let NewWay::Scratch { settings, .. } = &mut new.way {
        *settings = template.settings;
    }
    let id = installed(&engine, new).await;
    assert_eq!(id, "isla-de-nandu");
    let files = engine.server_folder(&id).unwrap();
    assert!(text(files.join("server.jar")).starts_with("jar de paper-26.3-8.jar"), "la estable, no la última");

    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    let properties = text(files.join("server.properties"));
    for line in
        ["white-list=false", "server-ip=127.0.0.1", "difficulty=normal", "spawn-protection=0", "motd=Una fogata entre amigos"]
    {
        assert!(properties.lines().any(|l| l == line), "falta {line} en\n{properties}");
    }
    ordered(&files, "gamerule players_sleeping_percentage 1").await;
    let orders = ordered(&files, "gamerule spawn_phantoms false").await;
    assert!(!orders.contains("keep_inventory"), "lo que no cambió no se manda: {orders}");
    assert_eq!(image::open(files.join("server-icon.png")).unwrap().to_rgba8().dimensions(), (64, 64));

    // El dueño entra desde este PC y es operador.
    let _me = play(&on.address, "Steve").await;
    ordered(&files, "op Steve").await;

    // Una amiga entra desde otro PC con su código.
    let code = engine.invite(&id, " Ana ").await.unwrap();
    assert_eq!(engine.invite(&id, "Ana").await.unwrap(), code);
    let own = engine.join(&code).unwrap_err().to_string();
    assert!(own.contains("tu propio servidor"), "{own}");
    let friend = open(&away.0, &origin).await.unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let ready = |s: &Snapshot| s.guests.first().is_some_and(|g| g.news.as_ref().is_some_and(|n| n.players == ["Steve"]));
    let seen = until(&friend, "las noticias del anfitrión", ready).await.guests.remove(0);
    assert_eq!((seen.name.as_str(), seen.version.as_str()), ("Isla de Ñandú", "26.3"));
    assert_eq!((seen.flame, seen.land), (Flame::Alma, Land::Costa), "ve el mismo sitio que su amigo");
    let address = seen.address.unwrap();
    assert_ne!(address, on.address, "en un solo PC no pueden usar el mismo puerto");
    let her = play(&address, "AnaMC").await;
    let now = until(&engine, "Ana jugando", |s| s.servers[0].friends[0].playing.is_some()).await.servers.remove(0);
    assert_eq!(now.players[1], Player { name: "AnaMC".into(), who: Who::Friend("Ana".into()) });

    engine.allow(&id, Some("Ana"), |a| a.operator = true).unwrap();
    ordered(&files, "op AnaMC").await;
    drop(her);
    until(&engine, "Ana se fue", |s| s.servers[0].players.len() == 1).await;

    // Un ajuste se nota al momento y otro pide reiniciar.
    engine.set(&id, "conservar", Value::Bool(true)).unwrap();
    ordered(&files, "gamerule keep_inventory true").await;
    assert!(!engine.snapshot().servers[0].restart_needed);
    engine.set(&id, "jugadores", Value::Int(4)).unwrap();
    assert!(engine.snapshot().servers[0].restart_needed);
    assert!(engine.set(&id, "jugadores", Value::Int(4000)).is_err());
    assert!(engine.set(&id, "mensaje", Value::Text("hola\nstop".into())).is_err());

    // Al quitarle el acceso se corta y deja de ser operadora.
    engine.revoke(&id, "Ana").await.unwrap();
    ordered(&files, "deop AnaMC").await;
    until(&friend, "el fin", |s| matches!(&s.guests[0].phase, GuestPhase::Ended(why) if why.contains("quitó"))).await;
    // Pegar el mismo código es volver a probar, no otro servidor en la lista.
    assert_eq!(friend.join(&code).unwrap(), guest);
    until(&friend, "la respuesta", |s| matches!(&s.guests[0].phase, GuestPhase::Ended(why) if why.contains("no existe"))).await;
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
async fn copias_con_el_servidor_encendido_y_vuelta_atras() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("copias"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Copias")).await;
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let files = engine.server_folder(&id).unwrap();

    engine.backup(&id).await.unwrap();
    let orders = ordered(&files, "save-on").await;
    let order: Vec<&str> = orders.lines().filter(|l| l.starts_with("save")).collect();
    assert_eq!(order, ["save-off", "save-all flush", "save-on"]);
    let copy = engine.snapshot().servers[0].backups[0].clone();
    assert_eq!((copy.reason, copy.version.as_str()), (Reason::Manual, "26.3"));

    // Con el servidor encendido no se restaura.
    assert!(engine.restore(&id, &copy.file, false).await.is_err());
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;
    std::fs::write(files.join("world/level.dat"), "roto").unwrap();
    engine.restore(&id, &copy.file, false).await.unwrap();
    assert_eq!(text(files.join("world/level.dat")), "mundo nuevo");
    assert!(files.join("server.jar").exists());
    let reasons = || engine.snapshot().servers[0].backups.iter().map(|b| b.reason).collect::<Vec<_>>();
    assert_eq!(reasons(), [Reason::Safety, Reason::Manual]);
    // Lo que hay ahora ya está guardado: no hace falta otra igual.
    engine.restore(&id, &copy.file, false).await.unwrap();
    assert_eq!(reasons(), [Reason::Safety, Reason::Manual]);
    // Salvo que la hayan borrado desde el Explorador. Con la ventana abierta, bonfire
    // todavía la tiene en su lista.
    let safe = view(&engine, &id).backups[0].file.clone();
    let kept = home.0.join("copias").join(&id);
    std::fs::rename(kept.join(&copy.file), kept.join("fuera.zip")).unwrap();
    engine.restore(&id, &safe, false).await.unwrap();
    assert_eq!((text(files.join("world/level.dat")).as_str(), reasons()), ("roto", vec![Reason::Safety; 2]));
    std::fs::rename(kept.join("fuera.zip"), kept.join(&copy.file)).unwrap();
    std::fs::remove_file(kept.join(&view(&engine, &id).backups[0].file)).unwrap();
    engine.restore(&id, &copy.file, false).await.unwrap();
    assert_eq!(text(files.join("world/level.dat")), "mundo nuevo");

    // El reloj del PC estuvo adelantado, y la copia de ahora sale como la más vieja.
    for day in 1..=6 {
        put(&home.0, &format!("copias/{id}/2099-01-0{day}_10-00-00_previa_26.3.zip"), "de mañana");
    }
    // Desde que se hizo, el mundo cambió de carpeta: al volver, es la de entonces.
    engine.set_property(&id, "level-name", Value::Text("otro".into())).unwrap();
    assert_eq!(view(&engine, &id).record.world, "otro");
    engine.restore(&id, &copy.file, false).await.unwrap();
    let now = view(&engine, &id);
    assert_eq!(now.record.world, "world");
    let count =
        |future: bool| now.backups.iter().filter(|b| b.reason == Reason::Safety && (b.at.year() == 2099) == future).count();
    assert_eq!((count(false), count(true)), (2, 3), "sobran las de mañana, no las de ahora");
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    assert!(text(files.join("server.properties")).contains("level-name=world"));
    engine.shutdown().await;
    assert_eq!(engine.snapshot().servers[0].phase, Phase::Off);
}

/// Un plugin puede tener su base de datos bloqueada, y por eso no se queda sin copia
/// todo lo demás.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn lo_que_no_se_pudo_copiar_se_dice_una_vez() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("bloqueado"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Bloqueado")).await;
    let files = engine.server_folder(&id).unwrap();
    put(&files, "world/level.dat", "mundo");
    put(&files, "plugins/mapa/x.mv.db", "datos");
    let held = std::fs::File::options().read(true).write(true).open(files.join("plugins/mapa/x.mv.db")).unwrap();
    held.lock().unwrap();
    let last = || view(&engine, &id).events[0].what.clone();
    engine.backup(&id).await.unwrap();
    assert_eq!(last(), What::BackupWithout(vec!["plugins/mapa/x.mv.db".into()]));
    engine.backup(&id).await.unwrap();
    assert_eq!(last(), What::Backup);
    drop(held);
    // Lo que no está en la copia de ahora no se puede borrar al volver a otra.
    let rights = |file: PathBuf, args: [&str; 2]| {
        assert!(std::process::Command::new("icacls").arg(file).args(args).output().unwrap().status.success());
    };
    let copy = view(&engine, &id).backups[0].file.clone();
    rights(files.join("plugins/mapa/x.mv.db"), ["/deny", "*S-1-1-0:(RD)"]);
    let aside = engine.restore(&id, &copy, false).await.unwrap().unwrap();
    rights(aside.join("plugins/mapa/x.mv.db"), ["/remove:d", "*S-1-1-0"]);
    assert_eq!((text(aside.join("plugins/mapa/x.mv.db")).as_str(), files.join("plugins/mapa").exists()), ("datos", false));

    // Sin poder guardar lo de ahora no se cambia por lo de una copia, salvo que se
    // pida. Entonces queda aparte.
    put(&files, "world/level.dat", "otro día");
    let world = std::fs::File::options().read(true).write(true).open(files.join("world/level.dat")).unwrap();
    world.lock().unwrap();
    let copy = view(&engine, &id).backups[0].file.clone();
    let error = engine.restore(&id, &copy, false).await.unwrap_err();
    assert!(error.downcast_ref::<NotSaved>().is_some_and(|e| e.0.contains("world/level.dat")), "{error:#}");
    assert_eq!(view(&engine, &id).backups.len(), 3);
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quien_deja_fuera_la_lista_blanca_se_le_abre() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("lista"), Folder::new("lista-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Solo invitados")).await;
    engine.set(&id, "lista_blanca", Value::Bool(true)).unwrap();
    let error = engine.admit(&id, "Steve_1", true).await.unwrap_err().to_string();
    assert!(error.contains("Enciende el servidor"), "{error}");
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;

    let friend = open(&away.0, &origin).await.unwrap();
    let code = engine.invite(&id, "Ana").await.unwrap();
    friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let there = until(&friend, "la dirección", |s| s.guests.first().is_some_and(|g| g.address.is_some())).await;
    let address = there.guests[0].address.clone().unwrap();
    knock(&address, "Steve_1").await;
    let first = What::Refused { player: "Steve_1".into(), friend: Some("Ana".into()) };
    // El diario es lo último que se escribe: con él, lo demás ya está.
    let told = |s: &Snapshot| s.servers[0].events.first().is_some_and(|e| e.what == first);
    let shut = until(&engine, "quién se quedó fuera", told).await.servers.remove(0);
    assert_eq!(shut.refused, [Player { name: "Steve_1".into(), who: Who::Friend("Ana".into()) }]);
    // Insistir no llena el diario.
    knock(&address, "Steve_1").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(view(&engine, &id).events.iter().filter(|e| e.what == first).count(), 1);

    let error = engine.admit(&id, "Nadie", true).await.unwrap_err().to_string();
    assert!(error.contains("no encontró a «Nadie»"), "{error}");
    assert!(engine.admit(&id, "@a", true).await.is_err(), "nada de órdenes por el nombre");
    engine.admit(&id, " Steve_1 ", true).await.unwrap();
    assert_eq!(engine.allowed(&id).unwrap(), ["Steve_1"]);
    assert!(view(&engine, &id).refused.is_empty(), "ya no hay nadie esperando");
    let _he = play(&address, "Steve_1").await;
    until(&engine, "jugando", |s| s.servers[0].players.len() == 1).await;
    engine.admit(&id, "Steve_1", false).await.unwrap();
    assert!(engine.allowed(&id).unwrap().is_empty());
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn un_amigo_con_permiso_lo_enciende() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("pide"), Folder::new("pide-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Noche")).await;
    let code = engine.invite(&id, "Luis").await.unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    // En un solo PC, el túnel del amigo ocuparía el puerto del servidor apagado.
    let port = engine.snapshot().servers[0].record.port;
    let taken = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    until(&friend, "noticias", |s| s.guests[0].news.is_some()).await;
    drop(taken);

    let error = friend.ask_to_start(guest).await.unwrap_err().to_string();
    assert!(error.contains("no te dio permiso"), "{error}");
    engine.allow(&id, Some("Luis"), |a| a.can_start = true).unwrap();
    until(&friend, "el permiso", |s| s.guests[0].news.as_ref().is_some_and(|n| n.can_start)).await;
    friend.ask_to_start(guest).await.unwrap();
    let on = |s: &Snapshot| s.guests[0].news.as_ref().is_some_and(|n| n.state == HostState::On);
    until(&friend, "que se encienda", on).await;
    assert!(engine.snapshot().servers[0].events.iter().any(|e| e.what == What::OnBy("Luis".into())));
    engine.shutdown().await;
    // Con la ventana del anfitrión cerrada, el amigo lo ve ausente y sigue probando.
    until(&friend, "ausente", |s| s.guests[0].phase != GuestPhase::Online).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pedirlo_muchas_veces_es_pedirlo_una() {
    // Por cada trozo de lo que se baja.
    let slow = Duration::from_millis(40);
    let (origin, home, away) = (Origin::start(0, slow).await, Folder::new("insiste"), Folder::new("insiste-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Insiste")).await;
    let code = engine.invite(&id, "Luis").await.unwrap();
    engine.allow(&id, Some("Luis"), |a| a.can_start = true).unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    // Como arriba: en un solo PC, su túnel ocuparía el puerto del servidor apagado.
    let taken = std::net::TcpListener::bind(("127.0.0.1", view(&engine, &id).record.port)).unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    until(&friend, "noticias", |s| s.guests[0].news.is_some()).await;
    drop(taken);

    // Mientras se instala un mod no se puede encender: queda para cuando termine.
    let found = engine.search_addons(&id, &[Provider::Modrinth], Query::of("")).await.unwrap().found;
    let chunky = found.into_iter().find(|h| h.slug == "chunky").unwrap();
    let busy = tokio::spawn({
        let (engine, id) = (engine.clone(), id.clone());
        async move { engine.add_addon(&id, &chunky, None).await }
    });
    until(&engine, "el trabajo", |s| s.servers[0].job.is_some()).await;
    for _ in 0..6 {
        friend.ask_to_start(guest).await.unwrap();
    }
    assert_eq!(view(&engine, &id).phase, Phase::Off, "sigue con el mod");
    busy.await.unwrap().unwrap();
    let on = phase(&engine, Phase::On).await;
    assert_eq!(on.events.iter().filter(|e| e.what == What::OnBy("Luis".into())).count(), 1, "{:?}", on.events);
    engine.stop(&id).await.unwrap();
    let off = |s: &Snapshot| s.guests[0].news.as_ref().is_some_and(|n| n.state == HostState::Off);
    until(&friend, "que se apague", off).await;
    // Y otro día se le vuelve a hacer caso.
    friend.ask_to_start(guest).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.shutdown().await;
    friend.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_chat_de_voz_y_el_mapa_tambien_llegan() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("voz"), Folder::new("voz-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Voz")).await;
    let code = engine.invite(&id, "Luis").await.unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let before = until(&friend, "la conexión", |s| s.guests[0].news.is_some()).await.guests.remove(0);
    assert_eq!(before.sides, []);

    // Los mods escriben su puerto la primera vez que arrancan.
    let numbers = (port(), port());
    let voice = UdpSocket::bind(("127.0.0.1", numbers.0)).await.unwrap();
    let map = TcpListener::bind(("127.0.0.1", numbers.1)).await.unwrap();
    let files = engine.server_folder(&id).unwrap();
    // Del que ya se quitó solo queda su archivo, y su puerto no es para nadie.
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
    let now = until(&friend, "los puertos nuevos", |s| s.guests[0].sides.len() == 2).await.guests.remove(0);
    assert_eq!(now.address, before.address, "la dirección del juego no cambia");
    assert_eq!((now.sides[0].name.as_str(), now.sides[1].name.as_str()), ("Chat de voz", "Mapa"));
    // En un solo PC el número ya lo tiene el servidor, y el juego no la oiría.
    assert!(now.sides[0].blocked && now.sides[0].page.is_none());

    let page = now.sides[1].page.clone().unwrap();
    let number = page.strip_prefix("http://amigo-1.localhost:").expect("cada amigo, con su nombre").parse::<u16>().unwrap();
    let mut visit = TcpStream::connect(("127.0.0.1", number)).await.unwrap();
    visit.write_all(b"hola").await.unwrap();
    let (mut arrived, mut heard) = (map.accept().await.unwrap().0, [0; 4]);
    arrived.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"hola");
    let mouth = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut said = vec![0; 2000];
    let size = loop {
        mouth.send_to(&[7; 1100], ("127.0.0.1", numbers.0 + 1)).await.unwrap();
        if let Ok(Ok((size, _))) = timeout(Duration::from_millis(500), voice.recv_from(&mut said)).await {
            break size;
        }
    };
    assert_eq!(size, 1100, "la voz llega entera");
    engine.shutdown().await;
    friend.shutdown().await;
}

/// Minecraft busca la voz siempre en el mismo número, y el mod cierra el servidor
/// entero si no puede abrirlo.
#[tokio::test(flavor = "multi_thread")]
async fn el_puerto_de_la_voz_es_para_el_servidor_propio() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("voz-mia"), Folder::new("voz-suya"));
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
            std::fs::write(files.join("voz.txt"), port.to_string()).unwrap();
        }
    };
    // El de mi amigo está en otro PC: aquí no abre nada.
    let friend = open(&away.0, &origin).await.unwrap();
    let theirs = installed(&friend, basic("Suyo")).await;
    talks(&friend, &theirs, None);
    let code = friend.invite(&theirs, "Yo").await.unwrap();
    friend.start(&theirs).await.unwrap();

    let me = open(&home.0, &origin).await.unwrap();
    me.join_at(&code, friend.host_addr(&theirs)).unwrap();
    let heard = |s: &Snapshot| s.guests[0].sides.first().is_some_and(|voice| !voice.blocked);
    let before = until(&me, "la voz de mi amigo", heard).await.guests.remove(0);

    let (mine, other) = (installed(&me, basic("Mío")).await, installed(&me, basic("Otro")).await);
    talks(&me, &mine, Some(voice));
    talks(&me, &other, Some(voice));
    me.start(&mine).await.unwrap();
    until(&me, "el mío encendido", |_| view(&me, &mine).phase == Phase::On).await;
    // La voz de mi amigo deja su puerto. Lo demás ni se entera.
    let gave_way = |s: &Snapshot| s.guests[0].sides[0].blocked;
    let now = until(&me, "que la voz de mi amigo deje el puerto", gave_way).await.guests.remove(0);
    assert_eq!((now.phase, now.address), (GuestPhase::Online, before.address), "sigo en la partida");
    assert!(!now.sides[1].blocked && now.sides[1].page.is_some());
    assert_eq!(now.sides[1].page, before.sides[1].page);

    let why = me.start(&other).await.unwrap_err().to_string();
    assert!(why.contains("«Mío»") && why.contains(&voice.to_string()), "{why}");
    me.stop(&mine).await.unwrap();
    until(&me, "que vuelva la voz de mi amigo", heard).await;

    // Si lo tiene un programa cualquiera, el servidor se cierra y se sabe por qué.
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    talks(&me, &other, Some(taken.local_addr().unwrap().port()));
    me.edit(&other, |r| r.restart = false).unwrap();
    me.start(&other).await.unwrap();
    until(&me, "el cierre", |_| matches!(view(&me, &other).phase, Phase::Crashed(_))).await;
    let Phase::Crashed(trouble) = view(&me, &other).phase else { unreachable!() };
    assert_eq!(trouble.title, "El chat de voz no pudo abrir su puerto");
    friend.shutdown().await;
    me.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn si_se_cae_dice_por_que_y_vuelve_solo() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("caidas"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Frágil")).await;
    let files = engine.server_folder(&id).unwrap();

    std::fs::write(files.join("falla.txt"), "java.lang.OutOfMemoryError: Java heap space").unwrap();
    engine.start(&id).await.unwrap();
    let crashed = |s: &Snapshot| matches!(s.servers[0].phase, Phase::Crashed(_));
    let now = until(&engine, "la caída", crashed).await;
    assert!(matches!(&now.servers[0].phase, Phase::Crashed(t) if t.title == "Falta memoria"), "{:?}", now.servers[0].phase);
    std::fs::remove_file(files.join("falla.txt")).unwrap();

    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.command(&id, "/crash").unwrap();
    let now = until(&engine, "la segunda caída", crashed).await;
    assert!(matches!(&now.servers[0].phase, Phase::Crashed(t) if t.help.contains("a propósito")), "{:?}", now.servers[0].phase);
    phase(&engine, Phase::On).await;

    // Se rompe, pero al salir no lo dice: tampoco es un apagado normal.
    engine.command(&id, "crash limpio").unwrap();
    let now = until(&engine, "la tercera caída", crashed).await;
    assert!(matches!(&now.servers[0].phase, Phase::Crashed(t) if t.help.contains("sin decirlo")), "{:?}", now.servers[0].phase);
    phase(&engine, Phase::On).await;

    // Escribir «stop» en la consola es un apagado normal.
    engine.command(&id, "stop").unwrap();
    phase(&engine, Phase::Off).await;
    assert!(engine.command(&id, "list").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn si_se_rompe_y_no_se_cierra_lo_cierra_bonfire() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("colgado"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Colgado")).await;
    std::fs::write(engine.server_folder(&id).unwrap().join("cuelga.txt"), "").unwrap();
    engine.start(&id).await.unwrap();
    let now = until(&engine, "la caída", |s| matches!(s.servers[0].phase, Phase::Crashed(_))).await;
    let Phase::Crashed(trouble) = &now.servers[0].phase else { unreachable!() };
    assert_eq!(trouble.title, "Java no pudo abrir su conexión interna");
    assert_eq!(now.servers[0].record.process, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn si_ya_guardo_y_no_sale_se_cierra_sin_esperar() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("atascado"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, scratch("Atascado", "fabric", "26.3")).await;
    std::fs::write(engine.server_folder(&id).unwrap().join("cuelga-al-salir.txt"), "").unwrap();
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    // Escrito en el juego, para que bonfire no sepa que alguien lo quería apagar.
    engine.command(&id, "stop").unwrap();
    let now = until(&engine, "que se cierre", |s| s.servers[0].phase.idle()).await;
    assert_eq!(now.servers[0].phase, Phase::Off, "no es una caída: ya había guardado");
}

#[tokio::test(flavor = "multi_thread")]
async fn el_que_quedo_encendido_se_apaga_guardando() {
    let (origin, before, after) = (Origin::start(0, Duration::ZERO).await, Folder::new("antes"), Folder::new("despues"));
    let first = open(&before.0, &origin).await.unwrap();
    let id = installed(&first, basic("Viejo")).await;
    first.start(&id).await.unwrap();
    phase(&first, Phase::On).await;

    // Otro bonfire encuentra en sus datos un servidor que no abrió él.
    let dir = after.0.join("servidores").join(&id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(before.0.join("servidores").join(&id).join("bonfire.json"), dir.join("bonfire.json")).unwrap();
    let second = open(&after.0, &origin).await.unwrap();
    assert_eq!(second.snapshot().servers[0].phase, Phase::Orphan);
    assert!(second.start(&id).await.is_err());
    // Y mientras esté abierto, nadie más puede usar su carpeta.
    assert!(open(&after.0, &origin).await.is_err_and(|e| e.is::<AlreadyOpen>()));

    second.stop(&id).await.unwrap();
    assert_eq!(second.snapshot().servers[0].phase, Phase::Off);
    phase(&first, Phase::Off).await;
    assert!(first.server_folder(&id).unwrap().join("apagado-limpio.txt").exists(), "se cerró a la fuerza");
}

#[tokio::test(flavor = "multi_thread")]
async fn si_el_puerto_esta_ocupado_usa_otro() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("puerto"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Ocupado")).await;
    let port = engine.snapshot().servers[0].record.port;
    let _other = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    engine.start(&id).await.unwrap();
    let on = phase(&engine, Phase::On).await;
    assert_ne!(on.record.port, port);
    TcpStream::connect(&on.address).await.unwrap();
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_con_sus_dependencias_y_cambio_de_version() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("plugins"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Mods")).await;

    let search = async |text: &str| engine.search_addons(&id, &[Provider::Modrinth], Query::of(text)).await.unwrap().found;
    let hits = search("").await;
    assert_eq!(hits.len(), 4);
    let voice = hits.iter().find(|h| h.slug == "voicechat").unwrap();
    assert!(voice.friends);
    assert_eq!(engine.add_addon(&id, voice, None).await.unwrap(), 1, "y su biblioteca");
    assert!(engine.add_addon(&id, voice, None).await.is_err(), "dos veces no");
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
        [("biblioteca-1.0.jar".into(), true), ("bluemap-1.0.jar".into(), true), ("voicechat-1.0.jar".into(), true)]
    );

    // Encendido no se quitan, porque Windows no deja borrar algo abierto.
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    assert!(engine.remove_addon(&id, "bluemap-1.0.jar").await.is_err());
    assert!(engine.update(&id, "26.4.1").await.is_err());
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;

    assert!(engine.update(&id, "26.2.1").await.is_err(), "nunca hacia atrás");
    // Si la descarga falla, sigue en la de antes.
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
        [("biblioteca-2.0.jar".into(), true), ("bluemap-1.0.jar".into(), false), ("voicechat-2.0.jar".into(), false)]
    );

    // Cuando sale el que faltaba, vuelve solo. El que apagó el usuario, no.
    assert!(engine.update_addons(&id).await.unwrap().is_empty());
    origin.late.store(true, Ordering::Relaxed);
    assert_eq!(engine.update_addons(&id).await.unwrap(), ["BlueMap"]);
    assert_eq!(
        state(&engine),
        [("biblioteca-2.0.jar".into(), true), ("bluemap-2.0.jar".into(), true), ("voicechat-2.0.jar".into(), false)]
    );
    let server = engine.snapshot().servers.remove(0);
    assert_eq!((server.record.version.as_str(), server.backups[0].reason), ("26.4.1", Reason::Safety));

    // Si el antivirus se lleva el programa, se vuelve a bajar y nada más cambia.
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
async fn una_lista_de_amigos_danada_se_aparta_y_se_dice() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("lista-danada"));
    put(&home.0, "conexiones.json", "[{\"id\": 1, \"co");
    let engine = open(&home.0, &origin).await.unwrap();
    let now = engine.snapshot();
    assert!(now.guests.is_empty() && now.warnings.len() == 1 && now.warnings[0].contains("otro código"), "{:?}", now.warnings);
    assert_eq!(text(home.0.join("conexiones.dañado.json")), "[{\"id\": 1, \"co");
    engine.shutdown().await;
}

/// Otro programa la tiene abierta para él solo, como hace un antivirus.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn una_lista_de_amigos_ocupada_no_se_borra() {
    use std::os::windows::fs::OpenOptionsExt;
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("ocupada"), Folder::new("ocupada-amigo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Ocupada")).await;
    let code = engine.invite(&id, "Ana").await.unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    friend.join_at(&code, engine.host_addr(&id)).unwrap();
    until(&friend, "noticias", |s| s.guests[0].news.is_some()).await;
    friend.shutdown().await;
    let list = text(away.0.join("conexiones.json"));
    let hold = |name: &str| {
        put(&away.0.join(name), "conexiones.json", &list);
        let file = away.0.join(name).join("conexiones.json");
        std::fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap()
    };

    // Si la suelta enseguida, ni se nota.
    let held = hold("un-momento");
    let letting = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        drop(held);
    });
    let friend = open(&away.0.join("un-momento"), &origin).await.unwrap();
    letting.await.unwrap();
    let now = friend.snapshot();
    assert!(now.guests.len() == 1 && now.warnings.is_empty(), "{:?}", now.warnings);
    friend.shutdown().await;

    // Si no, se dice, y lo que había sigue ahí.
    let held = hold("todo-el-rato");
    let friend = open(&away.0.join("todo-el-rato"), &origin).await.unwrap();
    let now = friend.snapshot();
    assert!(now.guests.is_empty() && now.warnings[0].contains("otro programa"), "{:?}", now.warnings);
    drop(held);
    let error = friend.join_at(&code, None).unwrap_err().to_string();
    assert!(error.contains("ábrelo otra vez"), "{error}");
    friend.shutdown().await;
    assert_eq!(text(away.0.join("todo-el-rato/conexiones.json")), list);
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn una_descarga_danada_no_se_instala() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("danada"));
    let engine = open(&home.0, &origin).await.unwrap();
    origin.corrupt.store(true, Ordering::Relaxed);
    let id = engine.create(scratch("Dañado", "vanilla", "26.3")).unwrap();
    let failed = |s: &Snapshot| matches!(&s.servers[0].phase, Phase::NotInstalled(t) if t.help.contains("llegó dañada"));
    until(&engine, "el aviso", failed).await;
    assert!(engine.start(&id).await.is_err());
    assert!(!engine.server_folder(&id).unwrap().join("server.jar").exists());
    origin.corrupt.store(false, Ordering::Relaxed);
    engine.retry(&id).await.unwrap();
    phase(&engine, Phase::Off).await;

    let other = engine.create(scratch("Dañado", "fabric", "26.3")).unwrap();
    assert_eq!(other, "danado-2");
    until(&engine, "Fabric", |s| s.servers.iter().all(|v| v.phase == Phase::Off)).await;
    let ports: Vec<u16> = engine.snapshot().servers.iter().map(|s| s.record.port).collect();
    assert_ne!(ports[0], ports[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn sigue_su_horario() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("horario"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Puntual")).await;
    let now = chrono::Local::now();
    let minute = |offset: i64| {
        use chrono::Timelike;
        (i64::from(now.hour() * 60 + now.minute()) + offset).rem_euclid(1440) as u16
    };
    let window = |on, off| Some(Schedule { days: [true; 7], on: minute(on), off: minute(off) });
    // Guardar un horario ya empezado no enciende nada por sorpresa.
    engine.set_schedule(&id, window(-30, 30)).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(engine.snapshot().servers[0].phase, Phase::Off);
    // Al abrir la ventana dentro del horario, sí.
    engine.edit(&id, |r| r.schedule_done = None).unwrap();
    phase(&engine, Phase::On).await;
    engine.edit(&id, |r| (r.schedule, r.schedule_done) = (window(-60, -1), None)).unwrap();
    phase(&engine, Phase::Off).await;
    // Al quitarlo no se olvida: se propone si se vuelve a poner.
    engine.set_schedule(&id, None).unwrap();
    engine.set_schedule(&id, None).unwrap();
    let record = engine.snapshot().servers[0].record.clone();
    assert_eq!((record.schedule, record.schedule_before), (None, window(-60, -1)));
}
