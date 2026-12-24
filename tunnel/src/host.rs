//! The host's side: it checks invites and carries each friend's traffic to the game server, which
//! runs on this same PC.

use crate::code::{InviteCode, Token};
use crate::keep;
use crate::net::{self, Link, Network};
use crate::wire::{
    CLOSE_HOST_OFF, CLOSE_NEW_PORTS, CLOSE_REPLACED, CLOSE_REVOKED, Port, Proto, REQUEST_PORT, Reassembler, Reply, read_msg,
    read_token, send_packet, write_msg,
};
use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use i18n::{mark, t};
use iroh::endpoint::{Connection, Incoming, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpSocket, UdpSocket};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::timeout;

const UDP_IDLE: Duration = Duration::from_secs(120);
const MAX_UDP_SESSIONS: usize = 64;
const HANDSHAKE: Duration = Duration::from_secs(10);
/// Visitors that can be there at once without having shown their invite.
const AT_THE_DOOR: usize = 64;
/// New connections per second from one friend, and how many in a row in one go. Each one uses a
/// port of this PC for a while.
const NEW_PER_SECOND: f32 = 20.0;
const NEW_AT_ONCE: f32 = 60.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Invite {
    name: String,
    token: Token,
    /// Last number of the local IP this friend reaches the server with.
    slot: u8,
    /// The first PC that uses the invite keeps it.
    device: Option<EndpointId>,
}

