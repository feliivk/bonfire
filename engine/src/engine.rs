//! The engine as seen from the window: which servers there are, how they are and the pieces the
//! other parts share.

use crate::addons::{self, Addon};
use crate::awake::Awake;
use crate::backup::Backup;
use crate::downloads::Seen;
use crate::explain;
use crate::files::{self, Dirs};
use crate::guests::{Guest, GuestView, News, SideView};
use crate::http::Http;
use crate::log::Line;
use crate::nearby::Nearby;
use crate::prefs::Prefs;
use crate::profile::{Facts, Kind, Profile, Source, builtin};
use crate::programs::{self, Program};
use crate::server::{Access, Event, Job, Launched, Phase, Player, Record, Server, State, Usage, Who};
use crate::sources::{Endpoints, Release, Sources};
use crate::{detect, launchers, renew, shortcut, tune, worlds};
use anyhow::{Context, Result, anyhow, ensure};
use chrono::NaiveDateTime;
use i18n::{mark, t};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use std::{fmt, mem};
use tokio::sync::watch;
use tunnel::{Link, Network};

const NAME: usize = 32;
/// How long to wait for this PC to be reachable before giving a code.
const ONLINE: Duration = Duration::from_secs(10);
/// Windows does not allow changing a file someone has open.
pub(crate) const IN_USE: &str = mark!("Turn off the server first: while it runs, it has those files open.");

pub struct Config {
    pub dir: PathBuf,
    pub endpoints: Endpoints,
    pub network: Network,
    /// Program that handles [`crate::interrupt_if_asked`]; usually this one.
    pub helper: PathBuf,
    /// Make use of a Java already installed on the PC.
    pub system_java: bool,
    pub places: Places,
}

/// Where to look at what the user already has on the PC. Empty, nothing is looked at: tests must
/// not see their folders.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// Where there may be servers.
    pub servers: Vec<PathBuf>,
    /// Where other launchers keep their instances.
    pub launchers: Vec<PathBuf>,
    /// The same for those of this PC. They are looked up every time: someone may install a launcher,
    /// or open it for the first time, with bonfire already open.
    pub installed: Option<fn() -> Vec<PathBuf>>,
    /// Where the usual launcher keeps the worlds.
    pub saves: Option<PathBuf>,
    pub downloads: Option<PathBuf>,
    /// Where the requested shortcuts end up.
    pub desktop: Option<PathBuf>,
    /// What Windows opens when the PC starts.
    pub startup: Option<PathBuf>,
    /// The installed programs, to open the launcher.
    pub programs: Option<fn() -> Vec<Program>>,
    /// Who gets told that a server is on.
    pub nearby: Nearby,
    /// What is removed goes to the user's recycle bin. In tests it is deleted: theirs would fill up
    /// with fake things.
    pub bin: bool,
}

impl Places {
    pub fn usual() -> Places {
        Places {
            servers: std::env::home_dir().into_iter().chain(detect::drives()).collect(),
            launchers: vec![],
            installed: Some(launchers::homes),
            saves: worlds::saves(),
            downloads: shortcut::downloads(),
            desktop: shortcut::desktop(),
            startup: shortcut::startup(),
            programs: Some(programs::programs),
            nearby: Nearby::Game,
            bin: true,
        }
    }

    /// The folders with instances there are right now. Only from `spawn_blocking`: they may be on a
    /// disk that is asleep or on another PC that is off, and the window would stop.
    pub(crate) fn instances(&self) -> Vec<PathBuf> {
        self.launchers.iter().cloned().chain(self.installed.iter().flat_map(|look| look())).collect()
    }
}

#[derive(Debug)]
pub struct AlreadyOpen;

impl fmt::Display for AlreadyOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(t!("It's already open."))
    }
}

impl std::error::Error for AlreadyOpen {}

