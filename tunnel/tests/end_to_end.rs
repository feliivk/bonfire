//! Two real endpoints on this PC, with echo servers acting as the game.

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::{sleep, timeout};
use tunnel::{Host, JoinError, Joined, Network, Port, Proto, SecretKey, Status, Store, join};

const LIMIT: Duration = Duration::from_secs(20);

// The fake servers only listen inside this PC: if they did so on the network, Windows would ask the
// user on every test.

/// First answers with the client's IP and then repeats whatever arrives.
async fn tcp_server() -> Port {
    tcp_server_on(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap())
}

fn tcp_server_on(listener: TcpListener) -> Port {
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

/// Retries, because UDP can lose packets without it being a failure.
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
async fn tcp_and_udp_arrive_whole() {
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let host = Host::start("Test", vec![tcp, udp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    assert_eq!(ana.game, "Test");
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
    assert!(got == data, "{} of {} bytes arrived", got.len(), data.len());

    for size in [0, 1, 1100, 1400, 4000, 20_000] {
        let payload: Vec<u8> = (0..size).map(|i| (i % 249) as u8).collect();
        assert!(udp_echo(ana.ports[1].local, &payload).await, "UDP of {size} bytes");
    }
}

/// So as not to cut the game off for someone who closes the window without thinking.
#[tokio::test]
async fn it_is_known_whether_the_game_is_open() {
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let host = Host::start("Test", vec![tcp, udp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    assert!(!ana.playing());
    // Voice chat is not the game.
    assert!(udp_echo(ana.ports[1].local, b"hello").await);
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

    let host = Host::start("Over UDP", vec![udp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    assert!(!ana.playing());
    assert!(udp_echo(ana.ports[0].local, b"hello").await);
    assert!(ana.playing());
}

/// With the server off, there may be something else on its port.
#[tokio::test]
async fn closed_it_lets_nobody_through() {
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let host = Host::start("Test", vec![tcp, udp], Store::in_memory(), Network::Local).await.unwrap();
    let ana = enter(&host, "Ana").await;
    host.set_open(false);
    let mut stream = TcpStream::connect(("127.0.0.1", ana.ports[0].local)).await.unwrap();
    let mut said = [0; 4];
    assert!(timeout(LIMIT, stream.read_exact(&mut said)).await.unwrap().is_err(), "nobody answers");
    let voice = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    voice.send_to(b"hello", ("127.0.0.1", ana.ports[1].local)).await.unwrap();
    assert!(timeout(Duration::from_millis(500), voice.recv_from(&mut said)).await.is_err());
    // No need to rejoin.
    host.set_open(true);
    connect(ana.ports[0].local).await;
    assert!(udp_echo(ana.ports[1].local, b"hello").await);
    assert_eq!(*ana.status.borrow(), Status::Online);
}

#[tokio::test]
async fn each_friend_has_their_own_ip() {
    let tcp = tcp_server().await;
    let host = Host::start("Test", vec![tcp], Store::in_memory(), Network::Local).await.unwrap();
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

/// The friend sees the status live and can ask for things; each one, their own.
#[tokio::test]
async fn news_and_requests_arrive() {
    let port = tcp_server().await;
    let mut host = Host::start("Test", vec![port], Store::in_memory(), Network::Local).await.unwrap();
    let mut requests = host.take_requests().unwrap();
    assert!(host.take_requests().is_none());
    host.invite("Ana").unwrap();
    host.announce(|name| format!("off for {name}"));

    let mut ana = enter(&host, "Ana").await;
    let news = async |joined: &mut Joined, expected: &str| {
        timeout(LIMIT, joined.news.wait_for(|n| n.as_deref() == Some(expected))).await.unwrap().unwrap();
    };
    news(&mut ana, "off for Ana").await;
    host.announce(|name| format!("on for {name}"));
    news(&mut ana, "on for Ana").await;

    let asked = tokio::spawn(ana.ask("turn on".into()));
    let request = timeout(LIMIT, requests.recv()).await.unwrap().unwrap();
    assert_eq!((request.friend.as_str(), request.text.as_str()), ("Ana", "turn on"));
    request.answer.send("coming".into()).unwrap();
    assert_eq!(asked.await.unwrap().unwrap(), "coming");

    // And the game keeps going through the same tunnel.
    let (_, ip) = connect(ana.ports[0].local).await;
    assert_eq!(std::net::Ipv4Addr::from(ip), host.friends()[0].ip);
}

#[tokio::test]
async fn the_invite_is_for_a_single_pc() {
    let tcp = tcp_server().await;
    let host = Host::start("Test", vec![tcp], Store::in_memory(), Network::Local).await.unwrap();
    let code = host.invite("Ana").unwrap();
    let key = SecretKey::generate();
    let first = join(&code, key.clone(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap();

    let other = join(&code, SecretKey::generate(), Network::Local, Some(host.addr()), &[], &[]).await;
    assert!(matches!(other, Err(JoinError::Denied(r)) if r.contains("Another PC")));
    assert_eq!(*first.status.borrow(), Status::Online);

    // The same PC can come back.
    first.leave().await;
    join(&code, key, Network::Local, Some(host.addr()), &[], &[]).await.unwrap();
}

#[tokio::test]
async fn removing_access_cuts_off_at_once() {
    let tcp = tcp_server().await;
    let host = Host::start("Test", vec![tcp], Store::in_memory(), Network::Local).await.unwrap();
    let code = host.invite("Ana").unwrap();
    let key = SecretKey::generate();
    let mut ana = join(&code, key.clone(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap();
    let (mut stream, _) = connect(ana.ports[0].local).await;

    assert!(host.revoke("Ana").unwrap());
    timeout(LIMIT, ana.status.wait_for(|s| matches!(s, Status::Ended(r) if r.contains("took away")))).await.unwrap().unwrap();
    let mut buf = [0u8; 1];
    let read = timeout(LIMIT, stream.read(&mut buf)).await.unwrap();
    assert!(matches!(read, Ok(0) | Err(_)));

    let again = join(&code, key, Network::Local, Some(host.addr()), &[], &[]).await;
    assert!(matches!(again, Err(JoinError::Denied(_))));
}

/// A mod opens another port with the server already on.
#[tokio::test]
async fn ports_change_without_asking_for_another_code() {
    // Its number is not one of those the system hands out: another test could take the next one,
    // which is Ana's, between leaving and joining again.
    let game = (20_000..30_000).find_map(|port| std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).ok()).unwrap();
    game.set_nonblocking(true).unwrap();
    let (tcp, udp) = (tcp_server_on(TcpListener::from_std(game).unwrap()), udp_server().await);
    let host = Host::start("Test", vec![tcp], Store::in_memory(), Network::Local).await.unwrap();
    let (code, key) = (host.invite("Ana").unwrap(), SecretKey::generate());
    let mut ana = join(&code, key.clone(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap();
    let before = ana.ports.clone();
    host.set_ports(vec![tcp]).unwrap();
    assert_eq!(*ana.status.borrow(), Status::Online, "if nothing changes, nobody is cut off");

    let clock = Instant::now();
    host.set_ports(vec![tcp, udp]).unwrap();
    timeout(LIMIT, ana.status.wait_for(|s| *s == Status::PortsChanged)).await.unwrap().unwrap();
    ana.leave().await;
    let ana = join(&code, key, Network::Local, Some(host.addr()), &before, &[]).await.unwrap();
    assert_eq!(ana.ports.iter().map(|p| p.shared).collect::<Vec<_>>(), [tcp, udp]);
    assert_eq!(ana.ports[0], before[0], "the address of the game does not change");
    connect(ana.ports[0].local).await;
    assert!(udp_echo(ana.ports[1].local, b"hello").await);
    assert!(clock.elapsed() < Duration::from_secs(5), "it took {:?}", clock.elapsed());
}

/// A server on this PC needs a port that was set up for a friend's.
#[tokio::test]
async fn a_port_is_released_and_recovered_without_leaving() {
    let (tcp, page) = (tcp_server().await, tcp_server().await);
    // On a single PC, the echo server would already have the voice number. It has to be one of
    // those Windows does not hand out, or another test takes it.
    let free = (20_000..30_000).find(|port| std::net::UdpSocket::bind(("127.0.0.1", *port)).is_ok()).unwrap();
    let voice = Port { proto: Proto::Udp, number: free };
    let host = Host::start("Test", vec![tcp, voice, page], Store::in_memory(), Network::Local).await.unwrap();
    let mut ana = enter(&host, "Ana").await;
    let before = ana.ports.clone();
    assert_eq!(before[1].local, free);
    let (mut playing, _) = connect(before[0].local).await;

    assert!(!ana.release(before[0].local), "the one of the game is not let go");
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

    // The page opens somewhere else; voice waits for its own to be free.
    assert!(ana.reclaim(&[before[2].local]).await);
    assert_eq!(ana.ports[1].local, 0);
    assert_ne!(ana.ports[2].local, before[2].local);
    connect(ana.ports[2].local).await;
    drop(mine);
    assert!(!ana.reclaim(&[free]).await, "it still belongs to another");
    assert!(ana.reclaim(&[]).await);
    assert_eq!(ana.ports[1], before[1]);

    // Meanwhile, the game went on.
    let mut heard = [0; 5];
    playing.write_all(b"going").await.unwrap();
    timeout(LIMIT, playing.read_exact(&mut heard)).await.unwrap().unwrap();
    assert_eq!((&heard, &*ana.status.borrow()), (b"going", &Status::Online));
}

/// Uses the internet and iroh's public servers: `cargo test -- --ignored`
async fn over_internet(network: Network) {
    let dir = std::env::temp_dir().join(format!("tunnel-test-{}-{network:?}", std::process::id()));
    let file = dir.join("anfitrion.json");
    let (tcp, udp) = (tcp_server().await, udp_server().await);
    let ports = vec![tcp, udp];
    let host = Host::start("Test", ports.clone(), Store::open(&file).unwrap(), network).await.unwrap();
    assert!(host.online(LIMIT).await, "no connection with the iroh servers");

    // With just the code, as a real friend would.
    let code = host.invite("Ana").unwrap().to_string().parse().unwrap();
    let mut ana = join(&code, SecretKey::generate(), network, None, &[], &[]).await.unwrap();
    connect(ana.ports[0].local).await;
    assert!(udp_echo(ana.ports[1].local, &[5; 1400]).await);
    sleep(Duration::from_secs(3)).await;
    println!("{network:?}: {:?}", ana.link());

    // The host restarts the app: the same code has to keep working.
    host.shutdown().await;
    timeout(LIMIT, ana.status.wait_for(|s| *s == Status::Reconnecting)).await.unwrap().unwrap();
    let _host = Host::start("Test", ports, Store::open(&file).unwrap(), network).await.unwrap();
    timeout(LIMIT * 3, ana.status.wait_for(|s| *s == Status::Online)).await.unwrap().unwrap();
    connect(ana.ports[0].local).await;
    assert!(udp_echo(ana.ports[1].local, &[6; 1400]).await);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
#[ignore]
async fn internet_direct() {
    over_internet(Network::Internet).await;
}

#[tokio::test]
#[ignore]
async fn internet_via_relay() {
    over_internet(Network::RelayOnly).await;
}

/// Traffic like a game's: 30 packets per second for 20 s.
async fn measure(network: Network) {
    let udp = udp_server().await;
    let host = Host::start("Test", vec![udp], Store::in_memory(), network).await.unwrap();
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
        "{network:?}: sent {sent}, lost {}, round trip ms: median {}, p95 {}, max {} | iroh: {:?}",
        sent as usize - times.len(),
        at(50),
        at(95),
        at(100),
        ana.link()
    );
}

#[tokio::test]
#[ignore]
async fn measure_direct() {
    measure(Network::Internet).await;
}

#[tokio::test]
#[ignore]
async fn measure_relay() {
    measure(Network::RelayOnly).await;
}
