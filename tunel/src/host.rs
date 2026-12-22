//! El lado del anfitrión: comprueba invitaciones y lleva el tráfico de cada
//! amigo hasta el servidor del juego, que corre en este mismo PC.

use crate::code::{InviteCode, Token};
use crate::keep;
use crate::net::{self, Link, Network};
use crate::wire::{
    CLOSE_HOST_OFF, CLOSE_NEW_PORTS, CLOSE_REPLACED, CLOSE_REVOKED, Port, Proto, REQUEST_PORT, Reassembler, Reply, read_msg,
    read_token, send_packet, write_msg,
};
use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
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
/// Visitas que pueden estar a la vez sin haber enseñado su invitación.
const AT_THE_DOOR: usize = 64;
/// Conexiones nuevas por segundo de un amigo, y cuántas seguidas de golpe. Cada
/// una gasta un puerto de este PC durante un rato.
const NEW_PER_SECOND: f32 = 20.0;
const NEW_AT_ONCE: f32 = 60.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Invite {
    name: String,
    token: Token,
    /// Último número de la IP local con la que este amigo llega al servidor.
    slot: u8,
    /// El primer PC que usa la invitación se la queda.
    device: Option<EndpointId>,
}

/// Identidad del anfitrión y sus invitaciones. Contiene claves: no compartir.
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
            Ok(raw) => serde_json::from_slice(&raw).with_context(|| format!("{} está dañado", path.display()))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Store::in_memory(),
            Err(e) => return Err(e).with_context(|| format!("No se pudo leer {}", path.display())),
        };
        store.path = Some(path.to_path_buf());
        // Solo si es nuevo: lo que ya está escrito no se toca sin motivo.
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
        let slot =
            (1..=254u8).find(|n| self.invites.iter().all(|i| i.slot != *n)).context("Ya hay 254 invitaciones. Quita alguna.")?;
        let mut token = Token::default();
        getrandom::fill(&mut token).map_err(|e| anyhow!("sin números aleatorios: {e}"))?;
        let invite = Invite { name: name.to_string(), token, slot, device: None };
        self.invites.push(invite.clone());
        if let Err(e) = self.save() {
            self.invites.pop();
            return Err(e);
        }
        Ok(invite)
    }

    fn authenticate(&mut self, token: &Token, device: EndpointId) -> Result<Invite, String> {
        // Se recorren todos los bytes para no dar pistas por el tiempo.
        let same = |t: &Token| t.iter().zip(token).fold(0, |acc, (a, b)| acc | (a ^ b)) == 0;
        let Some(at) = self.invites.iter().position(|i| same(&i.token)) else {
            return Err(REFUSALS[0].into());
        };
        match self.invites[at].device {
            Some(known) if known == device => {}
            Some(_) => return Err(REFUSALS[1].into()),
            None => {
                self.invites[at].device = Some(device);
                if self.save().is_err() {
                    // Sin guardar, al reiniciar quedaría libre para cualquiera.
                    self.invites[at].device = None;
                    return Err(REFUSALS[2].into());
                }
            }
        }
        Ok(self.invites[at].clone())
    }
}

/// Lo que se le contesta a quien no puede entrar.
pub(crate) const REFUSALS: [&str; 3] = [
    "Esta invitación no existe o la retiraron.",
    "Esta invitación ya la usa otro PC. Pide una nueva.",
    "El PC de tu amigo no pudo guardar tu acceso. Puede que no le quede sitio en el disco.",
];

