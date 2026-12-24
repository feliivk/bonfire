//! The friend's side: it opens the same ports on their PC, so the game connects to `localhost` as
//! if the server were there.

use crate::code::{InviteCode, Token};
use crate::host::{REFUSALS, Refusal, is_port_closed};
use crate::keep;
use crate::net::{self, Link, Network};
use crate::ports::{port_is_free, tcp_taken, udp_taken};
use crate::wire::{
    ALPN, CLOSE_REPLACED, CLOSE_REVOKED, Port, Proto, REQUEST_PORT, Reassembler, Reply, read_msg, send_packet, write_msg,
};
use anyhow::{Context, Result, anyhow};
use i18n::{t, tr};
use iroh::endpoint::{Connection, ConnectionError};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{sleep, timeout};

const MAX_LOCAL_SESSIONS: usize = 64;
/// The port numbers are chosen by the other PC. Few are opened for it, and none of those Windows
/// reserves for its own use.
const MAX_PORTS: usize = 8;
const FIRST_PORT: u16 = 1024;
/// Whoever joins and leaves at once is not inside: it waits before insisting.
const SETTLED: Duration = Duration::from_secs(20);
/// A game over UDP does not say when it closes: if it is silent this long, it is gone.
const QUIET: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum JoinError {
    /// The host said no.
    Denied(String),
    /// Not now, but maybe later. It is a whole sentence, for whoever is waiting.
    Later(String),
    /// The other PC was not reached.
    Unreachable,
    /// What the system says, with its own words.
    Other(anyhow::Error),
}

