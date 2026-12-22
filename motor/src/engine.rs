//! El motor visto desde la ventana: qué servidores hay, cómo están y todo lo
//! que se les puede pedir.

use crate::addons::{self, Addon, Hit, Installed};
use crate::art::{self, Flame};
use crate::backup::{self, Backup, Reason};
use crate::files::{self, Dirs};
use crate::guests::{Guest, GuestView, News};
use crate::http::Http;
use crate::java;
use crate::log::{Level, Line};
use crate::profile::{Facts, Import, Kind, Profile, Source, Template, Value, builtin};
use crate::schedule::Schedule;
use crate::sources::{Build, Endpoints, Release, Sources};
use crate::version::Version;
use crate::worlds;
use anyhow::{Context, Result, anyhow, ensure};
use chrono::{Local, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use std::{fmt, mem};
use tokio::sync::{Notify, mpsc, watch};
use tunel::{Host, Link, Network, Port};

const LINES: usize = 2000;
const EVENTS: usize = 100;
const NAME: usize = 32;
/// Cuánto se espera a que este PC sea localizable antes de dar un código.
const ONLINE: Duration = Duration::from_secs(10);
/// Windows no deja cambiar un archivo que alguien tiene abierto.
const IN_USE: &str = "Apaga el servidor primero: mientras corre tiene abiertos esos archivos.";

pub struct Config {
    pub dir: PathBuf,
    pub endpoints: Endpoints,
    pub network: Network,
    /// Programa que atiende [`crate::interrupt_if_asked`]; suele ser este.
    pub helper: PathBuf,
    /// Aprovechar un Java que ya esté instalado en el PC.
    pub system_java: bool,
}

#[derive(Debug)]
pub struct AlreadyOpen;

impl fmt::Display for AlreadyOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fogata ya está abierta.")
    }
}

impl std::error::Error for AlreadyOpen {}

