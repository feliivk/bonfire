//! El motor visto desde la ventana: qué servidores hay, cómo están y las piezas
//! que comparten las demás partes.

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
/// Cuánto se espera a que este PC sea localizable antes de dar un código.
const ONLINE: Duration = Duration::from_secs(10);
/// Windows no deja cambiar un archivo que alguien tiene abierto.
pub(crate) const IN_USE: &str = "Apaga el servidor primero: mientras corre tiene abiertos esos archivos.";

pub struct Config {
    pub dir: PathBuf,
    pub endpoints: Endpoints,
    pub network: Network,
    /// Programa que atiende [`crate::interrupt_if_asked`]; suele ser este.
    pub helper: PathBuf,
    /// Aprovechar un Java que ya esté instalado en el PC.
    pub system_java: bool,
    pub places: Places,
}

/// Dónde se mira lo que el usuario ya tiene en el PC. Vacío, no se mira nada:
/// las pruebas no deben ver sus carpetas.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// Donde puede haber servidores.
    pub servers: Vec<PathBuf>,
    /// Donde otros launchers guardan sus instancias.
    pub launchers: Vec<PathBuf>,
    /// Donde el launcher de siempre guarda los mundos.
    pub saves: Option<PathBuf>,
    pub downloads: Option<PathBuf>,
    /// Donde quedan los accesos directos que se piden.
    pub desktop: Option<PathBuf>,
    /// Lo que Windows abre al encender el PC.
    pub startup: Option<PathBuf>,
    /// Los programas instalados, para abrir el launcher.
    pub programs: Option<fn() -> Vec<Program>>,
    /// A quién se le cuenta que hay un servidor encendido.
    pub nearby: Nearby,
    /// Lo que se quita va a la papelera del usuario. En las pruebas se borra: le
    /// llenarían la suya de cosas de mentira.
    pub bin: bool,
}

impl Places {
    pub fn usual() -> Places {
        Places {
            servers: std::env::home_dir().into_iter().chain(detect::drives()).collect(),
            launchers: launchers::homes(),
            saves: worlds::saves(),
            downloads: shortcut::downloads(),
            desktop: shortcut::desktop(),
            startup: shortcut::startup(),
            programs: Some(programs::programs),
            nearby: Nearby::Game,
            bin: true,
        }
    }
}

#[derive(Debug)]
pub struct AlreadyOpen;

impl fmt::Display for AlreadyOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ya está abierto.")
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
    /// Lo que ya se sabe de lo que hay en Descargas.
    pub arrived: Mutex<Seen>,
    /// Alguien está mirando esa carpeta.
    pub gathering: Mutex<()>,
    pub java: tokio::sync::Mutex<()>,
    pub temp: OnceLock<PathBuf>,
    pub servers: Mutex<BTreeMap<String, Arc<Server>>>,
    pub guests: Mutex<Vec<Arc<Guest>>>,
    /// No se pudo leer la lista de antes, así que tampoco se escribe.
    pub guests_kept: AtomicBool,
    /// Sube con cada cambio, para que la ventana se vuelva a dibujar.
    pub tick: watch::Sender<u64>,
    /// Las listas de versiones, con cuándo se pidieron.
    pub releases: Mutex<HashMap<Source, (Instant, Vec<Release>)>>,
    pub prefs: Mutex<Prefs>,
    /// Lo que se le pide a Windows para que no duerma el PC.
    pub awake: Mutex<Option<Awake>>,
    /// La ventana se está cerrando: no se empieza nada más.
    pub closing: watch::Sender<bool>,
    warnings: Mutex<Vec<String>>,
    /// Mientras exista, no se abre otro bonfire sobre la misma carpeta.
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
    /// El nombre con el que está jugando ahora mismo.
    pub playing: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ServerView {
    pub id: String,
    pub record: Arc<Record>,
    pub phase: Phase,
    pub since: Option<NaiveDateTime>,
    pub players: Vec<Player>,
    /// A quién dejó fuera la lista del juego desde que se encendió.
    pub refused: Vec<Player>,
    pub friends: Vec<FriendView>,
    pub usage: Option<Usage>,
    pub backups: Vec<Backup>,
    /// Por qué no salió la última copia automática.
    pub backup_trouble: Option<String>,
    pub addons: Arc<Vec<Addon>>,
    pub job: Option<Job>,
    pub events: Vec<Event>,
    pub restart_needed: bool,
    pub address: String,
    /// El chat de voz o el mapa, si algún mod los abre.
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

/// Quita el trabajo en curso al terminar, salga bien o mal.
pub(crate) struct Working<'a>(&'a Engine, &'a Server);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.1.state().job = None;
        self.0.changed(self.1);
    }
}