impl fmt::Display for JoinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JoinError::Denied(reason) | JoinError::Later(reason) => f.write_str(reason),
            JoinError::Unreachable => f.write_str(t!(
                "Couldn't reach your friend's PC. Check that they have the app open and that you both have internet."
            )),
            JoinError::Other(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for JoinError {}

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Online,
    Reconnecting,
    /// The host changed the ports: [`join`] has to be called again.
    PortsChanged,
    /// It will not be retried; the text explains why.
    Ended(String),
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct LocalPort {
    pub shared: Port,
    /// Usually the same; it changes if it was already taken on this PC. It is zero while released
    /// (see [`Joined::release`]).
    pub local: u16,
}

pub struct Joined {
    pub game: String,
    pub ports: Vec<LocalPort>,
    pub status: watch::Receiver<Status>,
    /// What the host says about the server. Empty if their version is old.
    pub news: watch::Receiver<Option<String>>,
    endpoint: Endpoint,
    conn: watch::Receiver<Option<Connection>>,
    /// What serves each port, in the order of `ports`.
    doors: Arc<Mutex<Vec<Door>>>,
    tasks: JoinSet<()>,
}

/// A port open on this PC.
struct Door {
    task: AbortHandle,
    udp: Option<Arc<LocalUdp>>,
    /// There is one copy per open connection, besides this one and the one kept by whoever serves
    /// them.
    flows: Arc<()>,
}

impl Joined {
    pub fn link(&self) -> Option<Link> {
        self.conn.borrow().as_ref().and_then(net::link)
    }

    /// Whether the game is using its port right now, which is the first.
    pub fn playing(&self) -> bool {
        let doors = self.doors.lock().unwrap();
        let Some(game) = doors.first() else { return false };
        match &game.udp {
            Some(port) => port.table.lock().unwrap().by_addr.values().any(|(_, last)| last.elapsed() < QUIET),
            None => Arc::strong_count(&game.flows) > 2,
        }
    }

    /// Asks the host for something and waits for the answer.
    pub fn ask(&self, text: String) -> impl Future<Output = Result<String>> + Send + use<> {
        let conn = self.conn.borrow().clone();
        async move {
            let conn = conn.context(t!("There is no connection to your friend right now."))?;
            let exchange = async {
                let (mut send, mut recv) = conn.open_bi().await?;
                send.write_all(&REQUEST_PORT.to_be_bytes()).await?;
                write_msg(&mut send, &text).await?;
                send.finish()?;
                read_msg::<String>(&mut recv).await
            };
            match timeout(Duration::from_secs(10), exchange).await {
                Ok(Ok(answer)) => Ok(answer),
                _ => Err(anyhow!(t!("Your friend's PC didn't answer the request. It may have an older version."))),
            }
        }
    }

    /// Its ports are free by the time it returns: joining again right away gets the same ones.
    pub async fn leave(mut self) {
        self.endpoint.close().await;
        self.tasks.shutdown().await;
    }

    async fn open(&mut self, index: usize, shared: Port, wanted: u16, avoid: &[u16]) -> io::Result<(Door, u16)> {
        let flows = Arc::new(());
        match shared.proto {
            Proto::Tcp => {
                let listener = bind_tcp(wanted, avoid).await?;
                let local = listener.local_addr()?.port();
                let task = self.tasks.spawn(accept_tcp(listener, shared.number, self.conn.clone(), flows.clone()));
                Ok((Door { task, udp: None, flows }, local))
            }
            Proto::Udp => {
                let socket = bind_udp(wanted, avoid).await?;
                let local = socket.local_addr()?.port();
                let port = Arc::new(LocalUdp { socket, table: Mutex::default() });
                let task = self.tasks.spawn(read_udp(port.clone(), index as u8, self.conn.clone()));
                Ok((Door { task, udp: Some(port), flows }, local))
            }
        }
    }

    /// Releases a port of this PC that is needed for something else, without cutting the game. The
    /// first is the game's and is not released.
    pub fn release(&mut self, number: u16) -> bool {
        let Some(at) = (1..self.ports.len()).find(|i| self.ports[*i].local == number) else { return false };
        let door = &mut self.doors.lock().unwrap()[at];
        door.task.abort();
        door.udp = None;
        self.ports[at].local = 0;
        true
    }

    /// Reopens the ones that were released or did not find their number free. Says whether any
    /// changed.
    pub async fn reclaim(&mut self, avoid: &[u16]) -> bool {
        let mut any = false;
        for at in 1..self.ports.len() {
            let LocalPort { shared, local } = self.ports[at];
            let ready = match shared.proto {
                // A page opens on any.
                Proto::Tcp => local == 0,
                // The game looks for voice on that number and no other.
                Proto::Udp => {
                    local != shared.number
                        && wanted(at, shared) == shared.number
                        && !avoid.contains(&shared.number)
                        && port_is_free(shared)
                }
            };
            if ready && let Ok((door, local)) = self.open(at, shared, wanted(at, shared), avoid).await {
                std::mem::replace(&mut self.doors.lock().unwrap()[at], door).task.abort();
                self.ports[at].local = local;
                any = true;
            }
        }
        any
    }
}

/// This PC's identity. The host ties the invite to it.
pub fn load_or_create_key(path: &Path) -> Result<SecretKey> {
    match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw).with_context(|| t!("{path} is damaged", path = path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let key = SecretKey::generate();
            keep::save(path, &serde_json::to_vec(&key)?)?;
            Ok(key)
        }
        Err(e) => Err(e).with_context(|| t!("Couldn't read {path}", path = path.display())),
    }
}

/// `addr` is only needed without internet; otherwise, the code is enough. With `previous`, last
/// time's ports, the game address does not change. Those in `avoid` are not touched: they belong to
/// other programs that are off right now.
pub async fn join(
    code: &InviteCode,
    key: SecretKey,
    network: Network,
    addr: Option<EndpointAddr>,
    previous: &[LocalPort],
    avoid: &[u16],
) -> Result<Joined, JoinError> {
    let endpoint = net::bind(key, network).await.map_err(|e| JoinError::Later(e.to_string()))?;
    let target = addr.unwrap_or_else(|| EndpointAddr::new(code.host));
    let (conn, game, ports) = dial(&endpoint, &target, &code.token).await?;

    let (conn_tx, conn_rx) = watch::channel(Some(conn));
    let (status_tx, status) = watch::channel(Status::Online);
    let (news_tx, news) = watch::channel(None);
    let (doors, tasks) = (Arc::default(), JoinSet::new());
    let mut joined =
        Joined { game, ports: vec![], status, news, endpoint: endpoint.clone(), conn: conn_rx.clone(), doors, tasks };
    for (index, shared) in ports.iter().copied().take(MAX_PORTS).enumerate() {
        let before = previous.get(index).filter(|p| index == 0 && p.shared.proto == shared.proto);
        let wanted = before.map_or(wanted(index, shared), |p| p.local);
        let (door, local) = joined.open(index, shared, wanted, avoid).await.map_err(|e| JoinError::Other(e.into()))?;
        joined.doors.lock().unwrap().push(door);
        joined.ports.push(LocalPort { shared, local });
    }
    joined.tasks.spawn(listen_news(conn_rx, news_tx));
    let doors = joined.doors.clone();
    joined.tasks.spawn(supervise(endpoint, target, code.token, ports, doors, conn_tx, status_tx));
    Ok(joined)
}

