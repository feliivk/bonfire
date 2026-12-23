//! Dos extremos reales en este PC, con servidores de eco haciendo de juego.

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::{sleep, timeout};
use tunnel::{Host, JoinError, Joined, Network, Port, Proto, SecretKey, Status, Store, join};

const LIMIT: Duration = Duration::from_secs(20);

// Los servidores de mentira solo escuchan dentro de este PC: si lo hicieran en
// la red, Windows preguntaría al usuario en cada prueba.

/// Contesta primero con la IP del cliente y luego repite lo que llegue.
async fn tcp_server() -> Port {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let number = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, from)) = listener.accept().await {
            tokio::spawn(async move {
                let std::net::IpAddr::V4(ip) = from.ip() else { panic!("IPv4") };
                stream.write_all(&ip.octets()).await.unwrap();
                let (mut r, mut w) = stream.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    Port { proto: Proto::Tcp, number }
}

async fn udp_server() -> Port {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let number = socket.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65_535];
        loop {
            if let Ok((n, from)) = socket.recv_from(&mut buf).await {
                let _ = socket.send_to(&buf[..n], from).await;
            }
        }
    });
    Port { proto: Proto::Udp, number }
}

async fn enter(host: &Host, name: &str) -> Joined {
    let code = host.invite(name).unwrap();
    join(&code, SecretKey::generate(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap()
}

async fn connect(port: u16) -> (TcpStream, [u8; 4]) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut ip = [0u8; 4];
    timeout(LIMIT, stream.read_exact(&mut ip)).await.unwrap().unwrap();
    (stream, ip)
}

/// Reintenta, porque UDP puede perder paquetes sin que sea un fallo.
async fn udp_echo(port: u16, payload: &[u8]) -> bool {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket.connect(("127.0.0.1", port)).await.unwrap();
    let mut buf = vec![0u8; 65_535];
    for _ in 0..10 {
        socket.send(payload).await.unwrap();
        if let Ok(Ok(n)) = timeout(Duration::from_millis(500), socket.recv(&mut buf)).await {
            return &buf[..n] == payload;
        }
    }
    false
}

#[tokio::test]
async fn tcp_y_udp_llegan_enteros() {
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let host = Host::start("Prueba", vec![tcp, udp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    assert_eq!(ana.game, "Prueba");
    assert_ne!(ana.ports[0].local, tcp.number);
    assert_ne!(ana.ports[1].local, udp.number);

    let data: Vec<u8> = (0..4_000_000u32).map(|i| (i % 253) as u8).collect();
    let (stream, _) = connect(ana.ports[0].local).await;
    let (mut r, mut w) = stream.into_split();
    let sent = data.clone();
    tokio::spawn(async move {
        w.write_all(&sent).await.unwrap();
        w.shutdown().await.unwrap();
    });
    let mut got = vec![];
    timeout(LIMIT, r.read_to_end(&mut got)).await.unwrap().unwrap();
    assert!(got == data, "llegaron {} de {} bytes", got.len(), data.len());

    for size in [0, 1, 1100, 1400, 4000, 20_000] {
        let payload: Vec<u8> = (0..size).map(|i| (i % 249) as u8).collect();
        assert!(udp_echo(ana.ports[1].local, &payload).await, "UDP de {size} bytes");
    }
}

/// Para no cortarle la partida a quien cierra la ventana sin pensar.
#[tokio::test]
async fn se_sabe_si_el_juego_esta_abierto() {
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let host = Host::start("Prueba", vec![tcp, udp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    assert!(!ana.playing());
    // El chat de voz no es el juego.
    assert!(udp_echo(ana.ports[1].local, b"hola").await);
    assert!(!ana.playing());

    let (game, _) = connect(ana.ports[0].local).await;
    assert!(ana.playing());
    drop(game);
    timeout(LIMIT, async {
        while ana.playing() {
            sleep(Duration::from_millis(20)).await
        }
    })
    .await
    .unwrap();

    let host = Host::start("Por UDP", vec![udp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    assert!(!ana.playing());
    assert!(udp_echo(ana.ports[0].local, b"hola").await);
    assert!(ana.playing());
}

/// Con el servidor apagado, en su puerto puede haber otra cosa.
#[tokio::test]
async fn cerrada_no_deja_pasar_a_nadie() {
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let host = Host::start("Prueba", vec![tcp, udp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    host.set_open(false);
    let mut stream = TcpStream::connect(("127.0.0.1", ana.ports[0].local)).await.unwrap();
    let mut said = [0; 4];
    assert!(timeout(LIMIT, stream.read_exact(&mut said)).await.unwrap().is_err(), "nadie contesta");
    let voice = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    voice.send_to(b"hola", ("127.0.0.1", ana.ports[1].local)).await.unwrap();
    assert!(timeout(Duration::from_millis(500), voice.recv_from(&mut said)).await.is_err());
    // No hace falta volver a entrar.
    host.set_open(true);
    connect(ana.ports[0].local).await;
    assert!(udp_echo(ana.ports[1].local, b"hola").await);
    assert_eq!(*ana.status.borrow(), Status::Online);
}

#[tokio::test]
async fn cada_amigo_tiene_su_ip() {
    let tcp = tcp_server().await;
    let host = Host::start("Prueba", vec![tcp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    let luis = enter(&host, "Luis").await;
    let (_a, ip_ana) = connect(ana.ports[0].local).await;
    let (_l, ip_luis) = connect(luis.ports[0].local).await;
    if cfg!(not(target_os = "macos")) {
        assert_eq!(ip_ana, [127, 77, 0, 1]);
        assert_eq!(ip_luis, [127, 77, 0, 2]);
    }
    assert_eq!(host.friends().iter().filter(|f| f.online).count(), 2);
}

/// El amigo ve el estado en vivo y puede pedir cosas; cada uno, lo suyo.
#[tokio::test]
async fn las_noticias_y_los_pedidos_llegan() {
    let port = tcp_server().await;
    let mut host = Host::start("Prueba", vec![port], Store::in_memory(), Network::Local).await.unwrap();
    let mut requests = host.take_requests().unwrap();
    assert!(host.take_requests().is_none());
    host.invite("Ana").unwrap();
    host.announce(|name| format!("apagado para {name}"));

    let mut ana = enter(&host, "Ana").await;
    let news = async |joined: &mut Joined, expected: &str| {
        timeout(LIMIT, joined.news.wait_for(|n| n.as_deref() == Some(expected))).await.unwrap().unwrap();
    };
    news(&mut ana, "apagado para Ana").await;
    host.announce(|name| format!("encendido para {name}"));
    news(&mut ana, "encendido para Ana").await;

    let asked = tokio::spawn(ana.ask("encender".into()));
    let request = timeout(LIMIT, requests.recv()).await.unwrap().unwrap();
    assert_eq!((request.friend.as_str(), request.text.as_str()), ("Ana", "encender"));
    request.answer.send("voy".into()).unwrap();
    assert_eq!(asked.await.unwrap().unwrap(), "voy");

    // Y el juego sigue pasando por el mismo túnel.
    let (_, ip) = connect(ana.ports[0].local).await;
    assert_eq!(std::net::Ipv4Addr::from(ip), host.friends()[0].ip);
}

#[tokio::test]
async fn la_invitacion_es_de_un_solo_pc() {
    let tcp = tcp_server().await;
    let host = Host::start("Prueba", vec![tcp], Store::in_memory(), Network::Local).await.unwrap();
    let code = host.invite("Ana").unwrap();
    let key = SecretKey::generate();
    let first = join(&code, key.clone(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap();

    let other = join(&code, SecretKey::generate(), Network::Local, Some(host.addr()), &[], &[]).await;
    assert!(matches!(other, Err(JoinError::Denied(r)) if r.contains("otro PC")));
    assert_eq!(*first.status.borrow(), Status::Online);

    // El mismo PC sí puede volver.
    first.leave().await;
    join(&code, key, Network::Local, Some(host.addr()), &[], &[]).await.unwrap();
}

#[tokio::test]
async fn quitar_el_acceso_corta_en_el_acto() {
    let tcp = tcp_server().await;
    let host = Host::start("Prueba", vec![tcp], Store::in_memory(), Network::Local).await.unwrap();
    let code = host.invite("Ana").unwrap();
    let key = SecretKey::generate();
    let mut ana = join(&code, key.clone(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap();
    let (mut stream, _) = connect(ana.ports[0].local).await;

    assert!(host.revoke("Ana").unwrap());
    timeout(LIMIT, ana.status.wait_for(|s| matches!(s, Status::Ended(r) if r.contains("quitó")))).await.unwrap().unwrap();
    let mut buf = [0u8; 1];
    let read = timeout(LIMIT, stream.read(&mut buf)).await.unwrap();
    assert!(matches!(read, Ok(0) | Err(_)));

    let again = join(&code, key, Network::Local, Some(host.addr()), &[], &[]).await;
    assert!(matches!(again, Err(JoinError::Denied(_))));
}

/// Un mod abre otro puerto con el servidor ya encendido.
#[tokio::test]
async fn los_puertos_cambian_sin_pedir_otro_codigo() {
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let host = Host::start("Prueba", vec![tcp], Store::in_memory(), Network::Local).await.unwrap();
    let (code, key) = (host.invite("Ana").unwrap(), SecretKey::generate());
    let mut ana = join(&code, key.clone(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap();
    let before = ana.ports.clone();
    host.set_ports(vec![tcp]).unwrap();
    assert_eq!(*ana.status.borrow(), Status::Online, "si no cambia nada, no se corta a nadie");

    let clock = Instant::now();
    host.set_ports(vec![tcp, udp]).unwrap();
    timeout(LIMIT, ana.status.wait_for(|s| *s == Status::PortsChanged)).await.unwrap().unwrap();
    ana.leave().await;
    let ana = join(&code, key, Network::Local, Some(host.addr()), &before, &[]).await.unwrap();
    assert_eq!(ana.ports.iter().map(|p| p.shared).collect::<Vec<_>>(), [tcp, udp]);
    assert_eq!(ana.ports[0], before[0], "la dirección del juego no cambia");
    connect(ana.ports[0].local).await;
    assert!(udp_echo(ana.ports[1].local, b"hola").await);
    assert!(clock.elapsed() < Duration::from_secs(5), "tardó {:?}", clock.elapsed());
}

/// Un servidor de este PC necesita un puerto que estaba puesto para el de un
/// amigo.
#[tokio::test]
async fn un_puerto_se_suelta_y_se_recupera_sin_salir() {
    let (tcp, page) = (tcp_server().await, tcp_server().await);
    // En un solo PC, el número de la voz ya lo tendría el servidor de eco. Tiene
    // que ser de los que Windows no reparte, o se lo lleva otra prueba.
    let free = (20_000..30_000).find(|port| std::net::UdpSocket::bind(("127.0.0.1", *port)).is_ok()).unwrap();
    let voice = Port { proto: Proto::Udp, number: free };
    let host = Host::start("Prueba", vec![tcp, voice, page], Store::in_memory(), Network::Local).await.unwrap();
    let mut ana = enter(&host, "Ana").await;
    let before = ana.ports.clone();
    assert_eq!(before[1].local, free);
    let (mut playing, _) = connect(before[0].local).await;

    assert!(!ana.release(before[0].local), "el del juego no se suelta");
    assert!(ana.release(free) && ana.release(before[2].local));
    let mine = timeout(LIMIT, async {
        loop {
            match UdpSocket::bind(("127.0.0.1", free)).await {
                Ok(socket) => break socket,
                Err(_) => sleep(Duration::from_millis(10)).await,
            }
        }
    });
    let mine = mine.await.unwrap();

    // La página se abre en otro sitio; la voz espera a que quede libre el suyo.
    assert!(ana.reclaim(&[before[2].local]).await);
    assert_eq!(ana.ports[1].local, 0);
    assert_ne!(ana.ports[2].local, before[2].local);
    connect(ana.ports[2].local).await;
    drop(mine);
    assert!(!ana.reclaim(&[free]).await, "todavía es de otro");
    assert!(ana.reclaim(&[]).await);
    assert_eq!(ana.ports[1], before[1]);

    // Mientras tanto, la partida siguió.
    let mut heard = [0; 4];
    playing.write_all(b"sigo").await.unwrap();
    timeout(LIMIT, playing.read_exact(&mut heard)).await.unwrap().unwrap();
    assert_eq!((&heard, &*ana.status.borrow()), (b"sigo", &Status::Online));
}

/// Usa internet y los servidores públicos de iroh: `cargo test -- --ignored`
async fn over_internet(network: Network) {
    let dir = std::env::temp_dir().join(format!("tunel-prueba-{}-{network:?}", std::process::id()));
    let file = dir.join("anfitrion.json");
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let ports = vec![tcp, udp];
    let host = Host::start("Prueba", ports.clone(), Store::open(&file).unwrap(), network).await.unwrap();
    assert!(host.online(LIMIT).await, "sin conexión con los servidores de iroh");

    // Solo con el código, como lo haría un amigo de verdad.
    let code = host.invite("Ana").unwrap().to_string().parse().unwrap();
    let mut ana = join(&code, SecretKey::generate(), network, None, &[], &[]).await.unwrap();
    connect(ana.ports[0].local).await;
    assert!(udp_echo(ana.ports[1].local, &[5; 1400]).await);
    sleep(Duration::from_secs(3)).await;
    println!("{network:?}: {:?}", ana.link());

    // El anfitrión reinicia la app: el mismo código tiene que seguir valiendo.
    host.shutdown().await;
    timeout(LIMIT, ana.status.wait_for(|s| *s == Status::Reconnecting)).await.unwrap().unwrap();
    let _host = Host::start("Prueba", ports, Store::open(&file).unwrap(), network).await.unwrap();
    timeout(LIMIT * 3, ana.status.wait_for(|s| *s == Status::Online)).await.unwrap().unwrap();
    connect(ana.ports[0].local).await;
    assert!(udp_echo(ana.ports[1].local, &[6; 1400]).await);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
#[ignore]
async fn internet_directa() {
    over_internet(Network::Internet).await;
}

#[tokio::test]
#[ignore]
async fn internet_por_intermediario() {
    over_internet(Network::RelayOnly).await;
}

/// Tráfico parecido al de un juego: 30 paquetes por segundo durante 20 s.
async fn measure(network: Network) {
    let udp = udp_server().await;
    let host = Host::start("Prueba", vec![udp], Store::in_memory(), network).await.unwrap();
    assert!(host.online(LIMIT).await);
    let code = host.invite("Ana").unwrap();
    let ana = join(&code, SecretKey::generate(), network, None, &[], &[]).await.unwrap();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket.connect(("127.0.0.1", ana.ports[0].local)).await.unwrap();
    sleep(Duration::from_secs(4)).await;

    const TOTAL: u32 = 600;
    let start = std::time::Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(33));
    let (mut sent, mut times) = (0u32, vec![]);
    let mut buf = [0u8; 300];
    let mut departures = vec![Duration::ZERO; TOTAL as usize];
    let end = start + Duration::from_secs(23);
    while (times.len() as u32) < TOTAL && std::time::Instant::now() < end {
        tokio::select! {
            _ = tick.tick(), if sent < TOTAL => {
                let mut packet = [0u8; 200];
                packet[..4].copy_from_slice(&sent.to_be_bytes());
                departures[sent as usize] = start.elapsed();
                socket.send(&packet).await.unwrap();
                sent += 1;
            }
            n = socket.recv(&mut buf) => {
                assert_eq!(n.unwrap(), 200);
                let id = u32::from_be_bytes(buf[..4].try_into().unwrap());
                times.push(start.elapsed() - departures[id as usize]);
            }
            _ = sleep(Duration::from_millis(500)) => {}
        }
    }
    times.sort();
    let at = |p: usize| times[(times.len() - 1) * p / 100].as_millis();
    println!(
        "{network:?}: enviados {sent}, perdidos {}, ida y vuelta ms: mediana {}, p95 {}, máx {} | iroh: {:?}",
        sent as usize - times.len(),
        at(50),
        at(95),
        at(100),
        ana.link()
    );
}

#[tokio::test]
#[ignore]
async fn medir_directa() {
    measure(Network::Internet).await;
}

#[tokio::test]
#[ignore]
async fn medir_intermediario() {
    measure(Network::RelayOnly).await;
}