/// Lo mismo, para un trabajo que cuenta su avance desde otro hilo.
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
            .with_context(|| format!("No se pudo crear la carpeta {}", dirs.root.display()))?;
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
                Err(e) => warnings.push(format!("El perfil {file} tiene un error y no se usa. {}", explain(&e))),
            }
        }
        let mut servers = BTreeMap::new();
        for entry in std::fs::read_dir(dirs.servers())?.flatten().filter(|e| e.path().is_dir()) {
            let id = entry.file_name().to_string_lossy().into_owned();
            files::drop_halves(&dirs.backups(&id));
            match Server::load(id.clone(), entry.path(), &dirs) {
                Ok(s) => {
                    let Some(game) = games.iter().find(|g| g.id == s.record().game) else {
                        warnings.push(format!("Falta el perfil del juego de «{}».", s.record().name));
                        continue;
                    };
                    if let Err(e) = renew::settle(&s, game) {
                        warnings.push(format!(
                            "En «{}» quedó algo a medias, y se intenta otra vez al encenderlo. {}",
                            s.record().name,
                            explain(&e)
                        ));
                    }
                    if let Err(e) = tune::keep_lines(&s, game) {
                        warnings.push(format!("No se pudieron leer los ajustes de «{}». {}", s.record().name, explain(&e)));
                    }
                    servers.insert(id, Arc::new(s));
                }
                Err(_) => warnings.push(format!(
                    "No se puede abrir el servidor de la carpeta «{}»: su bonfire.json falta o está dañado. El mundo sigue ahí.",
                    entry.file_name().to_string_lossy()
                )),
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
                // Con doscientos mods tarda un momento, y la ventana ya puede salir.
                let (one, same) = (engine.clone(), server.clone());
                let look = move || {
                    one.refresh_addons(&same);
                    one.follow_pack(&same);
                    one.changed(&same);
                };
                let _ = tokio::task::spawn_blocking(look).await;
                // Después: los puertos que se abren dependen de sus mods.
                if !server.record().friends.is_empty() {
                    engine.host_or_warn(&server).await;
                }
            });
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
        self.0.games.iter().find(|g| g.id == id).with_context(|| format!("No hay perfil para el juego «{id}»."))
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

    /// Con qué se arrancaría ahora mismo.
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

    /// Un trabajo largo lo mira cada poco, para no dejar la ventana sin cerrar.
    pub(crate) fn still_open(&self) -> Result<()> {
        ensure!(!*self.0.closing.borrow(), "Se está cerrando bonfire.");
        Ok(())
    }

    /// Avisa a la ventana y a los amigos de que algo cambió.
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

    /// Cuenta el avance de un trabajo sin redibujar por cada trocito. El trabajo
    /// termina cuando se suelta lo que devuelve.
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

    /// Vuelve a mirar la carpeta de mods. Solo abre los archivos que cambiaron.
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
            anyhow!("Espera a que termine lo que está haciendo{}.", doing.map(|d| format!(" ({d})")).unwrap_or_default())
        })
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
            // Aunque el permiso se lo dieran desde el juego, se va con su acceso.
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
                // Apuntado desde ya: si el servidor se cierra ahora, el juego seguiría
                // diciendo que lo es.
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
    ensure!(!name.is_empty(), "Falta el nombre.");
    ensure!(name.chars().count() <= NAME, "Ese nombre es muy largo: caben {NAME} letras.");
    ensure!(!name.contains(char::is_control), "Ese nombre tiene símbolos que no se pueden usar.");
    Ok(name)
}

/// La memoria total del PC, en megas.
pub fn total_memory() -> u32 {
    let Ok(mut system) = sysinfo::System::new() else { return 8192 };
    system.refresh_memory();
    (system.total_memory() >> 20) as u32
}

/// Un cuarto de la del PC, entre 1,5 y 4 GB: también hay que jugar en él.
///
/// Con muchos mods hace falta más: `heavy`.
pub fn suggested_memory(total: u32, heavy: bool) -> u32 {
    let (share, most) = if heavy { (3, 8192) } else { (4, 4096) };
    (total / share / 512 * 512).clamp(1536, most)
}