/// Which number it is opened with on this PC. Zero is any that is free.
fn wanted(index: usize, shared: Port) -> u16 {
    match shared.proto {
        // It is a page, and it opens from a button: with its number it could take the place of
        // another program on this PC.
        Proto::Tcp if index > 0 => 0,
        // The game's is typed by hand, and voice is looked for by its number.
        _ if shared.number >= FIRST_PORT => shared.number,
        _ => 0,
    }
}

/// What the other PC answered. If it is not a sentence from this program, it is said that these are
/// their words: they could put anything.
pub fn answered(text: &str, ours: &[Refusal]) -> String {
    match ours.iter().find(|(sent, _)| *sent == text) {
        Some((_, told)) => tr(told).into(),
        None => t!("Your friend's PC answered: “{answer}”", answer = tidy(text, 200)),
    }
}

/// A text the other PC sends and that is going to be shown on this one: without line breaks or
/// invisible letters, which can turn around what is read.
pub fn tidy(text: &str, most: usize) -> String {
    let unseen = |c: char| {
        matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
            || ('\u{e0000}'..='\u{e007f}').contains(&c)
    };
    text.chars().filter(|c| !c.is_control() && !unseen(*c)).take(most).collect()
}

async fn dial(endpoint: &Endpoint, target: &EndpointAddr, token: &Token) -> Result<(Connection, String, Vec<Port>), JoinError> {
    let conn = timeout(Duration::from_secs(20), endpoint.connect(target.clone(), ALPN))
        .await
        .map_err(|_| JoinError::Unreachable)?
        .map_err(|_| JoinError::Unreachable)?;
    let greet = async {
        let (mut send, mut recv) = conn.open_bi().await?;
        send.write_all(token).await?;
        send.finish()?;
        read_msg::<Reply>(&mut recv).await
    };
    match timeout(Duration::from_secs(10), greet).await {
        Ok(Ok(Reply::Welcome { game, ports })) => Ok((conn, tidy(&game, 60), ports)),
        Ok(Ok(Reply::Denied { reason })) => {
            conn.close(0u32.into(), b"");
            let later = reason == REFUSALS[2].0;
            let reason = answered(&reason, &REFUSALS);
            Err(if later { JoinError::Later(reason) } else { JoinError::Denied(reason) })
        }
        Ok(Err(e)) => Err(JoinError::Other(e)),
        Err(_) => Err(JoinError::Unreachable),
    }
}

async fn listen_news(mut conn: watch::Receiver<Option<Connection>>, news: watch::Sender<Option<String>>) {
    loop {
        let now = conn.borrow_and_update().clone();
        match now {
            Some(now) => {
                if let Ok(mut recv) = now.accept_uni().await {
                    while let Ok(text) = read_msg::<String>(&mut recv).await {
                        news.send_replace(Some(text));
                        // Each one is shown in the window: the ones that come in droves wait on the
                        // sender's PC.
                        sleep(Duration::from_millis(200)).await;
                    }
                }
                // With the connection down, the last thing they said no longer holds.
                now.closed().await;
                news.send_replace(None);
            }
            None => {
                if conn.changed().await.is_err() {
                    return;
                }
                continue;
            }
        }
        if conn.changed().await.is_err() {
            return;
        }
    }
}

