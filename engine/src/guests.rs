//! Los servidores de los amigos: recuerda los códigos y mantiene la conexión.

use crate::art::Flame;
use crate::engine::{Engine, address};
use crate::files;
use crate::kit::Kit;
use crate::land::Land;
use crate::play::{self, Played};
use crate::profile::Kind;
use crate::providers::Provider;
use crate::server::{Phase, Server, Side, State};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::sleep;
use tunnel::{EndpointAddr, InviteCode, JoinError, Joined, Link, LocalPort, SecretKey, Status, join, tidy};

const GUESTS: &str = "conexiones.json";

/// Lo que ya había sigue en su sitio: guardar ahora lo borraría.
const KEPT: &str = "No se pudo abrir la lista de los servidores de tus amigos, quizá porque la usa otro programa. Cierra bonfire y ábrelo otra vez.";

/// Lo que se le contesta a quien pide encender un servidor y no puede.
pub(crate) const REFUSALS: [&str; 2] =
    ["Tu amigo tiene otra versión de bonfire y no entiende ese pedido.", "Tu amigo no te dio permiso para encenderlo."];

/// Lo que el anfitrión le cuenta a cada amigo.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct News {
    pub name: String,
    pub flame: String,
    /// Dónde acampa. Vacío si el anfitrión usa una versión que no lo cuenta.
    #[serde(default)]
    pub land: String,
    pub game: String,
    pub kind: String,
    pub version: String,
    pub state: HostState,
    pub players: Vec<String>,
    /// Este amigo puede encenderlo.
    pub can_start: bool,
    /// Mods que también tiene que instalar.
    pub mods: Vec<String>,
    /// Una huella corta de cada uno, para saber si un Minecraft de aquí los lleva.
    #[serde(default)]
    pub marks: Vec<String>,
    /// Cuántos mods lleva el servidor en total.
    #[serde(default)]
    pub count: usize,
    /// El modpack que tiene que instalar.
    #[serde(default)]
    pub pack: Option<PackNews>,
    /// Lo que va por los puertos que siguen al del juego, en su orden.
    #[serde(default)]
    pub sides: Vec<Side>,
    /// Con qué armar el mismo Minecraft en el PC del amigo.
    #[serde(default)]
    pub kit: Option<Kit>,
}

/// Algo del servidor que no es el juego y que también llega por el túnel.
#[derive(Clone, PartialEq, Debug)]
pub struct SideView {
    pub name: String,
    /// Se mira en el navegador; lo demás lo busca el propio juego.
    pub web: bool,
    /// La dirección para el navegador, mientras esté abierta.
    pub page: Option<String>,
    /// Otro servidor o programa de este PC ocupa el puerto que necesita.
    pub blocked: bool,
}