/// Lo que se guarda de cada servidor en `fogata.json`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    pub flame: Flame,
    pub game: String,
    pub kind: String,
    pub version: String,
    /// Vacío hasta que termina la instalación.
    pub build: Option<BuildInfo>,
    pub port: u16,
    /// Megas de memoria como máximo.
    pub memory: u32,
    /// También pueden entrar desde la red de casa, sin invitación.
    #[serde(default)]
    pub lan: bool,
    /// Volver a encenderlo si se cae.
    #[serde(default)]
    pub restart: bool,
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
    /// Los ajustes que ya se mandaron por la consola.
    #[serde(default)]
    pub applied: BTreeMap<String, Value>,
    #[serde(default)]
    pub owner: Access,
    #[serde(default)]
    pub friends: BTreeMap<String, Access>,
    /// Jugadores que dejan de ser operadores la próxima vez que se encienda.
    #[serde(default)]
    pub demote: Vec<String>,
    #[serde(default)]
    pub addons: Vec<Installed>,
    pub backups: BackupPlan,
    #[serde(default)]
    pub schedule: Option<Schedule>,
    #[serde(default)]
    pub schedule_done: Option<NaiveDateTime>,
    /// Si la ventana se cerró de golpe, así se encuentra el que quedó encendido.
    #[serde(default)]
    pub process: Option<Process>,
    pub created: NaiveDateTime,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct BuildInfo {
    pub label: String,
    pub java: u32,
    pub jvm: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Access {
    pub operator: bool,
    #[serde(default)]
    pub can_start: bool,
    /// Con qué nombre entró al juego la última vez.
    #[serde(default)]
    pub player: Option<String>,
    /// Si el juego ya sabe que es operador.
    #[serde(default)]
    pub granted: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct BackupPlan {
    pub hours: Option<u32>,
    pub keep: usize,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Process {
    pub pid: u32,
    pub started: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Phase {
    Installing,
    NotInstalled(Trouble),
    Off,
    /// Con lo que está haciendo en ese momento.
    Starting(String),
    On,
    Stopping,
    Crashed(Trouble),
    /// Quedó encendido de otra vez y no se puede manejar, solo apagar.
    Orphan,
}

impl Phase {
    pub fn idle(&self) -> bool {
        matches!(self, Phase::Off | Phase::Crashed(_))
    }

    pub fn alive(&self) -> bool {
        matches!(self, Phase::Starting(_) | Phase::On | Phase::Stopping | Phase::Orphan)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Trouble {
    pub title: String,
    pub help: String,
}

/// Una tarea larga con su avance.
#[derive(Clone, PartialEq, Debug)]
pub struct Job {
    pub label: String,
    pub done: u64,
    pub total: Option<u64>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Who {
    Owner,
    Friend(String),
    /// Alguien de la red de casa.
    Unknown,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Player {
    pub name: String,
    pub who: Who,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Usage {
    pub memory: u64,
    /// De 0 a 100, contando todos los núcleos.
    pub cpu: f32,
}

/// Lo que pasó, para contarlo en la portada del servidor.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Event {
    pub at: NaiveDateTime,
    pub what: What,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum What {
    Created,
    On,
    OnBy(String),
    Off,
    Crashed(String),
    Joined { player: String, friend: Option<String> },
    Left { player: String },
    Backup,
    BackupFailed(String),
    Restored,
    Updated(String),
}

/// Cómo estaba todo al arrancar, para saber si hace falta reiniciar.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Launched {
    pub properties: BTreeMap<String, String>,
    pub memory: u32,
    pub addons: Vec<String>,
}

pub(crate) struct State {
    pub record: Record,
    pub phase: Phase,
    pub since: Option<NaiveDateTime>,
    pub lines: VecDeque<Line>,
    pub count: u64,
    pub players: Vec<Player>,
    pub stdin: Option<mpsc::UnboundedSender<String>>,
    pub launched: Option<Launched>,
    pub usage: Option<Usage>,
    pub backups: Vec<Backup>,
    pub addons: Vec<Addon>,
    pub job: Option<Job>,
    pub trouble: Option<Trouble>,
    pub events: VecDeque<Event>,
    /// Alguien jugó desde la última copia.
    pub played: bool,
    pub falls: Vec<Instant>,
    pub warned: Option<(NaiveDateTime, i64)>,
    pub backup_tried: Option<NaiveDateTime>,
}

impl State {
    pub fn push(&mut self, level: Level, text: &str) {
        self.count += 1;
        let line = Line {
            number: self.count,
            time: Local::now().format("%H:%M:%S").to_string(),
            level,
            text: text.chars().take(2000).collect(),
        };
        self.lines.push_back(line);
        if self.lines.len() > LINES {
            self.lines.pop_front();
        }
    }

    pub fn send(&mut self, command: &str) -> bool {
        let command = command.replace(['\n', '\r'], " ");
        self.stdin.as_ref().is_some_and(|s| s.send(command).is_ok())
    }
}

pub(crate) struct Server {
    pub id: String,
    pub dir: PathBuf,
    state: Mutex<State>,
    /// Instalar, arrancar, copiar y restaurar no se pisan entre sí.
    pub busy: tokio::sync::Mutex<()>,
    /// Se bloquea siempre antes que `state`.
    pub host: Mutex<Option<Host>>,
    pub hosting: tokio::sync::Mutex<()>,
    pub saved: Notify,
    pub kill: Notify,
    pub running: watch::Sender<bool>,
}

impl Server {
    fn load(id: String, dir: PathBuf, dirs: &Dirs) -> Result<Server> {
        let record: Record =
            files::read_json(&dir.join("fogata.json"))?.with_context(|| format!("Falta fogata.json en {}", dir.display()))?;
        let events = files::read_json(&dir.join("actividad.json")).ok().flatten().unwrap_or_default();
        let phase = match record.build {
            Some(_) => Phase::Off,
            None => Phase::NotInstalled(Trouble {
                title: "La instalación quedó a medias".into(),
                help: "Vuelve a intentarlo; no se pierde nada.".into(),
            }),
        };
        let backups = backup::list(&dirs.backups(&id));
        Ok(Server {
            id,
            dir,
            state: Mutex::new(State {
                record,
                phase,
                since: None,
                lines: VecDeque::new(),
                count: 0,
                players: vec![],
                stdin: None,
                launched: None,
                usage: None,
                backups,
                addons: vec![],
                job: None,
                trouble: None,
                events,
                played: false,
                falls: vec![],
                warned: None,
                backup_tried: None,
            }),
            busy: Default::default(),
            host: Default::default(),
            hosting: Default::default(),
            saved: Notify::new(),
            kill: Notify::new(),
            running: watch::Sender::new(false),
        })
    }

    pub fn files(&self) -> PathBuf {
        self.dir.join("servidor")
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn record(&self) -> Record {
        self.state().record.clone()
    }

    pub fn edit<T>(&self, change: impl FnOnce(&mut Record) -> T) -> Result<T> {
        let mut state = self.state();
        let out = change(&mut state.record);
        files::save_json(&self.dir.join("fogata.json"), &state.record)?;
        Ok(out)
    }

    pub fn event(&self, what: What) {
        let mut state = self.state();
        state.events.push_front(Event { at: Local::now().naive_local(), what });
        state.events.truncate(EVENTS);
        // Es solo un diario: si no se puede guardar, el servidor sigue.
        let _ = files::save_json(&self.dir.join("actividad.json"), &state.events);
    }

    pub fn friend_at(&self, ip: &str) -> Option<String> {
        let host = self.host.lock().unwrap();
        host.as_ref()?.friends().into_iter().find(|f| f.ip.to_string() == ip).map(|f| f.name)
    }
}

pub(crate) struct Inner {
    pub dirs: Dirs,
    pub sources: Sources,
    pub games: Vec<Profile>,
    pub network: Network,
    pub helper: PathBuf,
    pub system_java: bool,
    pub java: tokio::sync::Mutex<()>,
    pub servers: Mutex<BTreeMap<String, Arc<Server>>>,
    pub guests: Mutex<Vec<Arc<Guest>>>,
    /// Sube con cada cambio, para que la ventana se vuelva a dibujar.
    pub tick: watch::Sender<u64>,
    releases: Mutex<HashMap<Source, Vec<Release>>>,
    warnings: Mutex<Vec<String>>,
    /// Mientras exista, no se abre otra Fogata sobre la misma carpeta.
    _lock: File,
}

#[derive(Clone)]
pub struct Engine(pub(crate) Arc<Inner>);

pub struct NewServer {
    pub name: String,
    pub flame: Flame,
    pub game: String,
    pub kind: String,
    pub version: String,
    pub settings: BTreeMap<String, Value>,
    pub memory: u32,
    pub world: Option<PathBuf>,
    /// El usuario aceptó él mismo las condiciones del juego.
    pub terms: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct FriendView {
    pub name: String,
    pub access: Access,
    pub joined_before: bool,
    pub online: bool,
    pub link: Option<Link>,
    /// El nombre con el que está jugando ahora mismo.
    pub playing: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ServerView {
    pub id: String,
    pub record: Record,
    pub phase: Phase,
    pub since: Option<NaiveDateTime>,
    pub players: Vec<Player>,
    pub friends: Vec<FriendView>,
    pub usage: Option<Usage>,
    pub backups: Vec<Backup>,
    pub addons: Vec<Addon>,
    pub job: Option<Job>,
    pub events: Vec<Event>,
    pub restart_needed: bool,
    pub address: String,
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

/// Quita el trabajo en curso al terminar, salga bien o mal.
pub(crate) struct Working<'a>(&'a Engine, &'a Server);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.1.state().job = None;
        self.0.changed(self.1);
    }
}

impl Engine {
    pub async fn open(config: Config) -> Result<Engine> {
        let dirs = Dirs { root: config.dir };
        std::fs::create_dir_all(dirs.servers())
            .with_context(|| format!("No se pudo crear la carpeta {}", dirs.root.display()))?;
        let lock = File::create(dirs.root.join("fogata.lock"))?;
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
                Err(e) => warnings.push(format!("El perfil {file} tiene un error y no se usa. {e:#}")),
            }
        }
        let mut servers = BTreeMap::new();
        for entry in std::fs::read_dir(dirs.servers())?.flatten().filter(|e| e.path().is_dir()) {
            let id = entry.file_name().to_string_lossy().into_owned();
            match Server::load(id.clone(), entry.path(), &dirs) {
                Ok(s) if games.iter().any(|g| g.id == s.record().game) => {
                    servers.insert(id, Arc::new(s));
                }
                Ok(s) => warnings.push(format!("Falta el perfil del juego de «{}».", s.record().name)),
                Err(_) => warnings.push(format!(
                    "No se puede abrir el servidor de la carpeta «{}»: su fogata.json falta o está dañado. El mundo sigue ahí.",
                    entry.file_name().to_string_lossy()
                )),
            }
        }

        let engine = Engine(Arc::new(Inner {
            dirs,
            sources: Sources { http: Http::new()?, at: config.endpoints },
            games,
            network: config.network,
            helper: config.helper,
            system_java: config.system_java,
            java: Default::default(),
            servers: Mutex::new(servers),
            guests: Default::default(),
            tick: watch::Sender::new(0),
            releases: Default::default(),
            warnings: Mutex::new(warnings),
            _lock: lock,
        }));
        crate::care::listen_to_interrupts();
        engine.find_orphans();
        engine.load_guests()?;
        for server in engine.servers() {
            engine.refresh_addons(&server);
            if !server.record().friends.is_empty() {
                let (engine, server) = (engine.clone(), server.clone());
                tokio::spawn(async move { engine.host_or_warn(&server).await });
            }
        }
        tokio::spawn(engine.clone().tend());
        Ok(engine)
    }

    // ── Lo que ve la ventana ──────────────────────────────────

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
        self.0.games.iter().find(|g| g.id == id).with_context(|| format!("Fogata no conoce el juego «{id}»."))
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut servers: Vec<ServerView> = self.servers().iter().map(|s| self.view(s)).collect();
        servers.sort_by_key(|s| s.record.created);
        let guests = self.0.guests.lock().unwrap().iter().map(|g| g.view()).collect();
        Snapshot { servers, guests, warnings: self.0.warnings.lock().unwrap().clone() }
    }

    pub fn dismiss_warnings(&self) {
        mem::take(&mut *self.0.warnings.lock().unwrap());
        self.touch();
    }

    /// Las líneas de la consola posteriores a la número `after`.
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
            friends,
            usage: state.usage,
            backups: state.backups.clone(),
            addons: state.addons.clone(),
            job: state.job.clone(),
            events: state.events.iter().cloned().collect(),
            restart_needed: state.launched.as_ref().is_some_and(|l| *l != self.launch_facts(&state)),
            address: address(state.record.port),
            record: state.record.clone(),
        }
    }

    pub(crate) fn launch_facts(&self, state: &State) -> Launched {
        let record = &state.record;
        let facts = Facts { port: record.port, address: if record.lan { "" } else { "127.0.0.1" }, name: &record.name };
        Launched {
            properties: self
                .game(&record.game)
                .map(|g| g.properties(&record.version, &record.settings, &facts))
                .unwrap_or_default(),
            memory: record.memory,
            addons: state.addons.iter().filter(|a| a.enabled).map(|a| a.file.clone()).collect(),
        }
    }

    // ── Piezas comunes ────────────────────────────────────────

    pub(crate) fn servers(&self) -> Vec<Arc<Server>> {
        self.0.servers.lock().unwrap().values().cloned().collect()
    }

    pub(crate) fn server(&self, id: &str) -> Result<Arc<Server>> {
        self.0.servers.lock().unwrap().get(id).cloned().context("Ese servidor ya no existe.")
    }

    pub(crate) fn touch(&self) {
        self.0.tick.send_modify(|n| *n += 1);
    }

    /// Avisa a la ventana y a los amigos de que algo cambió.
    pub(crate) fn changed(&self, server: &Server) {
        if let Some(host) = &*server.host.lock().unwrap() {
            let state = server.state();
            host.announce(|friend| serde_json::to_string(&News::of(&state, friend)).unwrap_or_default());
        }
        self.touch();
    }

    pub(crate) fn work<'a>(&'a self, server: &'a Server, label: &str) -> Working<'a> {
        server.state().job = Some(Job { label: label.into(), done: 0, total: None });
        self.changed(server);
        Working(self, server)
    }

    /// Cuenta el avance de un trabajo sin redibujar por cada trocito.
    pub(crate) fn progress(&self, server: &Arc<Server>, label: &str) -> impl Fn(u64, Option<u64>) + Send + Sync + use<> {
        let (engine, server, label) = (self.clone(), server.clone(), label.to_string());
        let shown = AtomicU64::new(u64::MAX);
        move |done, total| {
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

    pub(crate) fn refresh_addons(&self, server: &Server) {
        let record = server.record();
        if let Ok(Kind { addons: Some(rules), .. }) = self.kind(&record) {
            let found = addons::list(&server.files().join(&rules.folder), &record.addons);
            server.state().addons = found;
        }
    }

    // ── Crear e instalar ──────────────────────────────────────

    /// Las versiones que se pueden instalar, de nueva a vieja.
    pub async fn releases(&self, game: &str, kind: &str) -> Result<Vec<Release>> {
        let kind = self.game(game)?.kind(kind)?;
        if let Some(known) = self.0.releases.lock().unwrap().get(&kind.source) {
            return Ok(known.clone());
        }
        let found = self.0.sources.releases(kind.source, &kind.oldest).await?;
        self.0.releases.lock().unwrap().insert(kind.source, found.clone());
        Ok(found)
    }

    /// Lo que habría que descargar: nombre y tamaño.
    pub async fn downloads(&self, game: &str, kind: &str, version: &str) -> Result<Vec<(String, Option<u64>)>> {
        let kind = self.game(game)?.kind(kind)?;
        let build = self.0.sources.build(kind.source, version).await?;
        let mut list = vec![(build.jar.name, build.jar.size)];
        let major = java::choose(build.java);
        if java::find(&self.0.dirs, major, self.0.system_java).is_none() {
            let package = self.0.sources.java(major).await?;
            list.push((package.name, package.size));
        }
        Ok(list)
    }

    pub fn worlds(&self, game: &str) -> Vec<worlds::World> {
        match self.game(game).map(|g| g.import) {
            Ok(Some(Import::Minecraft)) => worlds::list(),
            _ => vec![],
        }
    }

    /// Registra el servidor y lo instala por detrás. Devuelve su identificador.
    pub fn create(&self, new: NewServer) -> Result<String> {
        let game = self.game(&new.game)?;
        game.kind(&new.kind)?;
        ensure!(new.terms || game.terms.is_none(), "Falta aceptar las condiciones de uso de {}.", game.name);
        ensure!(Version::parse(&new.version).is_some(), "Elige una versión.");
        let name = check_name(&new.name)?;
        for (key, value) in &new.settings {
            game.setting(key).with_context(|| format!("No existe el ajuste «{key}»."))?.check(value)?;
        }
        if let Some(folder) = &new.world {
            let world = worlds::read(folder).context("No se pudo leer ese mundo")?;
            ensure!(
                world.fits(&new.version),
                "«{}» es de la versión {}. Elige esa o una más nueva.",
                world.name,
                world.version.unwrap_or_default()
            );
        }

        let slug = files::slug(&name);
        let taken = |id: &str| {
            let dirs = &self.0.dirs;
            dirs.servers().join(id).exists() || dirs.backups(id).exists()
        };
        let id = (1..).map(|n| if n == 1 { slug.clone() } else { format!("{slug}-{n}") }).find(|id| !taken(id));
        let id = id.context("No se pudo elegir una carpeta.")?;
        let record = Record {
            name,
            flame: new.flame,
            game: new.game,
            kind: new.kind,
            version: new.version,
            build: None,
            port: self.pick_port(None, game, game.ports[0].number)?,
            memory: new.memory,
            lan: false,
            restart: true,
            settings: new.settings,
            applied: BTreeMap::new(),
            owner: Access { operator: true, ..Access::default() },
            friends: BTreeMap::new(),
            demote: vec![],
            addons: vec![],
            backups: BackupPlan { hours: Some(6), keep: 5 },
            schedule: None,
            schedule_done: None,
            process: None,
            created: Local::now().naive_local(),
        };
        let dir = self.0.dirs.servers().join(&id);
        std::fs::create_dir_all(dir.join("servidor"))?;
        files::save_json(&dir.join("fogata.json"), &record)?;
        if let Some(terms) = &game.terms {
            files::save(&dir.join("servidor").join(&terms.file), terms.content.as_bytes())?;
        }
        let server = Arc::new(Server::load(id.clone(), dir, &self.0.dirs)?);
        server.event(What::Created);
        self.0.servers.lock().unwrap().insert(id.clone(), server.clone());

        server.state().phase = Phase::Installing;
        self.touch();
        let engine = self.clone();
        tokio::spawn(async move { engine.install_or_explain(&server, new.world).await });
        Ok(id)
    }

    /// Vuelve a intentar una instalación que falló.
    pub async fn retry(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        {
            let mut state = server.state();
            ensure!(matches!(state.phase, Phase::NotInstalled(_)), "Este servidor ya está instalado.");
            state.phase = Phase::Installing;
        }
        self.install_or_explain(&server, None).await;
        Ok(())
    }

    async fn install_or_explain(&self, server: &Arc<Server>, world: Option<PathBuf>) {
        let _busy = server.busy.lock().await;
        let version = server.record().version;
        let result = async {
            if let Some(world) = world {
                let _working = self.work(server, "Copiando tu mundo");
                let target = server.files().join("world");
                tokio::task::spawn_blocking(move || files::copy_dir(&world, &target, &|p| p.ends_with("session.lock")))
                    .await?
                    .context("No se pudo copiar tu mundo")?;
            }
            self.install(server, &version).await
        }
        .await;
        server.state().phase = match result {
            Ok(()) => Phase::Off,
            Err(e) => Phase::NotInstalled(Trouble { title: "No se pudo instalar".into(), help: format!("{e:#}") }),
        };
        self.changed(server);
    }

    /// Descarga lo que falte de esa versión y la deja lista. Hasta el final no
    /// se toca lo que hubiera.
    async fn install(&self, server: &Arc<Server>, version: &str) -> Result<()> {
        let _working = self.work(server, "Buscando la versión");
        let source = self.kind(&server.record())?.source;
        let Build { label, java, jvm, jar } = self.0.sources.build(source, version).await?;
        self.java_ready(server, java).await?;
        let progress = self.progress(server, &format!("Descargando {}", jar.name));
        self.0.sources.http.download(&jar.url, &server.files().join("server.jar"), &jar.hash, &progress).await?;
        server.edit(|r| {
            r.version = version.to_string();
            r.build = Some(BuildInfo { label, java, jvm });
        })
    }

    pub(crate) async fn java_ready(&self, server: &Arc<Server>, minimum: u32) -> Result<PathBuf> {
        let major = java::choose(minimum);
        let _one = self.0.java.lock().await;
        if let Some(found) = java::find(&self.0.dirs, major, self.0.system_java) {
            return Ok(found);
        }
        let package = self.0.sources.java(major).await?;
        let progress = self.progress(server, &format!("Descargando {}", package.name));
        java::install(&self.0.sources.http, &self.0.dirs, major, &package, &progress).await
    }

    /// El puerto pedido si está libre o el siguiente que nadie use.
    pub(crate) fn pick_port(&self, server: Option<&str>, game: &Profile, wanted: u16) -> Result<u16> {
        let first = game.ports[0];
        let others: Vec<u16> = self.servers().iter().filter(|s| server != Some(s.id.as_str())).map(|s| s.record().port).collect();
        [wanted]
            .into_iter()
            .chain(first.number..=first.number.saturating_add(100))
            .find(|n| !others.contains(n) && tunel::port_is_free(Port { proto: first.proto, number: *n }))
            .context("No queda ningún puerto libre para el servidor.")
    }

    /// Escribe el archivo de propiedades y el icono justo antes de arrancar.
    pub(crate) fn write_files(&self, server: &Server) -> Result<Launched> {
        self.refresh_addons(server);
        let state = server.state();
        let (facts, flame) = (self.launch_facts(&state), state.record.flame);
        let game = self.game(&state.record.game)?;
        drop(state);
        if let Some(rules) = &game.properties {
            let path = server.files().join(&rules.file);
            let before = files::read(&path)?.map(|raw| String::from_utf8_lossy(&raw).into_owned()).unwrap_or_default();
            files::save(&path, crate::properties::edit(&before, &facts.properties).as_bytes())?;
        }
        if let Some(icon) = &game.icon {
            files::save(&server.files().join(icon), &png(&art::server_icon(flame))?)?;
        }
        Ok(facts)
    }

    /// Cambia de versión. Antes guarda una copia, y después pone al día lo
    /// añadido; lo que no tenga versión nueva se apaga. Devuelve esos nombres.
    pub async fn update(&self, id: &str, version: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        let record = server.record();
        ensure!(server.state().phase.idle(), "Apaga el servidor antes de cambiar de versión.");
        ensure!(
            Version::parse(version) > Version::parse(&record.version),
            "Minecraft no puede volver a una versión anterior sin dañar el mundo."
        );
        self.make_backup(&server, Reason::Safety, None).await.or_else(|e| match server.files().join("world").exists() {
            true => Err(e),
            false => Ok(()),
        })?;
        self.install(&server, version).await?;
        server.event(What::Updated(version.into()));

        let mut left_out = vec![];
        for old in server.record().addons {
            if let Ok(Some(_)) = self.renew(&server, &old).await {
                continue;
            }
            // Con uno hecho para otra versión, el servidor puede no arrancar.
            let (dir, _) = self.addon_store(&server, version)?;
            if old.waiting || addons::is_on(&dir, &old.file) {
                addons::enable(&dir, &old.file, false)?;
                server.edit(|r| r.addons.iter_mut().filter(|a| a.project == old.project).for_each(|a| a.waiting = true))?;
                left_out.push(old.title);
            }
        }
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(left_out)
    }

    pub(crate) fn reserve<'a>(&self, server: &'a Server) -> Result<tokio::sync::MutexGuard<'a, ()>> {
        server.busy.try_lock().map_err(|_| {
            let doing = server.state().job.as_ref().map(|j| j.label.to_lowercase());
            anyhow!("Espera a que termine lo que está haciendo{}.", doing.map(|d| format!(" ({d})")).unwrap_or_default())
        })
    }

    // ── Ajustes ───────────────────────────────────────────────

    /// Cambia un ajuste. Si el juego lo permite, se nota al momento.
    pub fn set(&self, id: &str, key: &str, value: Value) -> Result<()> {
        let server = self.server(id)?;
        let record = server.record();
        let setting = self.game(&record.game)?.setting(key).context("Ese ajuste no existe.")?;
        ensure!(!setting.creation, "{} solo se elige al crear el mundo.", setting.label);
        setting.check(&value)?;
        server.edit(|r| r.settings.insert(key.into(), value.clone()))?;
        let target = setting.target(&record.version);
        if let Some(target) = target
            && let Some(command) = target.command(&value)
            && server.state().phase == Phase::On
            && server.state().send(&command)
            && target.property.is_none()
        {
            server.edit(|r| r.applied.insert(key.into(), value))?;
        }
        self.changed(&server);
        Ok(())
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<()> {
        let name = check_name(name)?;
        self.edit(id, |r| r.name = name)
    }

    /// Para los datos que no necesitan comprobación: color, memoria, horario…
    pub fn edit(&self, id: &str, change: impl FnOnce(&mut Record)) -> Result<()> {
        let server = self.server(id)?;
        server.edit(change)?;
        self.changed(&server);
        Ok(())
    }

    /// Empieza a contar desde ahora: guardar un horario no enciende nada.
    pub fn set_schedule(&self, id: &str, schedule: Option<Schedule>) -> Result<()> {
        let now = Local::now().naive_local();
        self.edit(id, |r| {
            r.schedule = schedule;
            r.schedule_done = schedule.and_then(|s| s.last(now)).map(|e| e.at);
        })
    }

    pub fn templates(&self, game: &str) -> Vec<Template> {
        let mut all = self.game(game).map(|g| g.templates.clone()).unwrap_or_default();
        let mut own: Vec<Template> = std::fs::read_dir(self.0.dirs.templates().join(game))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| files::read_json(&e.path()).ok().flatten())
            .collect();
        own.sort_by(|a, b| a.name.cmp(&b.name));
        all.extend(own);
        all
    }

    /// Guarda los ajustes de un servidor para usarlos en otros.
    pub fn save_template(&self, id: &str, name: &str) -> Result<()> {
        let record = self.server(id)?.record();
        let name = check_name(name)?;
        let slug = files::slug(&name);
        let mut settings = record.settings;
        settings.remove("semilla");
        let template =
            Template { id: format!("propia-{slug}"), name, summary: format!("Los ajustes de {}.", record.name), settings };
        files::save_json(&self.0.dirs.templates().join(record.game).join(format!("{slug}.json")), &template)
    }

    /// Manda el servidor y sus copias a la papelera del sistema.
    pub async fn delete(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), "Apaga el servidor antes de borrarlo.");
        let host = server.host.lock().unwrap().take();
        if let Some(host) = host {
            host.shutdown().await;
        }
        let folders = [server.dir.clone(), self.0.dirs.backups(id)];
        tokio::task::spawn_blocking(move || trash::delete_all(folders.iter().filter(|f| f.exists())))
            .await?
            .context("No se pudo mover a la papelera. Cierra las ventanas que tengan abierta esa carpeta.")?;
        self.0.servers.lock().unwrap().remove(id);
        self.touch();
        Ok(())
    }

    // ── Amigos ────────────────────────────────────────────────

    /// Crea la invitación o devuelve la que ya tenía.
    pub async fn invite(&self, id: &str, friend: &str) -> Result<String> {
        let server = self.server(id)?;
        let friend = check_name(friend)?;
        self.host_ready(&server).await?;
        let (code, online) = {
            let host = server.host.lock().unwrap();
            let host = host.as_ref().context("No se pudo preparar la conexión.")?;
            (host.invite(&friend)?.to_string(), host.online(ONLINE))
        };
        // Un código usado antes de que este PC sea localizable falla al primer
        // intento. Sin internet se entrega igual: servirá cuando vuelva.
        if self.0.network != Network::Local {
            online.await;
        }
        server.edit(|r| _ = r.friends.entry(friend).or_default())?;
        self.changed(&server);
        Ok(code)
    }

    /// Le quita el acceso. Si está jugando, se corta en el acto.
    pub async fn revoke(&self, id: &str, friend: &str) -> Result<()> {
        let server = self.server(id)?;
        // Con la conexión parada, la invitación seguiría viva en su archivo.
        self.host_ready(&server).await?;
        if let Some(host) = &*server.host.lock().unwrap() {
            host.revoke(friend)?;
        }
        server.edit(|r| {
            if let Some(Access { granted: true, player: Some(player), .. }) = r.friends.remove(friend) {
                r.demote.push(player);
            }
        })?;
        self.sync_operators(&server)?;
        self.changed(&server);
        Ok(())
    }

    pub fn allow(&self, id: &str, friend: Option<&str>, change: impl FnOnce(&mut Access)) -> Result<()> {
        let server = self.server(id)?;
        server.edit(|r| match friend {
            None => Some(change(&mut r.owner)),
            Some(name) => r.friends.get_mut(name).map(change),
        })?;
        self.sync_operators(&server)?;
        self.changed(&server);
        Ok(())
    }

    // ── Plugins y mods ────────────────────────────────────────

    fn addon_store<'a>(&'a self, server: &Server, version: &'a str) -> Result<(PathBuf, addons::Store<'a>)> {
        let kind = self.kind(&server.record())?;
        let rules = kind.addons.as_ref().with_context(|| format!("El servidor {} no admite añadidos.", kind.name))?;
        let store = addons::Store { http: &self.0.sources.http, at: &self.0.sources.at, rules, version };
        Ok((server.files().join(&rules.folder), store))
    }

    pub async fn search_addons(&self, id: &str, text: &str) -> Result<Vec<Hit>> {
        let server = self.server(id)?;
        let version = server.record().version;
        self.addon_store(&server, &version)?.1.search(text).await
    }

    /// Pone al día algo añadido y dice si cambió. `None` si no existe para el
    /// Minecraft de este servidor.
    async fn renew(&self, server: &Server, old: &Installed) -> Result<Option<bool>> {
        let record = server.record();
        let (dir, store) = self.addon_store(server, &record.version)?;
        let _working = self.work(server, &format!("Actualizando {}", old.title));
        let Some(picks) = store.update(old, &record.addons).await? else { return Ok(None) };
        if picks.is_empty() && !old.waiting {
            return Ok(Some(false));
        }
        // Lo que apagó el usuario sigue apagado; lo que esperaba, vuelve.
        let on = old.waiting || addons::is_on(&dir, &old.file);
        store.download(&picks, &dir).await?;
        let mut picks = picks.into_iter().map(|p| p.record);
        let new = match picks.next() {
            Some(new) => {
                addons::replace(&dir, &old.file, &new.file)?;
                new
            }
            None => Installed { waiting: false, ..old.clone() },
        };
        addons::enable(&dir, &new.file, on)?;
        server.edit(|r| {
            r.addons.iter_mut().filter(|a| a.project == old.project).for_each(|a| *a = new.clone());
            r.addons.extend(picks);
        })?;
        Ok(Some(true))
    }

    /// Busca versiones nuevas de todo lo añadido. Devuelve lo que cambió.
    pub async fn update_addons(&self, id: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        let mut fresh = vec![];
        let mut result = Ok(());
        for old in server.record().addons {
            match self.renew(&server, &old).await {
                Ok(Some(true)) => fresh.push(old.title),
                Ok(_) => {}
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        self.refresh_addons(&server);
        self.changed(&server);
        result.map(|()| fresh)
    }

    /// Lo instala con todo lo que necesite. Devuelve cuántas cosas más entraron.
    pub async fn add_addon(&self, id: &str, hit: &Hit) -> Result<usize> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        let record = server.record();
        let (dir, store) = self.addon_store(&server, &record.version)?;
        ensure!(!record.addons.iter().any(|a| a.project == hit.project_id), "{} ya está instalado.", hit.title);
        let _working = self.work(&server, &format!("Instalando {}", hit.title));
        let picks = store.resolve(hit, &record.addons).await?;
        store.download(&picks, &dir).await?;
        server.edit(|r| r.addons.extend(picks.iter().map(|p| p.record.clone())))?;
        self.refresh_addons(&server);
        Ok(picks.len() - 1)
    }

    pub fn enable_addon(&self, id: &str, file: &str, enabled: bool) -> Result<()> {
        self.change_addon(id, |dir| addons::enable(dir, file, enabled))?;
        let server = self.server(id)?;
        server.edit(|r| r.addons.iter_mut().filter(|a| a.file == file).for_each(|a| a.waiting = false))?;
        self.refresh_addons(&server);
        Ok(())
    }

    pub fn remove_addon(&self, id: &str, file: &str) -> Result<()> {
        self.change_addon(id, |dir| addons::remove(dir, file))?;
        let server = self.server(id)?;
        server.edit(|r| r.addons.retain(|a| a.file != file))?;
        self.refresh_addons(&server);
        Ok(())
    }

    fn change_addon(&self, id: &str, change: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
        let server = self.server(id)?;
        ensure!(!server.state().phase.alive(), IN_USE);
        let version = server.record().version;
        change(&self.addon_store(&server, &version)?.0)?;
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(())
    }
}

fn check_name(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    ensure!(!name.is_empty(), "Falta el nombre.");
    ensure!(name.chars().count() <= NAME, "Ese nombre es muy largo: caben {NAME} letras.");
    ensure!(!name.contains(char::is_control), "Ese nombre tiene símbolos que no se pueden usar.");
    Ok(name)
}

pub fn png(image: &image::RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(vec![]);
    image.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// La memoria total del PC, en megas.
pub fn total_memory() -> u32 {
    let Ok(mut system) = sysinfo::System::new() else { return 8192 };
    system.refresh_memory();
    (system.total_memory() >> 20) as u32
}

/// Un cuarto de la del PC, entre 1,5 y 4 GB: también hay que jugar en él.
pub fn suggested_memory(total: u32) -> u32 {
    (total / 4 / 512 * 512).clamp(1536, 4096)
}