async fn supervise(
    endpoint: Endpoint,
    target: EndpointAddr,
    token: Token,
    ports: Vec<Port>,
    doors: Arc<Mutex<Vec<Door>>>,
    conn_tx: watch::Sender<Option<Connection>>,
    status: watch::Sender<Status>,
) {
    let mut wait = Duration::ZERO;
    loop {
        let Some(conn) = conn_tx.borrow().clone() else {
            return;
        };
        let since = Instant::now();
        deliver_udp(&conn, &doors).await;
        let why = conn.closed().await;
        conn_tx.send_replace(None);
        if let ConnectionError::ApplicationClosed(close) = &why {
            let code = u64::from(close.error_code);
            let reason = if code == u64::from(CLOSE_REVOKED) {
                Some(t!("The host took away your access."))
            } else if code == u64::from(CLOSE_REPLACED) {
                Some(t!("You joined with this invitation from another window."))
            } else {
                None
            };
            if let Some(reason) = reason {
                status.send_replace(Status::Ended(reason.into()));
                return;
            }
        }

        status.send_replace(Status::Reconnecting);
        if since.elapsed() > SETTLED {
            wait = Duration::ZERO;
        }
        loop {
            sleep(wait).await;
            wait = (wait * 2).clamp(Duration::from_secs(1), Duration::from_secs(15));
            match dial(&endpoint, &target, &token).await {
                Ok((_, _, now)) if now != ports => {
                    status.send_replace(Status::PortsChanged);
                    return;
                }
                Ok((conn, _, _)) => {
                    conn_tx.send_replace(Some(conn));
                    status.send_replace(Status::Online);
                    break;
                }
                Err(JoinError::Denied(reason)) => {
                    status.send_replace(Status::Ended(reason));
                    return;
                }
                Err(_) => {}
            }
        }
    }
}

/// The requested port, the following ones and, if none works, whatever the system says.
fn candidates(port: u16, avoid: &[u16]) -> impl Iterator<Item = u16> {
    (port..=port.saturating_add(20)).filter(|p| !avoid.contains(p)).chain([0])
}

async fn bind_tcp(port: u16, avoid: &[u16]) -> io::Result<TcpListener> {
    let mut last = None;
    for p in candidates(port, avoid).filter(|p| *p == 0 || !tcp_taken(*p)) {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, p)).await {
            Ok(listener) => return Ok(listener),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| io::ErrorKind::AddrInUse.into()))
}

async fn bind_udp(port: u16, avoid: &[u16]) -> io::Result<UdpSocket> {
    let mut last = None;
    for p in candidates(port, avoid).filter(|p| *p == 0 || !udp_taken(*p)) {
        match UdpSocket::bind((Ipv4Addr::LOCALHOST, p)).await {
            Ok(socket) => return Ok(socket),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| io::ErrorKind::AddrInUse.into()))
}

async fn accept_tcp(listener: TcpListener, shared: u16, conn: watch::Receiver<Option<Connection>>, flows: Arc<()>) {
    loop {
        let Ok((mut game, _)) = listener.accept().await else {
            sleep(Duration::from_millis(100)).await;
            continue;
        };
        let Some(conn) = conn.borrow().clone() else {
            continue; // No connection: it closes and the game shows its error.
        };
        let open = flows.clone();
        tokio::spawn(async move {
            let _open = open;
            game.set_nodelay(true)?;
            let (mut send, recv) = conn.open_bi().await?;
            send.write_all(&shared.to_be_bytes()).await?;
            tokio::io::copy_bidirectional(&mut game, &mut tokio::io::join(recv, send)).await?;
            anyhow::Ok(())
        });
    }
}

struct LocalUdp {
    socket: UdpSocket,
    table: Mutex<Table>,
}

/// Which program on this PC each session belongs to.
#[derive(Default)]
struct Table {
    by_addr: HashMap<SocketAddr, (u16, Instant)>,
    by_id: HashMap<u16, SocketAddr>,
    next: u16,
}

impl Table {
    fn session(&mut self, addr: SocketAddr) -> u16 {
        if let Some((id, last)) = self.by_addr.get_mut(&addr) {
            *last = Instant::now();
            return *id;
        }
        if self.by_addr.len() >= MAX_LOCAL_SESSIONS
            && let Some(oldest) = self.by_addr.iter().min_by_key(|(_, (_, t))| *t).map(|(a, _)| *a)
            && let Some((id, _)) = self.by_addr.remove(&oldest)
        {
            self.by_id.remove(&id);
        }
        while self.by_id.contains_key(&self.next) {
            self.next = self.next.wrapping_add(1);
        }
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        self.by_addr.insert(addr, (id, Instant::now()));
        self.by_id.insert(id, addr);
        id
    }
}