pub(crate) struct Inner {
    pub dirs: Dirs,
    pub sources: Sources,
    pub games: Vec<Profile>,
    pub network: Network,
    pub helper: PathBuf,
    pub system_java: bool,
    pub places: Places,
    /// What is already known about what is in Downloads.
    pub arrived: Mutex<Seen>,
    /// Someone is looking at that folder.
    pub gathering: Mutex<()>,
    pub java: tokio::sync::Mutex<()>,
    pub temp: OnceLock<PathBuf>,
    pub servers: Mutex<BTreeMap<String, Arc<Server>>>,
    pub guests: Mutex<Vec<Arc<Guest>>>,
    /// The previous list could not be read, so it is not written either.
    pub guests_kept: AtomicBool,
    /// Which server a map's port is for is decided one at a time: two looking at once would not see
    /// each other, and both would keep it.
    pub maps: Mutex<()>,
    /// Goes up with each change, so the window draws itself again.
    pub tick: watch::Sender<u64>,
    /// The version lists, with when they were requested.
    pub releases: Mutex<HashMap<Source, (Instant, Vec<Release>)>>,
    pub prefs: Mutex<Prefs>,
    /// What Windows is asked so it does not put the PC to sleep.
    pub awake: Mutex<Option<Awake>>,
    /// The window is closing: nothing else is started.
    pub closing: watch::Sender<bool>,
    warnings: Mutex<Vec<String>>,
    /// While it exists, no other bonfire opens on the same folder.
    _lock: File,
}

#[derive(Clone)]
pub struct Engine(pub(crate) Arc<Inner>);

#[derive(Clone, PartialEq, Debug)]
pub struct FriendView {
    pub name: String,
    pub access: Access,
    pub joined_before: bool,
    pub online: bool,
    pub link: Option<Link>,
    /// The name they are playing with right now.
    pub playing: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ServerView {
    pub id: String,
    pub record: Arc<Record>,
    pub phase: Phase,
    pub since: Option<NaiveDateTime>,
    pub players: Vec<Player>,
    /// Who the game's list has left out since it was turned on.
    pub refused: Vec<Player>,
    pub friends: Vec<FriendView>,
    pub usage: Option<Usage>,
    pub backups: Vec<Backup>,
    /// Why the last automatic backup failed.
    pub backup_trouble: Option<String>,
    pub addons: Arc<Vec<Addon>>,
    pub job: Option<Job>,
    pub events: Vec<Event>,
    pub restart_needed: bool,
    pub address: String,
    /// Voice chat or the map, if some mod opens them.
    pub sides: Vec<SideView>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Snapshot {
    pub servers: Vec<ServerView>,
    pub guests: Vec<GuestView>,
    pub warnings: Vec<String>,
}

pub fn address(port: u16) -> String {
    format!("127.0.0.1:{port}")
}

/// Removes the job in progress on finishing, whether it goes well or badly.
pub(crate) struct Working<'a>(&'a Engine, &'a Server);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.1.state().job = None;
        self.0.changed(self.1);
    }
}

/// The same, for a job that reports its progress from another thread.
struct Counting(Engine, Arc<Server>);

impl Drop for Counting {
    fn drop(&mut self) {
        self.1.state().job = None;
        self.0.touch();
    }
}

impl Engine {
    pub async fn open(config: Config) -> Result<Engine> {
        let dirs = Dirs { root: config.dir };
        files::adopt_old(&dirs.root)?;
        std::fs::create_dir_all(dirs.servers())
            .with_context(|| t!("Couldn't create the folder {path}", path = dirs.root.display()))?;
        let lock = File::create(dirs.root.join("bonfire.lock"))?;
        if lock.try_lock().is_err() {
            return Err(AlreadyOpen.into());
        }

        let mut warnings = vec![];
        let mut games = builtin()?;
        for entry in std::fs::read_dir(dirs.profiles()).into_iter().flatten().flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            match Profile::parse(&text) {
                Ok(game) => {
                    games.retain(|g| g.id != game.id);
                    games.push(game);
                }
                Err(e) => warnings.push(t!("The profile {file} has a mistake and is not used. {explain}", explain = explain(&e))),
            }
        }
        let mut servers = BTreeMap::new();
        for entry in std::fs::read_dir(dirs.servers())?.flatten().filter(|e| e.path().is_dir()) {
            let id = entry.file_name().to_string_lossy().into_owned();
            files::drop_halves(&dirs.backups(&id));
            match Server::load(id.clone(), entry.path(), &dirs) {
                Ok(s) => {
                    let Some(game) = games.iter().find(|g| g.id == s.record().game) else {
                        warnings.push(t!("The game profile of “{name}” is missing.", name = s.record().name));
                        continue;
                    };
                    if let Err(e) = renew::settle(&s, game) {
                        warnings.push(t!("Something was left half done in “{name}”, and it will be tried again when it turns on. {explain}", name = s.record().name, explain = explain(&e)));
                    }
                    if let Err(e) = tune::keep_lines(&s, game) {
                        warnings.push(t!("Couldn't read the settings of “{name}”. {explain}", name = s.record().name, explain = explain(&e)));
                    }
                    servers.insert(id, Arc::new(s));
                }
                Err(_) => warnings.push(t!("The server in the folder “{name}” can't be opened: its bonfire.json is missing or damaged. The world is still there.", name = entry.file_name().to_string_lossy())),
            }
        }