/// The host's identity and their invites. Contains keys: do not share.
#[derive(Serialize, Deserialize)]
pub struct Store {
    secret: SecretKey,
    invites: Vec<Invite>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Store {
    pub fn in_memory() -> Self {
        Store { secret: SecretKey::generate(), invites: vec![], path: None }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let mut store = match std::fs::read(path) {
            Ok(raw) => serde_json::from_slice(&raw).with_context(|| t!("{path} is damaged", path = path.display()))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Store::in_memory(),
            Err(e) => return Err(e).with_context(|| t!("Couldn't read {path}", path = path.display())),
        };
        store.path = Some(path.to_path_buf());
        // Only if it is new: what is already written is not touched without reason.
        if !path.exists() {
            store.save()?;
        }
        Ok(store)
    }

    fn save(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        keep::save(path, &serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    fn invite(&mut self, name: &str) -> Result<Invite> {
        if let Some(existing) = self.invites.iter().find(|i| i.name == name) {
            return Ok(existing.clone());
        }
        let slot = (1..=254u8)
            .find(|n| self.invites.iter().all(|i| i.slot != *n))
            .context(t!("There are already 254 invitations. Remove one."))?;
        let mut token = Token::default();
        getrandom::fill(&mut token).map_err(|e| anyhow!("no random numbers: {e}"))?;
        let invite = Invite { name: name.to_string(), token, slot, device: None };
        self.invites.push(invite.clone());
        if let Err(e) = self.save() {
            self.invites.pop();
            return Err(e);
        }
        Ok(invite)
    }

    fn authenticate(&mut self, token: &Token, device: EndpointId) -> Result<Invite, String> {
        // All the bytes are gone through so as not to give clues by timing.
        let same = |t: &Token| t.iter().zip(token).fold(0, |acc, (a, b)| acc | (a ^ b)) == 0;
        let Some(at) = self.invites.iter().position(|i| same(&i.token)) else {
            return Err(REFUSALS[0].0.into());
        };
        match self.invites[at].device {
            Some(known) if known == device => {}
            Some(_) => return Err(REFUSALS[1].0.into()),
            None => {
                self.invites[at].device = Some(device);
                if self.save().is_err() {
                    // Without saving, on restart it would be free for anyone.
                    self.invites[at].device = None;
                    return Err(REFUSALS[2].0.into());
                }
            }
        }
        Ok(self.invites[at].clone())
    }
}

/// What someone who cannot come in is answered: how it travels, and how it is told.
///
/// The first one never changes, not even to translate it. It is what every version
/// recognizes, and each PC tells it in its own language.
pub type Refusal = (&'static str, &'static str);

pub(crate) const REFUSALS: [Refusal; 3] = [
    ("Esta invitación no existe o la retiraron.", mark!("This invitation doesn't exist, or it was withdrawn.")),
    ("Esta invitación ya la usa otro PC. Pide una nueva.", mark!("Another PC already uses this invitation. Ask for a new one.")),
    (
        "El PC de tu amigo no pudo guardar tu acceso. Puede que no le quede sitio en el disco.",
        mark!("Your friend's PC couldn't save your access. It may be out of disk space."),
    ),
];

/// Something a friend asks for, for example turning on the server.
pub struct Request {
    pub friend: String,
    pub text: String,
    pub answer: oneshot::Sender<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Friend {
    pub name: String,
    /// The IP the game server sees this friend arrive from.
    pub ip: Ipv4Addr,
    /// Has already joined once with their invite.
    pub joined_before: bool,
    pub online: bool,
    pub link: Option<Link>,
}

/// Those who have not yet shown their invite, from longest waiting to shortest.
#[derive(Default)]
struct Door {
    last: u64,
    waiting: VecDeque<(u64, AbortHandle)>,
}

impl Door {
    /// The number of whoever arrives. If there is no room, the longest waiting one leaves: with the
    /// invite in hand it takes a moment.
    fn room(&mut self) -> u64 {
        if self.waiting.len() >= AT_THE_DOOR
            && let Some((_, oldest)) = self.waiting.pop_front()
        {
            oldest.abort();
        }
        self.last += 1;
        self.last
    }

    /// Returns `false` if they had already been kicked.
    fn leave(&mut self, visitor: u64) -> bool {
        let before = self.waiting.len();
        self.waiting.retain(|(one, _)| *one != visitor);
        self.waiting.len() < before
    }
}

struct Inner {
    endpoint: Endpoint,
    game: String,
    ports: Mutex<Vec<Port>>,
    store: Mutex<Store>,
    door: Mutex<Door>,
    live: Mutex<HashMap<String, Connection>>,
    /// The last thing each friend is told, by name.
    news: watch::Sender<HashMap<String, String>>,
    requests: mpsc::Sender<Request>,
    /// Whether what friends ask for reaches the ports.
    open: AtomicBool,
    check: Option<Check>,
}

/// Whether what answers on a TCP port right now is for friends. It may take a moment.
pub type Check = Arc<dyn Fn(Port) -> bool + Send + Sync>;

pub struct Host {
    inner: Arc<Inner>,
    accept: JoinHandle<()>,
    inbox: Option<mpsc::Receiver<Request>>,
}

impl Host {
    pub async fn start(game: &str, ports: Vec<Port>, store: Store, network: Network) -> Result<Host> {
        Host::start_checking(game, ports, store, network, None).await
    }

    /// Asks `check` each time a friend reaches a port. Another program could be on it.
    pub async fn start_checking(
        game: &str,
        ports: Vec<Port>,
        store: Store,
        network: Network,
        check: Option<Check>,
    ) -> Result<Host> {
        count(&ports)?;
        let endpoint = net::bind(store.secret.clone(), network).await?;
        let (requests, inbox) = mpsc::channel(32);
        let inner = Arc::new(Inner {
            endpoint,
            game: game.to_string(),
            ports: Mutex::new(ports),
            store: Mutex::new(store),
            door: Mutex::default(),
            live: Mutex::default(),
            news: watch::Sender::default(),
            requests,
            open: AtomicBool::new(true),
            check,
        });
        let accept = tokio::spawn({
            let inner = inner.clone();
            async move {
                while let Some(incoming) = inner.endpoint.accept().await {
                    // Closed until it is noted down: otherwise, it could leave first.
                    let mut door = inner.door.lock().unwrap();
                    let visitor = door.room();
                    let inner = inner.clone();
                    let visit = tokio::spawn(async move {
                        // A failure here belongs to a single visitor; the rest carry on.
                        let _ = inner.serve(incoming, visitor).await;
                        inner.door.lock().unwrap().leave(visitor);
                    });
                    door.waiting.push_back((visitor, visit.abort_handle()));
                }
            }
        });
        Ok(Host { inner, accept, inbox: Some(inbox) })
    }

    /// The friends' requests. It can only be taken once.
    pub fn take_requests(&mut self) -> Option<mpsc::Receiver<Request>> {
        self.inbox.take()
    }

    /// Tells each friend how the server is. `text` takes their name because not everyone has the
    /// same permissions. Whoever joins later receives it too.
    pub fn announce(&self, text: impl Fn(&str) -> String) {
        let news = {
            let store = self.inner.store.lock().unwrap();
            store.invites.iter().map(|i| (i.name.clone(), text(&i.name))).collect()
        };
        self.inner.news.send_if_modified(|old| {
            let changed = *old != news;
            *old = news;
            changed
        });
    }

    /// Waits until it can be located from the internet. `false` if it does not manage to.
    pub fn online(&self, limit: Duration) -> impl Future<Output = bool> + Send + use<> {
        let endpoint = self.inner.endpoint.clone();
        async move { timeout(limit, endpoint.online()).await.is_ok() }
    }

    pub fn addr(&self) -> EndpointAddr {
        self.inner.endpoint.addr()
    }

    /// Creates a friend's invite, or returns the one they already had.
    pub fn invite(&self, name: &str) -> Result<InviteCode> {
        let name = name.trim();
        if name.is_empty() {
            bail!("an invitation needs a name");
        }
        let invite = self.inner.store.lock().unwrap().invite(name)?;
        Ok(InviteCode { host: self.inner.endpoint.id(), token: invite.token })
    }

    /// Changes what is shared. If it is different, the friends who are inside rejoin by themselves
    /// with the new ports.
    pub fn set_ports(&self, ports: Vec<Port>) -> Result<()> {
        count(&ports)?;
        let old = std::mem::replace(&mut *self.inner.ports.lock().unwrap(), ports.clone());
        if old != ports {
            // Whoever joins from here on already gets the new ones.
            for conn in self.inner.live.lock().unwrap().values() {
                conn.close(CLOSE_NEW_PORTS.into(), b"");
            }
        }
        Ok(())
    }

    /// With the server off, there may be another program on its port that is not for friends. They
    /// stay connected, but nothing of theirs gets past here.
    pub fn set_open(&self, open: bool) {
        self.inner.open.store(open, Ordering::Relaxed);
    }

    /// Removes the access and cuts the connection if they were inside.
    pub fn revoke(&self, name: &str) -> Result<bool> {
        let mut store = self.inner.store.lock().unwrap();
        let before = store.invites.len();
        store.invites.retain(|i| i.name != name);
        let found = store.invites.len() != before;
        // It is cut before saving: if the disk fails, at least they are left out.
        if let Some(conn) = self.inner.live.lock().unwrap().remove(name) {
            conn.close(CLOSE_REVOKED.into(), b"");
        }
        store.save()?;
        Ok(found)
    }

    pub fn friends(&self) -> Vec<Friend> {
        let store = self.inner.store.lock().unwrap();
        let live = self.inner.live.lock().unwrap();
        store
            .invites
            .iter()
            .map(|i| Friend {
                name: i.name.clone(),
                ip: source_ip(i.slot),
                joined_before: i.device.is_some(),
                online: live.contains_key(&i.name),
                link: live.get(&i.name).and_then(net::link),
            })
            .collect()
    }

    pub async fn shutdown(self) {
        for (_, conn) in self.inner.live.lock().unwrap().drain() {
            conn.close(CLOSE_HOST_OFF.into(), b"");
        }
        self.inner.endpoint.close().await;
        self.accept.abort();
    }
}

impl Inner {
    async fn serve(&self, incoming: Incoming, visitor: u64) -> Result<()> {
        let greet = async {
            let conn = incoming.await?;
            let (send, mut recv) = conn.accept_bi().await?;
            let token = read_token(&mut recv).await?;
            anyhow::Ok((conn, send, token))
        };
        let (conn, mut send, token) = timeout(HANDSHAKE, greet).await??;

        let invite = {
            // Register and check under the same lock `revoke` uses: that way nobody slips in just
            // as their access is being removed.
            let mut store = self.store.lock().unwrap();
            let checked = store.authenticate(&token, conn.remote_id());
            if let Ok(invite) = &checked {
                if !self.door.lock().unwrap().leave(visitor) {
                    return Ok(());
                }
                let old = self.live.lock().unwrap().insert(invite.name.clone(), conn.clone());
                if let Some(old) = old {
                    old.close(CLOSE_REPLACED.into(), b"");
                }
            }
            checked
        };
        let invite = match invite {
            Ok(invite) => invite,
            Err(reason) => {
                write_msg(&mut send, &Reply::Denied { reason }).await?;
                let _ = send.finish();
                // Closing now would eat the reply: let the other side close.
                let _ = timeout(HANDSHAKE, conn.closed()).await;
                conn.close(CLOSE_REVOKED.into(), b"");
                return Ok(());
            }
        };

        let result = self.session(&conn, &invite, &mut send).await;

        let mut live = self.live.lock().unwrap();
        if live.get(&invite.name).is_some_and(|c| c.stable_id() == conn.stable_id()) {
            live.remove(&invite.name);
        }
        result
    }

    async fn session(&self, conn: &Connection, invite: &Invite, control: &mut SendStream) -> Result<()> {
        let ports = self.ports.lock().unwrap().clone();
        let welcome = Reply::Welcome { game: self.game.clone(), ports: ports.clone() };
        write_msg(control, &welcome).await?;
        control.finish()?;

        // In its own task: a friend with the old version never reads this and must not slow down
        // the game.
        let news = tokio::spawn(tell_news(conn.clone(), invite.name.clone(), self.news.subscribe()));
        let _stop_news = AbortOnDrop(news);

        let source = source_ip(invite.slot);
        let streams = async {
            let mut pace = Pace::new(Instant::now());
            loop {
                let (send, recv) = conn.accept_bi().await?;
                // While waiting no more are accepted, so the next ones queue on the PC of whoever
                // opens them.
                tokio::time::sleep(pace.wait(Instant::now())).await;
                let ports = if self.open.load(Ordering::Relaxed) { ports.clone() } else { vec![] };
                let ask = Ask { friend: invite.name.clone(), requests: self.requests.clone() };
                let check = self.check.clone();
                tokio::spawn(async move {
                    let _ = forward_tcp(&ports, check, source, ask, send, recv).await;
                });
            }
        };
        let packets = async {
            let mut packets = Reassembler::default();
            let mut udp = UdpSessions::new(conn.clone(), source);
            let mut sweep = tokio::time::interval(Duration::from_secs(30));
            loop {
                tokio::select! {
                    datagram = conn.read_datagram() => {
                        if let Some((port, session, data)) = packets.push(datagram?)
                            && let Some(Port { proto: Proto::Udp, number }) = ports.get(usize::from(port))
                            && self.open.load(Ordering::Relaxed)
                        {
                            // If the game is off, the packet is lost and that is that.
                            let _ = udp.deliver(port, *number, session, data).await;
                        }
                    }
                    _ = sweep.tick() => udp.drop_idle(),
                }
            }
        };
        tokio::select! {
            ended = streams => ended,
            ended = packets => ended,
        }
    }
}

/// Spreads new connections over time.
struct Pace {
    left: f32,
    last: Instant,
}

impl Pace {
    fn new(now: Instant) -> Self {
        Pace { left: NEW_AT_ONCE, last: now }
    }

    /// How long to wait before serving the next one.
    fn wait(&mut self, now: Instant) -> Duration {
        let since = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        self.left = (self.left + since * NEW_PER_SECOND).min(NEW_AT_ONCE) - 1.0;
        Duration::from_secs_f32((-self.left / NEW_PER_SECOND).max(0.0))
    }
}

fn count(ports: &[Port]) -> Result<()> {
    if ports.is_empty() || ports.len() > 32 {
        bail!("between 1 and 32 ports can be shared");
    }
    Ok(())
}

fn source_ip(slot: u8) -> Ipv4Addr {
    // On macOS only 127.0.0.1 exists; there they all share the IP.
    if cfg!(target_os = "macos") { Ipv4Addr::LOCALHOST } else { Ipv4Addr::new(127, 77, 0, slot) }
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn tell_news(conn: Connection, friend: String, mut news: watch::Receiver<HashMap<String, String>>) {
    let Ok(mut send) = conn.open_uni().await else {
        return;
    };
    let mut last = None;
    loop {
        let text = news.borrow_and_update().get(&friend).cloned();
        if text != last {
            if let Some(text) = &text
                && write_msg(&mut send, text).await.is_err()
            {
                return;
            }
            last = text;
        }
        if news.changed().await.is_err() {
            return;
        }
    }
}

struct Ask {
    friend: String,
    requests: mpsc::Sender<Request>,
}

impl Ask {
    async fn serve(self, send: &mut SendStream, recv: &mut RecvStream) -> Result<()> {
        let text = timeout(HANDSHAKE, read_msg::<String>(recv)).await??;
        let (answer, reply) = oneshot::channel();
        self.requests.try_send(Request { friend: self.friend, text, answer })?;
        write_msg(send, &reply.await?).await?;
        send.finish()?;
        Ok(())
    }
}

/// Opens a socket that goes out from this friend's local IP. If that cannot be done, it is not
/// opened: from 127.0.0.1 the server would take them for whoever is using this PC.
fn tcp_from(source: Ipv4Addr) -> io::Result<TcpSocket> {
    let socket = TcpSocket::new_v4()?;
    socket.bind((source, 0).into())?;
    Ok(socket)
}

async fn forward_tcp(
    ports: &[Port],
    check: Option<Check>,
    source: Ipv4Addr,
    ask: Ask,
    mut send: SendStream,
    mut recv: RecvStream,
) -> Result<()> {
    let mut number = [0u8; 2];
    timeout(HANDSHAKE, recv.read_exact(&mut number)).await??;
    let port = Port { proto: Proto::Tcp, number: u16::from_be_bytes(number) };
    if port.number == REQUEST_PORT {
        return ask.serve(&mut send, &mut recv).await;
    }
    // Without this check a friend could reach anything on the PC.
    if !ports.contains(&port) {
        let _ = send.reset(CLOSE_HOST_OFF.into());
        bail!("that port is not shared");
    }
    let target = (Ipv4Addr::LOCALHOST, port.number).into();
    let mut game = match timeout(HANDSHAKE, tcp_from(source)?.connect(target)).await {
        Ok(Ok(stream)) => stream,
        _ => {
            let _ = send.reset(CLOSE_HOST_OFF.into());
            bail!("the game server does not answer");
        }
    };
    // Already connected and with nothing sent: before, whoever was there could change in between.
    if let Some(check) = check
        && !tokio::task::spawn_blocking(move || check(port)).await?
    {
        let _ = send.reset(CLOSE_HOST_OFF.into());
        bail!("what is on that port is not for friends");
    }
    game.set_nodelay(true)?;
    tokio::io::copy_bidirectional(&mut game, &mut tokio::io::join(recv, send)).await?;
    Ok(())
}

struct UdpSession {
    socket: Arc<UdpSocket>,
    last: Arc<Mutex<Instant>>,
    replies: JoinHandle<()>,
}

impl Drop for UdpSession {
    fn drop(&mut self) {
        self.replies.abort();
    }
}

struct UdpSessions {
    conn: Connection,
    source: Ipv4Addr,
    open: HashMap<(u8, u16), UdpSession>,
    next_id: Arc<AtomicU16>,
}

impl UdpSessions {
    fn new(conn: Connection, source: Ipv4Addr) -> Self {
        UdpSessions { conn, source, open: HashMap::new(), next_id: Arc::default() }
    }

    async fn deliver(&mut self, port: u8, number: u16, session: u16, data: Bytes) -> io::Result<()> {
        let key = (port, session);
        if !self.open.contains_key(&key) {
            if self.open.len() >= MAX_UDP_SESSIONS {
                let oldest = self.open.iter().min_by_key(|(_, s)| *s.last.lock().unwrap()).map(|(k, _)| *k);
                if let Some(oldest) = oldest {
                    self.open.remove(&oldest);
                }
            }
            let created = self.create(port, number, session).await?;
            self.open.insert(key, created);
        }
        let entry = &self.open[&key];
        *entry.last.lock().unwrap() = Instant::now();
        entry.socket.send(&data).await?;
        Ok(())
    }

    async fn create(&self, port: u8, number: u16, session: u16) -> io::Result<UdpSession> {
        let socket = Arc::new(UdpSocket::bind((self.source, 0)).await?);
        socket.connect((Ipv4Addr::LOCALHOST, number)).await?;
        let last = Arc::new(Mutex::new(Instant::now()));
        let replies = tokio::spawn({
            let (socket, last) = (socket.clone(), last.clone());
            let (conn, next_id) = (self.conn.clone(), self.next_id.clone());
            async move {
                let mut buf = vec![0u8; 65_535];
                loop {
                    match socket.recv(&mut buf).await {
                        Ok(n) => {
                            *last.lock().unwrap() = Instant::now();
                            let id = next_id.fetch_add(1, Ordering::Relaxed);
                            send_packet(&conn, port, session, id, &buf[..n]);
                        }
                        // This is how Windows reports that the port was closed.
                        Err(e) if is_port_closed(&e) => continue,
                        Err(_) => return,
                    }
                }
            }
        });
        Ok(UdpSession { socket, last, replies })
    }

    fn drop_idle(&mut self) {
        self.open.retain(|_, s| s.last.lock().unwrap().elapsed() < UDP_IDLE);
    }
}

pub(crate) fn is_port_closed(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Otherwise, the server would see them arrive like whoever is using this PC.
    #[test]
    fn without_their_address_a_friend_does_not_get_in() {
        // It is one of those reserved for examples: no PC has it.
        assert!(tcp_from(Ipv4Addr::new(192, 0, 2, 7)).is_err());
        assert!(tcp_from(source_ip(7)).is_ok());
    }

    #[tokio::test]
    async fn whoever_stays_at_the_door_does_not_block_the_others() {
        let ports = vec![Port { proto: Proto::Tcp, number: 9 }];
        let host = Host::start("Test", ports, Store::in_memory(), Network::Local).await.unwrap();
        let crowd = net::bind(SecretKey::generate(), Network::Local).await.unwrap();
        // They arrive, and say nothing.
        let mut waiting = vec![];
        for _ in 0..AT_THE_DOOR {
            waiting.push(crowd.connect(host.addr(), crate::wire::ALPN).await.unwrap());
        }
        let code = host.invite("Ana").unwrap();
        let ana = crate::join(&code, SecretKey::generate(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap();
        // Once inside, they are no longer among those waiting.
        for _ in 0..AT_THE_DOOR + 5 {
            waiting.push(crowd.connect(host.addr(), crate::wire::ALPN).await.unwrap());
        }
        assert!(host.friends()[0].online);
        assert_eq!(*ana.status.borrow(), crate::Status::Online);
        let door = host.inner.door.lock().unwrap().waiting.len();
        assert!((1..=AT_THE_DOOR).contains(&door), "{door}");
        ana.leave().await;
        host.shutdown().await;
    }

    /// Empties the place on disk of whoever saves there, or gets in its way.
    fn block(file: &Path, blocked: bool) {
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_dir_all(file);
        if blocked {
            std::fs::create_dir_all(file.join("nuisance")).unwrap();
        }
    }

    #[tokio::test]
    async fn if_it_could_not_be_saved_it_tries_again_later() {
        let dir = std::env::temp_dir().join(format!("tunnel-late-{}", std::process::id()));
        let (ports, store) = (vec![Port { proto: Proto::Tcp, number: 9 }], Store::open(&dir.join("amigos.json")).unwrap());
        let host = Host::start("Test", ports, store, Network::Local).await.unwrap();
        let (code, key) = (host.invite("Ana").unwrap(), SecretKey::generate());
        let enter = async || crate::join(&code, key.clone(), Network::Local, Some(host.addr()), &[], &[]).await;
        block(&dir.join("amigos.json"), true);
        let later = enter().await.err().map(|e| (matches!(e, crate::JoinError::Later(_)), e.to_string()));
        assert_eq!(later, Some((true, REFUSALS[2].1.into())));
        block(&dir.join("amigos.json"), false);
        enter().await.unwrap().leave().await;
        host.shutdown().await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn many_connections_at_once_queue_up() {
        let start = Instant::now();
        let mut pace = Pace::new(start);
        let waits: Vec<Duration> = (0..100).map(|_| pace.wait(start)).collect();
        assert!(waits[..60].iter().all(Duration::is_zero));
        assert_eq!(waits[99].as_millis(), 2000);
        // After a while there is room again for as many more.
        assert!(pace.wait(start + Duration::from_secs(60)).is_zero());
    }

    /// With the disk full, the invite still has to belong to whoever saves it.
    #[test]
    fn if_it_cannot_be_saved_nobody_keeps_the_invite() {
        let dir = std::env::temp_dir().join(format!("tunnel-full-{}", std::process::id()));
        let mut store = Store::open(&dir.join("amigos.json")).unwrap();
        let invite = store.invite("Ana").unwrap();
        // There is a folder where the file would go: saving always fails.
        std::fs::remove_file(dir.join("amigos.json")).unwrap();
        std::fs::create_dir_all(dir.join("amigos.json").join("nuisance")).unwrap();
        let device = SecretKey::generate().public();
        assert!(store.authenticate(&invite.token, device).is_err());
        assert!(store.invites[0].device.is_none());
        assert!(store.invite("Luis").is_err());
        assert_eq!(store.invites.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The next day everything about who gets in comes back from the file.
    #[test]
    fn an_invite_is_still_for_one_pc_after_reopening() {
        let dir = std::env::temp_dir().join(format!("tunnel-again-{}", std::process::id()));
        let again = || Store::open(&dir.join("amigos.json")).unwrap();
        let (hers, other) = (SecretKey::generate().public(), SecretKey::generate().public());
        let enter = |store: &mut Store, token, device| store.authenticate(token, device).map(|invite| invite.name);
        let mut store = again();
        let host = store.secret.public();
        let [ana, luis] = ["Ana", "Luis"].map(|name| store.invite(name).unwrap().token);
        assert_eq!(enter(&mut store, &ana, hers), Ok("Ana".into()));

        let mut store = again();
        assert_eq!(store.secret.public(), host, "the codes already handed out look for this one");
        assert_eq!(enter(&mut store, &ana, other), Err(REFUSALS[1].0.into()));
        assert_eq!(enter(&mut store, &ana, hers), Ok("Ana".into()));
        assert_eq!(enter(&mut store, &luis, other), Ok("Luis".into()), "nobody had used it");

        store.invites.retain(|invite| invite.name != "Ana");
        store.save().unwrap();
        let mut store = again();
        assert_eq!(enter(&mut store, &ana, hers), Err(REFUSALS[0].0.into()), "it does not come back to life");
        assert_eq!(enter(&mut store, &luis, hers), Err(REFUSALS[1].0.into()));
        assert_eq!(enter(&mut store, &luis, other), Ok("Luis".into()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// As 0.3.9 wrote it. The library of the keys decides their shape: if it changed, no code
    /// handed out before would work.
    #[test]
    fn the_file_of_an_earlier_version_is_understood() {
        let dir = std::env::temp_dir().join(format!("tunnel-before-{}", std::process::id()));
        let (secret, ana, luis) = ([7u8; 32], [1u8; 16], [2u8; 16]);
        let known = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
        let written = format!(
            r#"{{ "secret": {secret:?}, "invites": [
                {{ "name": "Ana", "token": {ana:?}, "slot": 1, "device": "{known}" }},
                {{ "name": "Luis", "token": {luis:?}, "slot": 3, "device": null }}
            ] }}"#
        );
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("amigos.json"), written).unwrap();
        let mut store = Store::open(&dir.join("amigos.json")).unwrap();
        assert_eq!(store.secret.public().to_string(), known);
        let (hers, other) = (SecretKey::from_bytes(&secret).public(), SecretKey::generate().public());
        assert_eq!(store.authenticate(&ana, other).err(), Some(REFUSALS[1].0.into()));
        assert_eq!(store.authenticate(&ana, hers).unwrap().slot, 1);
        assert_eq!(store.authenticate(&luis, other).unwrap().slot, 3, "it was still free");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