async fn read_udp(port: Arc<LocalUdp>, index: u8, conn: watch::Receiver<Option<Connection>>) {
    let next_id = AtomicU16::new(0);
    let mut buf = vec![0u8; 65_535];
    loop {
        match port.socket.recv_from(&mut buf).await {
            Ok((n, from)) => {
                let session = port.table.lock().unwrap().session(from);
                if let Some(conn) = conn.borrow().as_ref() {
                    send_packet(conn, index, session, next_id.fetch_add(1, Ordering::Relaxed), &buf[..n]);
                }
            }
            Err(e) if is_port_closed(&e) => continue,
            Err(_) => return,
        }
    }
}

async fn deliver_udp(conn: &Connection, doors: &Mutex<Vec<Door>>) {
    let mut packets = Reassembler::default();
    while let Ok(datagram) = conn.read_datagram().await {
        let Some((port, session, data)) = packets.push(datagram) else {
            continue;
        };
        let Some(port) = doors.lock().unwrap().get(usize::from(port)).and_then(|door| door.udp.clone()) else {
            continue;
        };
        let to = port.table.lock().unwrap().by_id.get(&session).copied();
        if let Some(to) = to {
            let _ = port.socket.send_to(&data, to).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_others_ports() {
        let list: Vec<u16> = candidates(25565, &[25565, 25567]).take(3).collect();
        assert_eq!(list, [25566, 25568, 25569]);
    }

    /// Whoever invites chooses the numbers, and need not be trustworthy.
    #[test]
    fn the_other_pc_does_not_choose_any_port_of_this_one() {
        let port = |s: &str| s.parse().unwrap();
        assert_eq!(wanted(0, port("tcp:25565")), 25565);
        assert_eq!(wanted(1, port("udp:24454")), 24454);
        assert_eq!(wanted(1, port("tcp:8100")), 0);
        for low in ["tcp:80", "udp:53"] {
            assert_eq!(wanted(0, port(low)), 0);
        }
        assert_eq!(tidy("You\n\u{1b}[2J cannot", 200), "You[2J cannot");
        assert_eq!(tidy(&"a".repeat(5000), 200).len(), 200);
    }

    use crate::host::{Host, Store};
    use tokio::io::AsyncReadExt;

    /// A friend with a modified program asks for a port that is not shared.
    #[tokio::test]
    async fn unshared_ports_cannot_be_reached() {
        let private = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let shared = Port { proto: Proto::Tcp, number: 25565 };
        let host = Host::start("Test", vec![shared], Store::in_memory(), Network::Local).await.unwrap();
        let code = host.invite("Ana").unwrap();

        let endpoint = net::bind(SecretKey::generate(), Network::Local).await.unwrap();
        let (conn, _, _) = dial(&endpoint, &host.addr(), &code.token).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let number = private.local_addr().unwrap().port();
        send.write_all(&number.to_be_bytes()).await.unwrap();

        let mut buf = [0u8; 1];
        assert!(recv.read_exact(&mut buf).await.is_err());
        assert!(timeout(Duration::from_millis(300), private.accept()).await.is_err());
    }

    #[test]
    fn old_sessions_make_room() {
        let mut table = Table::default();
        let addr = |p: u16| SocketAddr::from((Ipv4Addr::LOCALHOST, p));
        let first = table.session(addr(1000));
        assert_eq!(table.session(addr(1000)), first);
        for p in 2000..2500 {
            table.session(addr(p));
        }
        assert_eq!(table.by_addr.len(), MAX_LOCAL_SESSIONS);
        assert_eq!(table.by_id.len(), MAX_LOCAL_SESSIONS);
    }

    #[tokio::test]
    async fn the_key_is_kept() {
        let dir = std::env::temp_dir().join(format!("tunnel-key-{}", std::process::id()));
        let path = dir.join("friend.json");
        let key = load_or_create_key(&path).unwrap();
        assert_eq!(load_or_create_key(&path).unwrap().public(), key.public());
        std::fs::remove_dir_all(dir).unwrap();
        let _ = tokio::io::empty().read(&mut [0u8; 1]).await;
    }
}
