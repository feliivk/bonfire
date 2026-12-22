//! El motor entero contra un Minecraft y unos sitios de descarga de mentira.

mod origen;

use motor::art::Flame;
use motor::backup::Reason;
use motor::profile::Value;
use motor::schedule::Schedule;
use motor::*;
use origen::Origin;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tunel::Network;

const LIMIT: Duration = Duration::from_secs(15);

/// Las pruebas corren a la vez: cada servidor necesita su propio puerto.
static PORT: AtomicU16 = AtomicU16::new(27100);

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("fogata-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Folder(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn open(dir: &Path, origin: &Origin) -> anyhow::Result<Engine> {
    Engine::open(Config {
        dir: dir.to_path_buf(),
        endpoints: origin.endpoints(),
        network: Network::Local,
        helper: origen::fake_server(),
        system_java: false,
    })
    .await
}

fn basic(name: &str) -> NewServer {
    NewServer {
        name: name.into(),
        flame: Flame::Alma,
        game: "minecraft".into(),
        kind: "paper".into(),
        version: "26.3".into(),
        settings: BTreeMap::new(),
        memory: 1024,
        world: None,
        terms: true,
    }
}

/// Crea el servidor y espera a que esté instalado.
async fn installed(engine: &Engine, new: NewServer) -> String {
    let id = engine.create(new).unwrap();
    engine.edit(&id, |r| r.port = PORT.fetch_add(1, Ordering::Relaxed)).unwrap();
    phase(engine, Phase::Off).await;
    id
}

/// Espera a que la foto cumpla algo y la devuelve.
async fn until(engine: &Engine, what: &str, check: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let mut changes = engine.changes();
    let wait = async {
        loop {
            let now = engine.snapshot();
            if check(&now) {
                return now;
            }
            changes.changed().await.unwrap();
        }
    };
    match timeout(LIMIT, wait).await {
        Ok(now) => now,
        Err(_) => panic!("no llegó: {what}\n{:#?}", engine.snapshot()),
    }
}

async fn phase(engine: &Engine, wanted: Phase) -> ServerView {
    let what = format!("{wanted:?}");
    until(engine, &what, |s| s.servers.first().is_some_and(|v| v.phase == wanted && v.job.is_none())).await.servers.remove(0)
}

async fn play(address: &str, name: &str) -> BufReader<TcpStream> {
    let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
    stream.write_all(format!("{name}\n").as_bytes()).await.unwrap();
    let mut hello = String::new();
    timeout(LIMIT, stream.read_line(&mut hello)).await.unwrap().unwrap();
    assert_eq!(hello, "hola\n");
    stream
}