impl SideView {
    /// `wanted` es el puerto que tiene en el servidor, `here` el de este PC y
    /// `home` el nombre con el que se abre su página.
    pub(crate) fn new(side: &Side, wanted: u16, here: u16, home: &str) -> SideView {
        SideView {
            name: side.name.clone(),
            web: side.page,
            page: (side.page && here != 0).then(|| format!("http://{home}:{here}")),
            // El juego lo busca con un número fijo; el navegador va a cualquiera.
            blocked: here == 0 || !side.page && here != wanted,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct PackNews {
    pub provider: String,
    pub slug: String,
    pub title: String,
    pub version: String,
}

impl PackNews {
    /// La página del modpack. Se arma aquí con sus partes, para que nadie pueda
    /// mandarle a un amigo un enlace a otro sitio.
    pub fn page(&self) -> Option<String> {
        let plain = !self.slug.is_empty() && self.slug.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
        let site = Provider::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(&self.provider)).filter(|_| plain)?;
        site.pack_page(&self.slug)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostState {
    Off,
    Starting,
    On,
    Stopping,
}

impl News {
    /// Los mods que caben en un mensaje, incluso con nombres largos.
    const MODS: usize = 300;

    pub(crate) fn of(kind: Option<&Kind>, state: &State, friend: &str) -> News {
        let record = &state.record;
        let news = News {
            name: record.name.clone(),
            flame: record.flame.id().into(),
            land: record.land.id().into(),
            game: record.game.clone(),
            kind: record.kind.clone(),
            version: record.version.clone(),
            state: match state.phase {
                Phase::On => HostState::On,
                Phase::Starting(_) => HostState::Starting,
                Phase::Stopping | Phase::Orphan => HostState::Stopping,
                _ => HostState::Off,
            },
            players: state.players.iter().map(|p| p.name.clone()).collect(),
            can_start: record.friends.get(friend).is_some_and(|a| a.can_start),
            mods: state.addons.iter().filter(|a| a.for_friends()).map(|a| a.title().to_string()).collect(),
            marks: play::marks(&state.addons),
            count: state.addons.iter().filter(|a| a.enabled).count(),
            sides: state.sides.iter().map(|(side, _)| side.clone()).collect(),
            pack: record.pack.as_ref().map(|p| PackNews {
                provider: p.provider.name().into(),
                slug: p.slug.clone(),
                title: p.title.clone(),
                version: p.version.clone(),
            }),
            kit: kind.and_then(|k| Kit::of(k, state)),
        };
        news.tidy()
    }

    /// Se recorta al mandarlo, para que quepa, y al recibirlo, para que otro PC
    /// no pueda descolocar la ventana.
    fn tidy(mut self) -> News {
        let cut = |text: &mut String, n| *text = tidy(text, n);
        cut(&mut self.name, 40);
        for text in [&mut self.land, &mut self.game, &mut self.kind, &mut self.version] {
            cut(text, 24);
        }
        self.players.truncate(100);
        self.players.iter_mut().for_each(|p| cut(p, 24));
        self.mods.truncate(Self::MODS);
        self.mods.iter_mut().for_each(|m| cut(m, 60));
        self.marks.retain(|m| play::is_mark(m));
        self.marks.truncate(Self::MODS);
        self.sides.truncate(8);
        self.sides.iter_mut().for_each(|s| cut(&mut s.name, 24));
        if let Some(pack) = &mut self.pack {
            cut(&mut pack.title, 60);
            cut(&mut pack.version, 40);
        }
        self.kit = self.kit.map(Kit::tidy);
        self
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct GuestRecord {
    pub id: u64,
    code: String,
    /// Una por servidor: dos conexiones con la misma identidad se pisarían.
    key: SecretKey,
    pub name: String,
    pub flame: Flame,
    #[serde(default)]
    pub land: Land,
    pub game: String,
    pub version: String,
    /// Los puertos de la última vez, para que la dirección no cambie.
    ports: Vec<LocalPort>,
    #[serde(default)]
    played: Option<Played>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum GuestPhase {
    Connecting,
    Online,
    Reconnecting,
    /// No se llega al PC del amigo; se reintenta de vez en cuando.
    Away(String),
    /// No se va a reintentar.
    Ended(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct GuestView {
    pub id: u64,
    pub name: String,
    pub flame: Flame,
    pub land: Land,
    pub game: String,
    pub version: String,
    pub phase: GuestPhase,
    /// Vacío si el anfitrión usa una versión que no lo cuenta.
    pub news: Option<News>,
    pub link: Option<Link>,
    pub address: Option<String>,
    pub sides: Vec<SideView>,
    /// El juego de este PC está dentro ahora mismo.
    pub playing: bool,
}

pub(crate) struct Guest {
    state: Mutex<GuestState>,
    joined: tokio::sync::Mutex<Option<Joined>>,
    wake: Notify,
    task: Mutex<Option<JoinHandle<()>>>,
    /// Solo en las pruebas, que no usan internet.
    addr: Option<EndpointAddr>,
}

struct GuestState {
    record: GuestRecord,
    phase: GuestPhase,
    news: Option<News>,
    link: Option<Link>,
    playing: bool,
}

impl Guest {
    fn new(record: GuestRecord, addr: Option<EndpointAddr>) -> Arc<Guest> {
        let state = GuestState { record, phase: GuestPhase::Connecting, news: None, link: None, playing: false };
        Arc::new(Guest {
            state: Mutex::new(state),
            joined: Default::default(),
            wake: Notify::new(),
            task: Default::default(),
            addr,
        })
    }

    pub fn view(&self) -> GuestView {
        let state = self.state.lock().unwrap();
        let record = &state.record;
        let told = state.news.iter().flat_map(|n| &n.sides);
        let sides = told.zip(record.ports.iter().skip(1));
        // Para el navegador, dos puertos del mismo nombre son el mismo sitio: la
        // página de un amigo podría leer lo que guarde ahí otro programa.
        let home = format!("amigo-{}.localhost", record.id);
        GuestView {
            id: record.id,
            name: record.name.clone(),
            flame: record.flame,
            land: record.land,
            game: record.game.clone(),
            version: record.version.clone(),
            phase: state.phase.clone(),
            news: state.news.clone(),
            link: state.link,
            address: record.ports.first().map(|p| address(p.local)),
            sides: sides.map(|(side, port)| SideView::new(side, port.shared.number, port.local, &home)).collect(),
            playing: state.playing,
        }
    }

    fn id(&self) -> u64 {
        self.state.lock().unwrap().record.id
    }

    pub(crate) fn played(&self) -> Option<Played> {
        self.state.lock().unwrap().record.played.clone()
    }

    /// El juego, el nombre y el puerto de este PC, si ya se puede entrar.
    pub(crate) fn open(&self) -> Option<(String, String, u16)> {
        let state = self.state.lock().unwrap();
        let on = state.phase == GuestPhase::Online && state.news.as_ref().is_some_and(|n| n.state == HostState::On);
        let port = state.record.ports.first().map(|p| p.local).filter(|p| on && *p != 0)?;
        Some((state.record.game.clone(), state.record.name.clone(), port))
    }
}

impl Engine {
    pub(crate) async fn load_guests(&self) {
        let file = self.0.dirs.root.join(GUESTS);
        let mut raw = files::read(&file);
        // Un antivirus o una copia de seguridad la pueden tener abierta un momento.
        for _ in 0..15 {
            if raw.is_ok() {
                break;
            }
            sleep(Duration::from_millis(200)).await;
            raw = files::read(&file);
        }
        let records = match raw.map(|raw| raw.map(|raw| serde_json::from_slice::<Vec<GuestRecord>>(&raw))) {
            Ok(None) => vec![],
            Ok(Some(Ok(records))) => records,
            // Sin apartarla, la siguiente que se guarde se escribiría encima.
            Ok(Some(Err(_))) if std::fs::rename(&file, file.with_extension("dañado.json")).is_ok() => {
                self.warn(
                    "La lista de los servidores de tus amigos está dañada, y empieza vacía. Pídeles otro código. Lo que había quedó en conexiones.dañado.json."
                        .into(),
                );
                vec![]
            }
            _ => {
                self.0.guests_kept.store(true, Ordering::Relaxed);
                self.warn(KEPT.into());
                vec![]
            }
        };
        for record in records {
            self.follow(Guest::new(record, None));
        }
    }

    fn save_guests(&self) -> Result<()> {
        ensure!(!self.0.guests_kept.load(Ordering::Relaxed), KEPT);
        let guests = self.0.guests.lock().unwrap();
        let records: Vec<GuestRecord> = guests.iter().map(|g| g.state.lock().unwrap().record.clone()).collect();
        files::save_json(&self.0.dirs.root.join(GUESTS), &records)
    }

    pub(crate) fn guest(&self, id: u64) -> Result<Arc<Guest>> {
        let guests = self.0.guests.lock().unwrap();
        guests.iter().find(|g| g.id() == id).cloned().context("Ese servidor ya no está en tu lista.")
    }

    /// Los servidores de amigos en los que se puede entrar ahora mismo.
    pub(crate) fn open_guests(&self) -> Vec<(String, String, u16)> {
        self.0.guests.lock().unwrap().iter().filter_map(|g| g.open()).collect()
    }

    pub(crate) fn guest_played(&self, id: u64, played: Option<Played>) -> Result<()> {
        self.guest(id)?.state.lock().unwrap().record.played = played;
        self.save_guests()
    }

    /// Guarda el código y se conecta por detrás. Devuelve su identificador.
    pub fn join(&self, code: &str) -> Result<u64> {
        self.join_at(code, None)
    }

    #[doc(hidden)]
    pub fn join_at(&self, code: &str, addr: Option<EndpointAddr>) -> Result<u64> {
        let code = code.parse::<InviteCode>()?.to_string();
        for server in self.servers() {
            if let Some(host) = &*server.host.lock().unwrap() {
                let mut own = host.friends().into_iter().filter_map(|f| host.invite(&f.name).ok());
                ensure!(
                    !own.any(|c| c.to_string() == code),
                    "Ese código es de tu propio servidor «{}». Es para tu amigo: tú entras con la dirección que ves en su página.",
                    server.record().name
                );
            }
        }
        let (known, id) = {
            let guests = self.0.guests.lock().unwrap();
            let known = guests.iter().find(|g| g.state.lock().unwrap().record.code == code).map(|g| g.id());
            (known, guests.iter().map(|g| g.id()).max().unwrap_or(0) + 1)
        };
        // Quien lo pega otra vez quiere volver a probar.
        if let Some(known) = known {
            return self.retry_guest(known).map(|()| known);
        }
        ensure!(!self.0.guests_kept.load(Ordering::Relaxed), KEPT);
        let record = GuestRecord {
            id,
            code,
            key: SecretKey::generate(),
            name: "Servidor de un amigo".into(),
            flame: Flame::default(),
            land: Land::default(),
            game: String::new(),
            version: String::new(),
            ports: vec![],
            played: None,
        };
        self.follow(Guest::new(record, addr));
        self.save_guests()?;
        Ok(id)
    }

    fn follow(&self, guest: Arc<Guest>) {
        self.0.guests.lock().unwrap().push(guest.clone());
        self.connect(&guest);
    }

    fn connect(&self, guest: &Arc<Guest>) {
        let task = tokio::spawn(self.clone().keep(guest.clone()));
        *guest.task.lock().unwrap() = Some(task);
        self.touch();
    }

    /// Mantiene la conexión mientras la ventana esté abierta.
    async fn keep(self, guest: Arc<Guest>) {
        let show = |phase: GuestPhase| {
            let mut state = guest.state.lock().unwrap();
            state.phase = phase;
            state.link = None;
            state.news = None;
            state.playing = false;
            drop(state);
            self.touch();
        };
        let mut wait = Duration::from_secs(5);
        // Que cambie de puertos es normal. Si no para, se le hace esperar.
        let mut calm = Duration::ZERO;
        loop {
            let record = guest.state.lock().unwrap().record.clone();
            let Ok(code) = record.code.parse::<InviteCode>() else {
                return show(GuestPhase::Ended("El código guardado está dañado. Pídele otro a tu amigo.".into()));
            };
            let own = self.own_ports();
            match join(&code, record.key, self.0.network, guest.addr.clone(), &record.ports, &own).await {
                Ok(joined) => {
                    wait = Duration::from_secs(5);
                    let since = Instant::now();
                    {
                        let mut state = guest.state.lock().unwrap();
                        state.phase = GuestPhase::Online;
                        state.record.ports = joined.ports.clone();
                        state.record.name = tidy(&joined.game, 40);
                    }
                    let _ = self.save_guests();
                    self.touch();
                    let ended = self.stay(&guest, joined).await;
                    let joined = guest.joined.lock().await.take();
                    if let Some(joined) = joined {
                        joined.leave().await;
                    }
                    if let Some(reason) = ended {
                        return show(GuestPhase::Ended(reason));
                    }
                    let brief = since.elapsed() < Duration::from_secs(30);
                    calm = if brief { (calm * 2).clamp(Duration::from_secs(1), Duration::from_secs(60)) } else { Duration::ZERO };
                    show(GuestPhase::Connecting);
                    sleep(calm).await;
                    continue;
                }
                Err(JoinError::Denied(reason)) => return show(GuestPhase::Ended(reason)),
                Err(e) => show(GuestPhase::Away(e.to_string())),
            }
            tokio::select! {
                _ = sleep(wait) => {}
                _ = guest.wake.notified() => show(GuestPhase::Connecting),
            }
            wait = (wait * 2).min(Duration::from_secs(60));
        }
    }

    /// Devuelve por qué terminó, o nada si solo hay que volver a entrar.
    async fn stay(&self, guest: &Guest, joined: Joined) -> Option<String> {
        let (mut status, mut news) = (joined.status.clone(), joined.news.clone());
        *guest.joined.lock().await = Some(joined);
        // Un servidor propio pudo encenderse mientras se conectaba.
        self.make_room(&self.own_ports()).await;
        // El otro PC no decide cuántas veces se escribe en este disco.
        let (mut saved, mut unsaved) = (None::<Instant>, false);
        loop {
            let told = news.borrow_and_update().as_deref().and_then(|t| serde_json::from_str::<News>(t).ok());
            let told = told.map(News::tidy);
            let (mut link, mut ports, mut playing) = (None, None, false);
            if let Some(joined) = guest.joined.lock().await.as_mut() {
                link = joined.link();
                playing = joined.playing();
                ports = joined.reclaim(&self.own_ports()).await.then(|| joined.ports.clone());
            }
            let now = status.borrow_and_update().clone();
            {
                let mut state = guest.state.lock().unwrap();
                match now {
                    Status::Online => state.phase = GuestPhase::Online,
                    Status::Reconnecting => state.phase = GuestPhase::Reconnecting,
                    Status::PortsChanged => return None,
                    Status::Ended(reason) => return Some(reason),
                }
                (state.link, state.playing) = (link, playing);
                if let Some(ports) = ports {
                    state.record.ports = ports;
                }
                if let Some(news) = &told {
                    let record = &mut state.record;
                    let place = (Flame::from_id(&news.flame).unwrap_or_default(), Land::from(news.land.clone()));
                    let fresh = (&news.name, place, &news.game, &news.version);
                    unsaved |= (&record.name, (record.flame, record.land), &record.game, &record.version) != fresh;
                    (record.name, (record.flame, record.land)) = (news.name.clone(), place);
                    (record.game, record.version) = (news.game.clone(), news.version.clone());
                }
                state.news = told;
            }
            if unsaved && saved.is_none_or(|at| at.elapsed() > Duration::from_secs(10)) {
                let _ = self.save_guests();
                (saved, unsaved) = (Some(Instant::now()), false);
            }
            self.touch();
            tokio::select! {
                changed = status.changed() => if changed.is_err() { return None },
                changed = news.changed() => {
                    if changed.is_err() {
                        return None;
                    }
                    // Si llegan muchas seguidas, basta con la última.
                    sleep(Duration::from_millis(100)).await;
                }
                // Para que los milisegundos que se ven sean los de ahora.
                _ = sleep(Duration::from_secs(3)) => {}
            }
        }
    }

    /// Los que son de los servidores propios: el del juego siempre, para que uno
    /// apagado no lo pierda, y los de sus mods mientras esté encendido.
    fn own_ports(&self) -> Vec<u16> {
        let of = |server: &Arc<Server>| {
            let state = server.state();
            let sides = state.sides.iter().filter(|_| state.phase.alive()).map(|(_, number)| *number);
            sides.chain([state.record.port]).collect::<Vec<_>>()
        };
        self.servers().iter().flat_map(of).collect()
    }

    /// Un servidor propio va a abrir estos puertos: si alguno está puesto para el
    /// de un amigo, se suelta sin salir de la partida.
    pub(crate) async fn make_room(&self, wanted: &[u16]) {
        let guests = self.0.guests.lock().unwrap().clone();
        for guest in guests {
            let Some(joined) = &mut *guest.joined.lock().await else { continue };
            for number in wanted {
                if joined.release(*number) {
                    guest.state.lock().unwrap().record.ports = joined.ports.clone();
                }
            }
        }
    }

    pub fn retry_guest(&self, id: u64) -> Result<()> {
        let guest = self.guest(id)?;
        let ended = {
            let mut state = guest.state.lock().unwrap();
            let ended = matches!(state.phase, GuestPhase::Ended(_));
            if ended {
                state.phase = GuestPhase::Connecting;
            }
            ended
        };
        if ended {
            self.connect(&guest)
        } else {
            guest.wake.notify_waiters()
        }
        Ok(())
    }

    /// Pide al anfitrión que lo encienda.
    pub async fn ask_to_start(&self, id: u64) -> Result<()> {
        let guest = self.guest(id)?;
        let asking = guest.joined.lock().await.as_ref().map(|j| j.ask("encender".into()));
        let answer = asking.context("Ahora mismo no hay conexión con tu amigo.")?.await?;
        if answer != "ok" {
            bail!("{}", tunnel::answered(&answer, &REFUSALS));
        }
        Ok(())
    }

    /// Lo quita de la lista. Para volver hará falta otra invitación.
    pub async fn forget(&self, id: u64) -> Result<()> {
        let guest = self.guest(id)?;
        self.0.guests.lock().unwrap().retain(|g| g.id() != id);
        self.save_guests()?;
        self.touch();
        leave(&guest).await;
        Ok(())
    }

    pub(crate) async fn leave_all(&self) {
        let guests = self.0.guests.lock().unwrap().clone();
        for guest in guests {
            leave(&guest).await;
        }
    }
}

async fn leave(guest: &Guest) {
    if let Some(task) = guest.task.lock().unwrap().take() {
        task.abort();
    }
    let joined = guest.joined.lock().await.take();
    if let Some(joined) = joined {
        joined.leave().await;
    }
}
