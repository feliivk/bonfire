//! Friends' servers: remembers the codes and keeps the connection.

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
use i18n::{mark, t, tr};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::sleep;
use tunnel::{EndpointAddr, InviteCode, JoinError, Joined, Link, LocalPort, SecretKey, Status, join, tidy};

const GUESTS: &str = "conexiones.json";

/// What was there stays in place: saving now would erase it.
const KEPT: &str = mark!(
    "Couldn't open the list of your friends' servers, maybe because another program is using it. Close bonfire and open it again."
);

/// What whoever asks to turn on a server is told when they cannot. The text that travels is neither
/// translated nor changed: it is the one every version recognizes.
pub(crate) const REFUSALS: [tunnel::Refusal; 2] = [
    (
        "Tu amigo tiene otra versión de bonfire y no entiende ese pedido.",
        mark!("Your friend has another version of bonfire, which doesn't understand that request."),
    ),
    ("Tu amigo no te dio permiso para encenderlo.", mark!("Your friend hasn't given you permission to turn it on.")),
];

/// What the host tells each friend.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct News {
    pub name: String,
    pub flame: String,
    /// Where it camps. Empty if the host uses a version that does not say.
    #[serde(default)]
    pub land: String,
    pub game: String,
    pub kind: String,
    pub version: String,
    pub state: HostState,
    pub players: Vec<String>,
    /// This friend can turn it on.
    pub can_start: bool,
    /// Mods they have to install too.
    pub mods: Vec<String>,
    /// A short fingerprint of each one, to know whether a Minecraft here has them.
    #[serde(default)]
    pub marks: Vec<String>,
    /// How many mods the server has in total.
    #[serde(default)]
    pub count: usize,
    /// The modpack they have to install.
    #[serde(default)]
    pub pack: Option<PackNews>,
    /// What goes through the ports following the game's, in their order.
    #[serde(default)]
    pub sides: Vec<Side>,
    /// What to build the same Minecraft with on the friend's PC.
    #[serde(default)]
    pub kit: Option<Kit>,
}

/// Something on the server that is not the game and also arrives through the tunnel.
#[derive(Clone, PartialEq, Debug)]
pub struct SideView {
    pub name: String,
    /// Viewed in the browser; the rest is looked up by the game itself.
    pub web: bool,
    /// The address for the browser, while it is open.
    pub page: Option<String>,
    /// Another server or program on this PC is using the port it needs.
    pub blocked: bool,
}