/// Algo que pide un amigo, por ejemplo encender el servidor.
pub struct Request {
    pub friend: String,
    pub text: String,
    pub answer: oneshot::Sender<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Friend {
    pub name: String,
    /// La IP con la que el servidor del juego ve llegar a este amigo.
    pub ip: Ipv4Addr,
    /// Ya entró alguna vez con su invitación.
    pub joined_before: bool,
    pub online: bool,
    pub link: Option<Link>,
}

/// Quienes todavía no enseñaron su invitación, del que más lleva al que menos.
#[derive(Default)]
struct Door {
    last: u64,
    waiting: VecDeque<(u64, AbortHandle)>,
}

impl Door {
    /// El número de quien llega. Si no cabe, se va quien más lleva esperando: con la
    /// invitación en la mano se tarda un momento.
    fn room(&mut self) -> u64 {
        if self.waiting.len() >= AT_THE_DOOR
            && let Some((_, oldest)) = self.waiting.pop_front()
        {
            oldest.abort();
        }
        self.last += 1;
        self.last
    }

    /// Da `false` si ya se le había echado.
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
    /// Lo último que se le cuenta a cada amigo, por nombre.
    news: watch::Sender<HashMap<String, String>>,
    requests: mpsc::Sender<Request>,
    /// Si lo que piden los amigos llega a los puertos.
    open: AtomicBool,
}

pub struct Host {
    inner: Arc<Inner>,
    accept: JoinHandle<()>,
    inbox: Option<mpsc::Receiver<Request>>,
}

impl Host {
    pub async fn start(game: &str, ports: Vec<Port>, store: Store, network: Network) -> Result<Host> {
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
        });
        let accept = tokio::spawn({
            let inner = inner.clone();
            async move {
                while let Some(incoming) = inner.endpoint.accept().await {
                    // Cerrada hasta apuntarlo: si no, podría irse antes.
                    let mut door = inner.door.lock().unwrap();
                    let visitor = door.room();
                    let inner = inner.clone();
                    let visit = tokio::spawn(async move {
                        // Un fallo aquí es de un solo visitante; el resto sigue.
                        let _ = inner.serve(incoming, visitor).await;
                        inner.door.lock().unwrap().leave(visitor);
                    });
                    door.waiting.push_back((visitor, visit.abort_handle()));
                }
            }
        });
        Ok(Host { inner, accept, inbox: Some(inbox) })
    }

    /// Los pedidos de los amigos. Solo se puede recoger una vez.
    pub fn take_requests(&mut self) -> Option<mpsc::Receiver<Request>> {
        self.inbox.take()
    }

    /// Le cuenta a cada amigo cómo está el servidor. `text` recibe su nombre
    /// porque no todos tienen los mismos permisos. Quien entre después también
    /// lo recibe.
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

    /// Espera a estar localizable desde internet. `false` si no lo logra.
    pub fn online(&self, limit: Duration) -> impl Future<Output = bool> + Send + use<> {
        let endpoint = self.inner.endpoint.clone();
        async move { timeout(limit, endpoint.online()).await.is_ok() }
    }

    pub fn addr(&self) -> EndpointAddr {
        self.inner.endpoint.addr()
    }

    /// Crea la invitación de un amigo, o devuelve la que ya tenía.
    pub fn invite(&self, name: &str) -> Result<InviteCode> {
        let name = name.trim();
        if name.is_empty() {
            bail!("La invitación necesita un nombre");
        }
        let invite = self.inner.store.lock().unwrap().invite(name)?;
        Ok(InviteCode { host: self.inner.endpoint.id(), token: invite.token })
    }

    /// Cambia lo que se comparte. Si es distinto, los amigos que estén dentro
    /// vuelven a entrar solos con los puertos nuevos.
    pub fn set_ports(&self, ports: Vec<Port>) -> Result<()> {
        count(&ports)?;
        let old = std::mem::replace(&mut *self.inner.ports.lock().unwrap(), ports.clone());
        if old != ports {
            // Quien entre desde aquí ya recibe los nuevos.
            for conn in self.inner.live.lock().unwrap().values() {
                conn.close(CLOSE_NEW_PORTS.into(), b"");
            }
        }
        Ok(())
    }

    /// Con el servidor apagado, en su puerto puede haber otro programa que no es
    /// para los amigos. Siguen conectados, pero nada de lo suyo pasa de aquí.
    pub fn set_open(&self, open: bool) {
        self.inner.open.store(open, Ordering::Relaxed);
    }

    /// Retira el acceso y corta la conexión si estaba dentro.
    pub fn revoke(&self, name: &str) -> Result<bool> {
        let mut store = self.inner.store.lock().unwrap();
        let before = store.invites.len();
        store.invites.retain(|i| i.name != name);
        let found = store.invites.len() != before;
        // Se corta antes de guardar: si el disco falla, al menos queda fuera.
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
            // Registrar y comprobar bajo el mismo cerrojo que usa `revoke`:
            // así no se cuela nadie justo mientras le quitan el acceso.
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
                // Cerrar ya se comería la respuesta: que cierre el otro lado.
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

        // En su propia tarea: un amigo con la versión vieja nunca lee esto y
        // no debe frenar el juego.
        let news = tokio::spawn(tell_news(conn.clone(), invite.name.clone(), self.news.subscribe()));
        let _stop_news = AbortOnDrop(news);

        let source = source_ip(invite.slot);
        let streams = async {
            let mut pace = Pace::new(Instant::now());
            loop {
                let (send, recv) = conn.accept_bi().await?;
                // Mientras se espera no se aceptan más, así que las siguientes hacen
                // cola en el PC de quien las abre.
                tokio::time::sleep(pace.wait(Instant::now())).await;
                let ports = if self.open.load(Ordering::Relaxed) { ports.clone() } else { vec![] };
                let ask = Ask { friend: invite.name.clone(), requests: self.requests.clone() };
                tokio::spawn(async move {
                    let _ = forward_tcp(&ports, source, ask, send, recv).await;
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
                            // Si el juego está apagado, el paquete se pierde y ya.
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

/// Reparte las conexiones nuevas en el tiempo.
struct Pace {
    left: f32,
    last: Instant,
}

impl Pace {
    fn new(now: Instant) -> Self {
        Pace { left: NEW_AT_ONCE, last: now }
    }

    /// Cuánto hay que esperar antes de atender la siguiente.
    fn wait(&mut self, now: Instant) -> Duration {
        let since = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        self.left = (self.left + since * NEW_PER_SECOND).min(NEW_AT_ONCE) - 1.0;
        Duration::from_secs_f32((-self.left / NEW_PER_SECOND).max(0.0))
    }
}

fn count(ports: &[Port]) -> Result<()> {
    if ports.is_empty() || ports.len() > 32 {
        bail!("Hay que compartir entre 1 y 32 puertos");
    }
    Ok(())
}

fn source_ip(slot: u8) -> Ipv4Addr {
    // En macOS solo existe 127.0.0.1; ahí todos comparten IP.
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

/// Abre un zócalo que sale desde la IP local de este amigo. Si no se puede, no se
/// abre: desde 127.0.0.1 el servidor lo tomaría por quien usa este PC.
fn tcp_from(source: Ipv4Addr) -> io::Result<TcpSocket> {
    let socket = TcpSocket::new_v4()?;
    socket.bind((source, 0).into())?;
    Ok(socket)
}

async fn forward_tcp(ports: &[Port], source: Ipv4Addr, ask: Ask, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
    let mut number = [0u8; 2];
    timeout(HANDSHAKE, recv.read_exact(&mut number)).await??;
    let port = Port { proto: Proto::Tcp, number: u16::from_be_bytes(number) };
    if port.number == REQUEST_PORT {
        return ask.serve(&mut send, &mut recv).await;
    }
    // Sin esta comprobación un amigo podría llegar a cualquier cosa del PC.
    if !ports.contains(&port) {
        let _ = send.reset(CLOSE_HOST_OFF.into());
        bail!("puerto no compartido");
    }
    let target = (Ipv4Addr::LOCALHOST, port.number).into();
    let mut game = match timeout(HANDSHAKE, tcp_from(source)?.connect(target)).await {
        Ok(Ok(stream)) => stream,
        _ => {
            let _ = send.reset(CLOSE_HOST_OFF.into());
            bail!("el servidor del juego no responde");
        }
    };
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
                        // Windows avisa así de que el puerto estaba cerrado.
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

    /// Si no, el servidor lo vería llegar como a quien usa este PC.
    #[test]
    fn sin_su_direccion_un_amigo_no_entra() {
        // Es de las que se reservan para los ejemplos: ningún PC la tiene.
        assert!(tcp_from(Ipv4Addr::new(192, 0, 2, 7)).is_err());
        assert!(tcp_from(source_ip(7)).is_ok());
    }

    #[tokio::test]
    async fn quien_se_queda_en_la_puerta_no_tapa_a_los_demas() {
        let ports = vec![Port { proto: Proto::Tcp, number: 9 }];
        let host = Host::start("Prueba", ports, Store::in_memory(), Network::Local).await.unwrap();
        let crowd = net::bind(SecretKey::generate(), Network::Local).await.unwrap();
        // Llegan, y no dicen nada.
        let mut waiting = vec![];
        for _ in 0..AT_THE_DOOR {
            waiting.push(crowd.connect(host.addr(), crate::wire::ALPN).await.unwrap());
        }
        let code = host.invite("Ana").unwrap();
        let ana = crate::join(&code, SecretKey::generate(), Network::Local, Some(host.addr()), &[], &[]).await.unwrap();
        // Una vez dentro, ya no es de quienes esperan.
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

    /// Vacía el sitio en el disco de quien guarda ahí, o lo estorba.
    fn block(file: &Path, blocked: bool) {
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_dir_all(file);
        if blocked {
            std::fs::create_dir_all(file.join("estorbo")).unwrap();
        }
    }

    #[tokio::test]
    async fn si_no_se_pudo_guardar_se_prueba_mas_tarde() {
        let dir = std::env::temp_dir().join(format!("tunel-tarde-{}", std::process::id()));
        let (ports, store) = (vec![Port { proto: Proto::Tcp, number: 9 }], Store::open(&dir.join("amigos.json")).unwrap());
        let host = Host::start("Prueba", ports, store, Network::Local).await.unwrap();
        let (code, key) = (host.invite("Ana").unwrap(), SecretKey::generate());
        let enter = async || crate::join(&code, key.clone(), Network::Local, Some(host.addr()), &[], &[]).await;
        block(&dir.join("amigos.json"), true);
        let later = enter().await.err().map(|e| (matches!(e, crate::JoinError::Later(_)), e.to_string()));
        assert_eq!(later, Some((true, REFUSALS[2].into())));
        block(&dir.join("amigos.json"), false);
        enter().await.unwrap().leave().await;
        host.shutdown().await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn muchas_conexiones_de_golpe_hacen_cola() {
        let start = Instant::now();
        let mut pace = Pace::new(start);
        let waits: Vec<Duration> = (0..100).map(|_| pace.wait(start)).collect();
        assert!(waits[..60].iter().all(Duration::is_zero));
        assert_eq!(waits[99].as_millis(), 2000);
        // Al rato vuelve a haber sitio para otras tantas.
        assert!(pace.wait(start + Duration::from_secs(60)).is_zero());
    }

    /// Con el disco lleno, la invitación tiene que seguir siendo de quien la guarde.
    #[test]
    fn si_no_se_puede_guardar_nadie_se_queda_la_invitacion() {
        let dir = std::env::temp_dir().join(format!("tunel-lleno-{}", std::process::id()));
        let mut store = Store::open(&dir.join("amigos.json")).unwrap();
        let invite = store.invite("Ana").unwrap();
        // Donde iría el archivo hay una carpeta: guardar falla siempre.
        std::fs::remove_file(dir.join("amigos.json")).unwrap();
        std::fs::create_dir_all(dir.join("amigos.json").join("estorbo")).unwrap();
        let device = SecretKey::generate().public();
        assert!(store.authenticate(&invite.token, device).is_err());
        assert!(store.invites[0].device.is_none());
        assert!(store.invite("Luis").is_err());
        assert_eq!(store.invites.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