        files::drop_halves(&dirs.downloads());
        let prefs = Prefs::load(&dirs.prefs());
        let engine = Engine(Arc::new(Inner {
            dirs,
            sources: Sources { http: Http::new()?, at: config.endpoints },
            games,
            network: config.network,
            helper: config.helper,
            system_java: config.system_java,
            places: config.places,
            arrived: Default::default(),
            gathering: Default::default(),
            java: Default::default(),
            temp: OnceLock::new(),
            servers: Mutex::new(servers),
            guests: Default::default(),
            guests_kept: Default::default(),
            maps: Mutex::default(),
            tick: watch::Sender::new(0),
            releases: Default::default(),
            prefs: Mutex::new(prefs),
            awake: Mutex::default(),
            closing: watch::Sender::new(false),
            warnings: Mutex::new(warnings),
            _lock: lock,
        }));
        crate::care::listen_to_interrupts();
        engine.find_orphans();
        engine.load_guests().await;
        for server in engine.servers() {
            let engine = engine.clone();
            tokio::spawn(async move {
                // With two hundred mods it takes a moment, and the window can already come up.
                let (one, same) = (engine.clone(), server.clone());
                let look = move || {
                    one.refresh_addons(&same);
                    one.follow_pack(&same);
                    one.changed(&same);
                };
                let _ = tokio::task::spawn_blocking(look).await;
                // Afterwards: the ports that open depend on its mods.
                if !server.record().friends.is_empty() {
                    engine.host_or_warn(&server).await;
                }
            });
        }
        tokio::spawn(engine.clone().tend());
        Ok(engine)
    }

    // ── What the window sees ────────────────────────────────────────

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.tick.subscribe()
    }

    pub fn folder(&self) -> &Path {
        &self.0.dirs.root
    }

    pub fn server_folder(&self, id: &str) -> Result<PathBuf> {
        Ok(self.server(id)?.files())
    }

    pub fn games(&self) -> &[Profile] {
        &self.0.games
    }

    pub fn game(&self, id: &str) -> Result<&Profile> {
        self.0.games.iter().find(|g| g.id == id).with_context(|| t!("There is no profile for the game “{id}”."))
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut servers: Vec<ServerView> = self.servers().iter().map(|s| self.view(s)).collect();
        servers.sort_by_key(|s| s.record.created);
        let guests = self.0.guests.lock().unwrap().iter().map(|g| g.view()).collect();
        Snapshot { servers, guests, warnings: self.0.warnings.lock().unwrap().clone() }
    }

    pub(crate) fn warn(&self, text: String) {
        self.0.warnings.lock().unwrap().push(text);
        self.touch();
    }

    pub fn dismiss_warnings(&self) {
        mem::take(&mut *self.0.warnings.lock().unwrap());
        self.touch();
    }

    /// The console lines after number `after`.
    pub fn lines(&self, id: &str, after: u64) -> Vec<Line> {
        self.server(id).map_or_else(|_| vec![], |s| s.state().lines.iter().filter(|l| l.number > after).cloned().collect())
    }

    fn view(&self, server: &Server) -> ServerView {
        let reached = server.host.lock().unwrap().as_ref().map(|h| h.friends()).unwrap_or_default();
        let state = server.state();
        let playing =
            |friend: &str| state.players.iter().find(|p| matches!(&p.who, Who::Friend(f) if f == friend)).map(|p| p.name.clone());
        let friends = state
            .record
            .friends
            .iter()
            .map(|(name, access)| {
                let seen = reached.iter().find(|f| f.name == *name);
                FriendView {
                    name: name.clone(),
                    access: access.clone(),
                    joined_before: seen.is_some_and(|f| f.joined_before),
                    online: seen.is_some_and(|f| f.online),
                    link: seen.and_then(|f| f.link),
                    playing: playing(name),
                }
            })
            .collect();
        ServerView {
            id: server.id.clone(),
            phase: state.phase.clone(),
            since: state.since,
            players: state.players.clone(),
            refused: state.refused.clone(),
            friends,
            usage: state.usage,
            backups: state.backups.clone(),
            backup_trouble: state.backup_trouble.clone(),
            addons: state.addons.clone(),
            job: state.job.clone(),
            events: state.events.iter().cloned().collect(),
            restart_needed: state.launched.as_ref().is_some_and(|l| *l != self.launch_facts(&state)),
            address: address(state.record.port),
            sides: state.sides.iter().map(|(side, port)| SideView::new(side, *port, *port, "127.0.0.1")).collect(),
            record: state.record.clone(),
        }
    }

    /// What it would start with right now.
    pub(crate) fn launch_facts(&self, state: &State) -> Launched {
        let record = &state.record;
        let facts = Facts { port: record.port, address: if record.lan { "" } else { "127.0.0.1" }, name: &record.name };
        let properties = self
            .game(&record.game)
            .map(|g| g.properties(&record.version, &record.settings, &record.advanced.properties, &facts))
            .unwrap_or_default();
        Launched {
            port: record.port,
            properties,
            memory: record.memory,
            advanced: record.advanced.clone(),
            addons: state.addons.iter().filter(|a| a.enabled).map(|a| a.file.clone()).collect(),
            keys: addons::keys(&state.addons),
        }
    }

    // ── Common pieces ───────────────────────────────────────────────

    pub(crate) fn servers(&self) -> Vec<Arc<Server>> {
        self.0.servers.lock().unwrap().values().cloned().collect()
    }

    pub(crate) fn server(&self, id: &str) -> Result<Arc<Server>> {
        self.0.servers.lock().unwrap().get(id).cloned().context(t!("That server no longer exists."))
    }

    pub(crate) fn touch(&self) {
        self.0.tick.send_modify(|n| *n += 1);
    }

    /// A long job checks it every so often, so as not to leave the window unable to close.
    pub(crate) fn still_open(&self) -> Result<()> {
        ensure!(!*self.0.closing.borrow(), t!("bonfire is closing."));
        Ok(())
    }

    /// Tells the window and the friends that something changed.
    pub(crate) fn changed(&self, server: &Server) {
        if let Some(host) = &*server.host.lock().unwrap() {
            let state = server.state();
            let kind = self.kind(&state.record).ok();
            host.set_open(state.running());
            host.announce(|friend| serde_json::to_string(&News::of(kind, &state, friend)).unwrap_or_default());
        }
        self.touch();
    }

    pub(crate) fn work<'a>(&'a self, server: &'a Server, label: &str) -> Working<'a> {
        server.state().job = Some(Job { label: label.into(), done: 0, total: None });
        self.changed(server);
        Working(self, server)
    }

    /// Reports a job's progress without redrawing for every little chunk. The job ends when what it
    /// returns is dropped.
    pub(crate) fn progress(&self, server: &Arc<Server>, label: &str) -> impl Fn(u64, Option<u64>) + Send + Sync + use<> {
        let (counting, label) = (Counting(self.clone(), server.clone()), label.to_string());
        let shown = AtomicU64::new(u64::MAX);
        move |done, total| {
            let Counting(engine, server) = &counting;
            let step = match total {
                Some(total) => done * 200 / total.max(1),
                None => done >> 18,
            };
            if shown.swap(step, Ordering::Relaxed) != step {
                server.state().job = Some(Job { label: label.clone(), done, total });
                engine.touch();
            }
        }
    }

    pub(crate) fn kind(&self, record: &Record) -> Result<&Kind> {
        self.game(&record.game)?.kind(&record.kind)
    }

    /// Looks at the mods folder again. Only opens the files that changed.
    pub(crate) fn refresh_addons(&self, server: &Server) {
        let record = server.record();
        if let Ok(Kind { addons: Some(rules), .. }) = self.kind(&record) {
            let before = server.state().addons.clone();
            let found = addons::list(&server.files().join(&rules.folder), &record.addons, &before);
            server.state().addons = Arc::new(found);
        }
    }

    pub(crate) fn reserve<'a>(&self, server: &'a Server) -> Result<tokio::sync::MutexGuard<'a, ()>> {
        server.busy.try_lock().map_err(|_| {
            let doing = server.state().job.as_ref().map(|j| j.label.to_lowercase());
            match doing {
                Some(doing) => anyhow!(t!("Wait for it to finish what it's doing ({doing}).")),
                None => anyhow!(t!("Wait for it to finish what it's doing.")),
            }
        })
    }

    // ── Friends ─────────────────────────────────────────────────────

    /// Creates the invitation or returns the one they already had.
    pub async fn invite(&self, id: &str, friend: &str) -> Result<String> {
        let server = self.server(id)?;
        let friend = check_name(friend)?;
        self.host_ready(&server).await?;
        let (code, online) = {
            let host = server.host.lock().unwrap();
            let host = host.as_ref().context(t!("Couldn't get the connection ready."))?;
            (host.invite(&friend)?.to_string(), host.online(ONLINE))
        };
        // Before waiting: meanwhile their access may be removed, and writing them down afterwards
        // would bring them back.
        server.edit(|r| _ = r.friends.entry(friend).or_default())?;
        self.changed(&server);
        // A code used before this PC is reachable fails on the first try. Without internet it is
        // handed out all the same: it will work when it comes back.
        if self.0.network != Network::Local {
            online.await;
        }
        Ok(code)
    }

    /// Takes away their access. If they are playing, they are cut off on the spot.
    pub async fn revoke(&self, id: &str, friend: &str) -> Result<()> {
        let server = self.server(id)?;
        // With the connection stopped, the invitation would stay alive in its file.
        self.host_ready(&server).await?;
        if let Some(host) = &*server.host.lock().unwrap() {
            host.revoke(friend)?;
        }
        server.edit(|r| {
            // Even if the permission was given from the game, it goes along with their access.
            if let Some(Access { player: Some(player), .. }) = r.friends.remove(friend) {
                r.demote.push(player);
            }
        })?;
        self.sync_operators(&server)?;
        self.changed(&server);
        Ok(())
    }

    pub fn allow(&self, id: &str, friend: Option<&str>, change: impl FnOnce(&mut Access)) -> Result<()> {
        let server = self.server(id)?;
        server.edit(|r| {
            let who = match friend {
                None => Some(&mut r.owner),
                Some(name) => r.friends.get_mut(name),
            };
            if let Some(who) = who {
                let ruled = who.operator;
                change(who);
                // Recorded right away: if the server closes now, the game would still say they are
                // one.
                r.demote.extend(who.player.clone().filter(|_| ruled && !who.operator));
            }
        })?;
        self.sync_operators(&server)?;
        self.changed(&server);
        Ok(())
    }
}

pub(crate) fn check_name(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    ensure!(!name.is_empty(), t!("The name is missing."));
    ensure!(name.chars().count() <= NAME, t!("That name is too long: up to {n} letters fit.", n = NAME));
    ensure!(!name.contains(char::is_control), t!("That name has symbols that can't be used."));
    Ok(name)
}

/// The PC's total memory, in megabytes.
pub fn total_memory() -> u32 {
    let Ok(mut system) = sysinfo::System::new() else { return 8192 };
    system.refresh_memory();
    (system.total_memory() >> 20) as u32
}

/// A quarter of the PC's, between 1.5 and 4 GB: the game has to be played on it too.
///
/// With many mods more is needed: `heavy`.
pub fn suggested_memory(total: u32, heavy: bool) -> u32 {
    let (share, most) = if heavy { (3, 8192) } else { (4, 4096) };
    (total / share / 512 * 512).clamp(1536, most)
}