impl SideView {
    /// `wanted` is the port it has on the server, `here` the one on this PC and `home` the name its
    /// page opens with.
    pub(crate) fn new(side: &Side, wanted: u16, here: u16, home: &str) -> SideView {
        SideView {
            name: side.name.to_string(),
            web: side.page,
            page: (side.page && here != 0).then(|| format!("http://{home}:{here}")),
            // The game looks for it on a fixed number; the browser goes to any.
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
    /// The modpack page. It is built here from its parts, so that nobody can send a friend a link
    /// to another site.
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
    /// The mods that fit in a message, even with long names.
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

    /// Trimmed on sending it, so that it fits, and on receiving it, so that another PC cannot throw
    /// off the window.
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
        self.sides.iter_mut().for_each(|s| s.name = tidy(&s.name, 24).into());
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
    /// One per server: two connections with the same identity would step on each other.
    key: SecretKey,
    pub name: String,
    pub flame: Flame,
    #[serde(default)]
    pub land: Land,
    pub game: String,
    pub version: String,
    /// Last time's ports, so the address does not change.
    ports: Vec<LocalPort>,
    #[serde(default)]
    played: Option<Played>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum GuestPhase {
    Connecting,
    Online,
    Reconnecting,
    /// It could not get in; it is retried every now and then. With a sentence if it is known why, and
    /// without it, the friend's PC does not answer.
    Away(Option<String>),
    /// It is not going to be retried.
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
    /// Empty if the host uses a version that does not say.
    pub news: Option<News>,
    pub link: Option<Link>,
    pub address: Option<String>,
    pub sides: Vec<SideView>,
    /// The game on this PC is inside right now.
    pub playing: bool,
}

pub(crate) struct Guest {
    state: Mutex<GuestState>,
    joined: tokio::sync::Mutex<Option<Joined>>,
    wake: Notify,
    task: Mutex<Option<JoinHandle<()>>>,
    /// Only in tests, which do not use the internet.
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
        // To the browser, two ports on the same name are the same site: a friend's page could read
        // what another program stores there.
        let home = format!("friend-{}.localhost", record.id);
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

    /// The game, the name and this PC's port, if it can be joined already.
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
        // An antivirus or a backup program may hold it open for a moment.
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
            // Without setting it aside, the next one saved would overwrite it.
            Ok(Some(Err(_))) if std::fs::rename(&file, file.with_extension("dañado.json")).is_ok() => {
                self.warn(
                    t!("The list of your friends' servers is damaged, so it starts empty. Ask them for another code. What was there is now in conexiones.dañado.json.")
                        .into(),
                );
                vec![]
            }
            _ => {
                self.0.guests_kept.store(true, Ordering::Relaxed);
                self.warn(tr(KEPT).into());
                vec![]
            }
        };
        for record in records {
            self.follow(Guest::new(record, None));
        }
    }

    fn save_guests(&self) -> Result<()> {
        ensure!(!self.0.guests_kept.load(Ordering::Relaxed), tr(KEPT));
        let guests = self.0.guests.lock().unwrap();
        let records: Vec<GuestRecord> = guests.iter().map(|g| g.state.lock().unwrap().record.clone()).collect();
        files::save_json(&self.0.dirs.root.join(GUESTS), &records)
    }

    pub(crate) fn guest(&self, id: u64) -> Result<Arc<Guest>> {
        let guests = self.0.guests.lock().unwrap();
        guests.iter().find(|g| g.id() == id).cloned().context(t!("That server is no longer in your list."))
    }

    /// The friends' servers that can be joined right now.
    pub(crate) fn open_guests(&self) -> Vec<(String, String, u16)> {
        self.0.guests.lock().unwrap().iter().filter_map(|g| g.open()).collect()
    }

    pub(crate) fn guest_played(&self, id: u64, played: Option<Played>) -> Result<()> {
        self.guest(id)?.state.lock().unwrap().record.played = played;
        self.save_guests()
    }

    /// Saves the code and connects in the background. Returns its identifier.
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
                    t!(
                        "That code is for your own server “{name}”. It's for your friend: you join with the address on its page.",
                        name = server.record().name
                    )
                );
            }
        }
        let (known, id) = {
            let guests = self.0.guests.lock().unwrap();
            let known = guests.iter().find(|g| g.state.lock().unwrap().record.code == code).map(|g| g.id());
            (known, guests.iter().map(|g| g.id()).max().unwrap_or(0) + 1)
        };
        // Someone who pastes it again wants to try again.
        if let Some(known) = known {
            return self.retry_guest(known).map(|()| known);
        }
        ensure!(!self.0.guests_kept.load(Ordering::Relaxed), tr(KEPT));
        let record = GuestRecord {
            id,
            code,
            key: SecretKey::generate(),
            name: t!("A friend's server").into(),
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

    /// Keeps the connection while the window is open.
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
        // Changing ports is normal. If it does not stop, it is made to wait.
        let mut calm = Duration::ZERO;
        loop {
            let record = guest.state.lock().unwrap().record.clone();
            let Ok(code) = record.code.parse::<InviteCode>() else {
                return show(GuestPhase::Ended(t!("The saved code is damaged. Ask your friend for another one.").into()));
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
                Err(JoinError::Later(reason)) => show(GuestPhase::Away(Some(reason))),
                Err(JoinError::Unreachable | JoinError::Other(_)) => show(GuestPhase::Away(None)),
            }
            tokio::select! {
                _ = sleep(wait) => {}
                _ = guest.wake.notified() => show(GuestPhase::Connecting),
            }
            wait = (wait * 2).min(Duration::from_secs(60));
        }
    }

    /// Returns why it ended, or nothing if it only has to join again.
    async fn stay(&self, guest: &Guest, joined: Joined) -> Option<String> {
        let (mut status, mut news) = (joined.status.clone(), joined.news.clone());
        *guest.joined.lock().await = Some(joined);
        // A server of your own may have been turned on while this was connecting.
        self.make_room(&self.own_ports()).await;
        // The other PC does not decide how many times this disk is written to.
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
                    // If many arrive in a row, the last one is enough.
                    sleep(Duration::from_millis(100)).await;
                }
                // So that the milliseconds shown are the current ones.
                _ = sleep(Duration::from_secs(3)) => {}
            }
        }
    }

    /// The ones that belong to your own servers: the game's always, so one that is off does not
    /// lose it, and its mods' while it is on.
    fn own_ports(&self) -> Vec<u16> {
        let of = |server: &Arc<Server>| {
            let state = server.state();
            let sides = state.sides.iter().filter(|_| state.phase.alive()).map(|(_, number)| *number);
            sides.chain([state.record.port]).collect::<Vec<_>>()
        };
        self.servers().iter().flat_map(of).collect()
    }

    /// A server of your own is about to open these ports: if any is set for a friend's one, it is
    /// released without leaving the game.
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

    /// Asks the host to turn it on.
    pub async fn ask_to_start(&self, id: u64) -> Result<()> {
        let guest = self.guest(id)?;
        let asking = guest.joined.lock().await.as_ref().map(|j| j.ask("encender".into()));
        let answer = asking.context(t!("There is no connection to your friend right now."))?.await?;
        if answer != "ok" {
            bail!("{}", tunnel::answered(&answer, &REFUSALS));
        }
        Ok(())
    }

    /// Removes it from the list. Coming back will take another invitation.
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