fn text(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Espera a que el servidor reciba esa orden.
async fn ordered(files: &Path, order: &str) -> String {
    for _ in 0..200 {
        let all = text(files.join("ordenes.txt"));
        if all.lines().any(|l| l == order) {
            return all;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no llegó la orden «{order}»: {}", text(files.join("ordenes.txt")));
}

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
    let id = installed(&engine, NewServer { settings: template.settings, ..basic("Isla de Ñandú") }).await;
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
    assert_eq!((seen.name.as_str(), seen.flame, seen.version.as_str()), ("Isla de Ñandú", Flame::Alma, "26.3"));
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
    let orders = text(files.join("ordenes.txt"));
    let order: Vec<&str> = orders.lines().filter(|l| l.starts_with("save")).collect();
    assert_eq!(order, ["save-off", "save-all flush", "save-on"]);
    let copy = engine.snapshot().servers[0].backups[0].clone();
    assert_eq!((copy.reason, copy.version.as_str()), (Reason::Manual, "26.3"));

    // Con el servidor encendido no se restaura.
    assert!(engine.restore(&id, &copy.file).await.is_err());
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;
    std::fs::write(files.join("world/level.dat"), "roto").unwrap();
    engine.restore(&id, &copy.file).await.unwrap();
    assert_eq!(text(files.join("world/level.dat")), "mundo nuevo");
    assert!(files.join("server.jar").exists());
    let reasons: Vec<Reason> = engine.snapshot().servers[0].backups.iter().map(|b| b.reason).collect();
    assert_eq!(reasons, [Reason::Safety, Reason::Manual]);
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.shutdown().await;
    assert_eq!(engine.snapshot().servers[0].phase, Phase::Off);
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

    // Escribir «stop» en la consola es un apagado normal.
    engine.command(&id, "stop").unwrap();
    phase(&engine, Phase::Off).await;
    assert!(engine.command(&id, "list").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn el_que_quedo_encendido_se_apaga_guardando() {
    let (origin, before, after) = (Origin::start(0, Duration::ZERO).await, Folder::new("antes"), Folder::new("despues"));
    let first = open(&before.0, &origin).await.unwrap();
    let id = installed(&first, basic("Viejo")).await;
    first.start(&id).await.unwrap();
    phase(&first, Phase::On).await;

    // Otra Fogata encuentra en sus datos un servidor que no abrió ella.
    let dir = after.0.join("servidores").join(&id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(before.0.join("servidores").join(&id).join("fogata.json"), dir.join("fogata.json")).unwrap();
    let second = open(&after.0, &origin).await.unwrap();
    assert_eq!(second.snapshot().servers[0].phase, Phase::Orphan);
    assert!(second.start(&id).await.is_err());
    // Y mientras esté abierta, nadie más puede usar su carpeta.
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

    let hits = engine.search_addons(&id, "").await.unwrap();
    assert_eq!(hits.len(), 4);
    let voice = hits.iter().find(|h| h.slug == "voicechat").unwrap();
    assert!(voice.needed_by_friends());
    assert_eq!(engine.add_addon(&id, voice).await.unwrap(), 1, "y su biblioteca");
    assert!(engine.add_addon(&id, voice).await.is_err(), "dos veces no");
    let map = engine.search_addons(&id, "bluemap").await.unwrap().remove(0);
    engine.add_addon(&id, &map).await.unwrap();
    let state = |e: &Engine| {
        let server = e.snapshot().servers.remove(0);
        server.addons.into_iter().map(|a| (a.file, a.enabled)).collect::<Vec<_>>()
    };
    assert_eq!(
        state(&engine),
        [("biblioteca-1.0.jar".into(), true), ("bluemap-1.0.jar".into(), true), ("voicechat-1.0.jar".into(), true)]
    );

    // Encendido no se quitan, porque Windows no deja borrar algo abierto.
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    assert!(engine.remove_addon(&id, "bluemap-1.0.jar").is_err());
    assert!(engine.update(&id, "26.4.1").await.is_err());
    engine.stop(&id).await.unwrap();
    phase(&engine, Phase::Off).await;

    assert!(engine.update(&id, "26.2.1").await.is_err(), "nunca hacia atrás");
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
    engine.remove_addon(&id, "bluemap-2.0.jar").unwrap();
    assert_eq!(state(&engine).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn una_descarga_danada_no_se_instala() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("danada"));
    let engine = open(&home.0, &origin).await.unwrap();
    origin.corrupt.store(true, Ordering::Relaxed);
    let id = engine.create(NewServer { kind: "vanilla".into(), ..basic("Dañado") }).unwrap();
    let failed = |s: &Snapshot| matches!(&s.servers[0].phase, Phase::NotInstalled(t) if t.help.contains("llegó dañada"));
    until(&engine, "el aviso", failed).await;
    assert!(engine.start(&id).await.is_err());
    assert!(!engine.server_folder(&id).unwrap().join("server.jar").exists());
    origin.corrupt.store(false, Ordering::Relaxed);
    engine.retry(&id).await.unwrap();
    phase(&engine, Phase::Off).await;

    let other = engine.create(NewServer { kind: "fabric".into(), ..basic("Dañado") }).unwrap();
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
}
