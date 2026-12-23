//! Un servidor: lo que se guarda de él y cómo está ahora mismo.

use crate::accounts::Ranks;
use crate::addons::{Addon, Installed};
use crate::art::{Flame, Icon};
use crate::backup::{self, Backup, Print};
use crate::fall::Fall;
use crate::files::{self, Dirs};
use crate::land::Land;
use crate::log::{Level, Line};
use crate::mend::Fix;
use crate::play::Played;
use crate::players::Diary;
use crate::profile::Value;
use crate::providers::Provider;
use crate::schedule::Schedule;
use anyhow::{Context, Result};
use chrono::{Local, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use tokio::sync::{Notify, mpsc, watch};
use tunnel::Host;

const LINES: usize = 2000;
const EVENTS: usize = 100;

/// Lo que se guarda de cada servidor en `bonfire.json`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    pub flame: Flame,
    #[serde(default)]
    pub land: Land,
    #[serde(default)]
    pub icon: Icon,
    /// Vacío si no está en ningún grupo.
    #[serde(default)]
    pub group: String,
    pub game: String,
    pub kind: String,
    pub version: String,
    /// La versión del cargador de mods, si hace falta una concreta.
    #[serde(default)]
    pub loader: Option<String>,
    #[serde(default)]
    pub pack: Option<PackInfo>,
    /// Los mods que trajo el modpack. Los demás los añadió el usuario, y se
    /// quedan aunque el modpack cambie de versión.
    #[serde(default)]
    pub from_pack: BTreeSet<String>,
    /// El usuario prefiere cuidar los mods uno a uno, sean del modpack que sean.
    #[serde(default)]
    pub loose: bool,
    /// Cómo estaba antes de cambiar el modpack de versión.
    #[serde(default)]
    pub before: Option<Before>,
    /// Qué juego de mods lleva: cada cambio de modpack estrena número, y volver
    /// atrás recupera el de antes.
    #[serde(default)]
    pub era: u32,
    /// Los que llevó y hasta cuándo. Dicen con qué mods se hizo cada copia.
    #[serde(default)]
    pub eras: Vec<Era>,
    /// Vacío hasta que termina la instalación.
    pub build: Option<BuildInfo>,
    /// Lo que falta para terminar de montarlo.
    #[serde(default)]
    pub todo: Vec<Task>,
    /// La carpeta del mundo.
    #[serde(default = "usual_world")]
    pub world: String,
    pub port: u16,
    /// Megas de memoria como máximo.
    pub memory: u32,
    #[serde(default)]
    pub advanced: Advanced,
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
    /// Archivos que ya se buscaron en los sitios de mods y no están en ninguno.
    #[serde(default)]
    pub strangers: BTreeSet<String>,
    pub backups: BackupPlan,
    #[serde(default)]
    pub schedule: Option<Schedule>,
    /// El último que tuvo.
    #[serde(default)]
    pub schedule_before: Option<Schedule>,
    #[serde(default)]
    pub schedule_done: Option<NaiveDateTime>,
    /// Los mods con los que se abrió el mundo la última vez, por su nombre para los
    /// demás. Al abrirlo sin alguno, lo que era suyo desaparece.
    #[serde(default)]
    pub(crate) opened: BTreeSet<String>,
    /// La copia que ya lleva lo que hay ahora.
    #[serde(default)]
    pub(crate) same: Option<Same>,
    /// Si la ventana se cerró de golpe, así se encuentra el que quedó encendido.
    #[serde(default)]
    pub process: Option<Process>,
    #[serde(default)]
    pub(crate) played: Option<Played>,
    pub created: NaiveDateTime,
}

pub(crate) fn usual_world() -> String {
    "world".into()
}

impl Record {
    /// Si ese mod lo trajo su modpack, y no el usuario.
    pub fn of_pack(&self, file: &str) -> bool {
        self.pack.is_some() && (self.from_pack.is_empty() || self.from_pack.contains(file))
    }

    /// La versión del modpack que tenía en ese momento, si los mods no eran los de
    /// ahora. Vacía si no se sabía.
    pub fn pack_then(&self, at: NaiveDateTime) -> Option<&str> {
        let then = self.eras.iter().find(|era| era.until > at)?;
        let now = self.pack.as_ref().map(|p| p.version.as_str()).unwrap_or_default();
        let same = then.number == self.era || !now.is_empty() && then.version == now;
        (!same).then_some(then.version.as_str())
    }

    /// Pasa a llevar otros mods: unos nuevos, o los de una vez anterior.
    pub(crate) fn turn(&mut self, to: Option<u32>) {
        let last = self.eras.iter().map(|e| e.number).max().unwrap_or(0).max(self.era);
        let version = self.pack.as_ref().map(|p| p.version.clone()).unwrap_or_default();
        self.eras.push(Era { until: Local::now().naive_local(), number: self.era, version });
        self.era = to.unwrap_or(last + 1);
    }

    /// Uno nuevo con lo de siempre, al que solo le falta lo propio.
    pub(crate) fn new(name: String, game: &str, kind: &str, version: &str) -> Record {
        Record {
            name,
            flame: Flame::default(),
            land: Land::default(),
            icon: Icon::default(),
            group: String::new(),
            game: game.into(),
            kind: kind.into(),
            version: version.into(),
            loader: None,
            pack: None,
            from_pack: BTreeSet::new(),
            loose: false,
            before: None,
            era: 0,
            eras: vec![],
            build: None,
            todo: vec![],
            world: usual_world(),
            port: 0,
            memory: 0,
            advanced: Advanced::default(),
            lan: false,
            restart: true,
            settings: BTreeMap::new(),
            applied: BTreeMap::new(),
            owner: Access { operator: true, ..Access::default() },
            friends: BTreeMap::new(),
            demote: vec![],
            addons: vec![],
            strangers: BTreeSet::new(),
            backups: BackupPlan { hours: Some(6), keep: 5 },
            schedule: None,
            schedule_before: None,
            schedule_done: None,
            opened: BTreeSet::new(),
            same: None,
            process: None,
            played: None,
            created: Local::now().naive_local(),
        }
    }

    /// Lo que sirve en otra parte: sin amigos, sin horario y sin proceso.
    pub(crate) fn detached(&self) -> Record {
        let owner = Access { player: self.owner.player.clone(), operator: self.owner.operator, ..Access::default() };
        Record {
            owner,
            friends: BTreeMap::new(),
            demote: vec![],
            before: None,
            era: 0,
            eras: vec![],
            schedule: None,
            schedule_before: None,
            schedule_done: None,
            opened: BTreeSet::new(),
            same: None,
            process: None,
            played: None,
            created: Local::now().naive_local(),
            ..self.clone()
        }
    }
}

/// Una copia y la huella de los archivos que lleva.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(crate) struct Same {
    pub copy: String,
    #[serde(flatten)]
    pub print: Print,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Era {
    pub until: NaiveDateTime,
    pub number: u32,
    pub version: String,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct BuildInfo {
    pub label: String,
    pub java: u32,
    pub jvm: Vec<String>,
    /// Qué se le dice a Java que abra.
    #[serde(default = "usual_start")]
    pub start: Vec<String>,
}

pub(crate) fn usual_start() -> Vec<String> {
    vec!["-jar".into(), "server.jar".into()]
}

/// De qué modpack salió.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct PackInfo {
    pub provider: Provider,
    pub project: String,
    pub slug: String,
    pub title: String,
    /// La versión del modpack, que no es la de Minecraft.
    pub upload: String,
    pub version: String,
    /// El dibujo de su página.
    #[serde(default)]
    pub icon: Option<String>,
}

impl PackInfo {
    /// El mismo modpack, aunque sea otra versión. En cada sitio tiene un número
    /// distinto, y se llama igual.
    pub fn is(&self, other: &PackInfo) -> bool {
        (self.provider, &self.project) == (other.provider, &other.project) || self.title.eq_ignore_ascii_case(&other.title)
    }
}

/// Un servidor justo antes de cambiar su modpack de versión. Los archivos de
/// entonces esperan en [`Server::old`].
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Before {
    pub at: NaiveDateTime,
    /// La versión del modpack que tenía. Vacía si no se sabía.
    pub version: String,
    /// La copia que se hizo en ese momento.
    pub copy: String,
    /// Se está volviendo a ella: su mundo va con los mods de entonces, así que
    /// llegan los dos o ninguno.
    #[serde(default)]
    pub(crate) back: bool,
}

/// Un paso para montar el servidor. Se apuntan antes de empezar y se borran al
/// terminar cada uno, así que un corte a la mitad no pierde nada.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Task {
    /// Copiar un mundo de este PC.
    World(PathBuf),
    /// Copiar un servidor de este PC, con su mundo o sin él.
    Folder { from: PathBuf, world: bool },
    /// Montar lo que trae un archivo: un servidor o un modpack.
    Archive(PathBuf),
    /// Descargar el modpack que dice `pack`.
    Pack,
}

/// Lo que cambia quien sabe lo que hace. Vacío, decide bonfire.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Advanced {
    /// El programa de Java, si no es el que elige bonfire.
    pub java: Option<PathBuf>,
    /// Sustituye a las opciones de Java recomendadas.
    pub jvm: Option<String>,
    /// Sustituye a lo que abre Java, como `-jar server.jar`.
    pub start: Option<String>,
    /// Se añade al final.
    pub args: String,
    /// Líneas de `server.properties` cambiadas a mano.
    pub properties: BTreeMap<String, String>,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Access {
    pub operator: bool,
    #[serde(default)]
    pub can_start: bool,
    /// Con qué cuenta entra al juego.
    #[serde(default)]
    pub player: Option<String>,
    /// Otra con la que entró después. El permiso de operador es de la primera hasta
    /// que se diga que las dos son suyas.
    #[serde(default)]
    pub pending: Option<String>,
    /// El archivo del juego ya dice que es operador. Sin comprobar las cuentas no se
    /// usa: ahí el permiso no dura.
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
    /// Si es por sus mods y se sabe cuáles.
    pub fix: Option<Fix>,
    /// No se pudo guardar el mundo antes de abrirlo. Se puede seguir sin la copia.
    pub unsaved: bool,
}

impl Trouble {
    pub fn new(title: &str, help: impl Into<String>) -> Trouble {
        Trouble { title: title.into(), help: help.into(), fix: None, unsaved: false }
    }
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

impl Player {
    pub fn friend(&self) -> Option<String> {
        match &self.who {
            Who::Friend(name) => Some(name.clone()),
            _ => None,
        }
    }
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
    Imported,
    CopiedFrom(String),
    On,
    OnBy(String),
    Off,
    /// No terminaba de apagarse, y hubo que cerrarlo.
    Forced,
    Crashed(String),
    Joined {
        player: String,
        friend: Option<String>,
    },
    Left {
        player: String,
    },
    Refused {
        player: String,
        friend: Option<String>,
    },
    Backup,
    /// La copia salió, pero otro programa no dejó leer estos.
    BackupWithout(Vec<String>),
    BackupFailed(String),
    Restored,
    /// Quiso jugar con el nombre de quien manda.
    Posed {
        player: String,
        friend: Option<String>,
    },
    Kicked(String),
    Banned(String),
    Pardoned(String),
    /// Se le devolvió lo que llevaba en una copia.
    GaveBack(String),
    Updated(String),
    PackChanged {
        title: String,
        version: String,
    },
}

/// Cómo estaba todo al arrancar, para saber si hace falta reiniciar.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Launched {
    pub port: u16,
    pub properties: BTreeMap<String, String>,
    pub memory: u32,
    pub advanced: Advanced,
    pub addons: Vec<String>,
    /// Los mismos, por su nombre para los demás.
    pub keys: BTreeSet<String>,
}

/// Lo que abre un mod en un puerto propio: el chat de voz o el mapa.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Side {
    pub name: String,
    pub page: bool,
}

pub(crate) struct State {
    pub record: Arc<Record>,
    pub phase: Phase,
    pub since: Option<NaiveDateTime>,
    pub lines: VecDeque<Line>,
    pub count: u64,
    pub players: Vec<Player>,
    /// Quisieron entrar y no están en la lista del juego.
    pub refused: Vec<Player>,
    pub stdin: Option<mpsc::UnboundedSender<String>>,
    pub launched: Option<Launched>,
    /// Un amigo pidió encenderlo, y falta que termine lo que esté haciendo.
    pub called: bool,
    pub usage: Option<Usage>,
    pub backups: Vec<Backup>,
    pub addons: Arc<Vec<Addon>>,
    pub job: Option<Job>,
    pub fall: Fall,
    /// Lo que se comparte además del juego, con su puerto en este PC.
    pub sides: Vec<(Side, u16)>,
    pub events: VecDeque<Event>,
    /// Quién ha jugado, y cuánto.
    pub diary: Diary,
    /// Alguien jugó desde la última copia.
    pub played: bool,
    pub falls: Vec<Instant>,
    pub warned: Option<(NaiveDateTime, i64)>,
    pub backup_tried: Option<NaiveDateTime>,
    /// Por qué no salió la última copia automática.
    pub backup_trouble: Option<String>,
    /// Los que no se dejaron leer la última vez.
    pub missed: Vec<String>,
}

impl State {
    /// El programa del servidor está abierto, y lo que hay en su puerto es suyo.
    pub fn running(&self) -> bool {
        self.launched.is_some() || self.phase == Phase::Orphan
    }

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
    /// Se bloquea siempre antes que `state`.
    pub ranks: Mutex<Ranks>,
    /// Instalar, arrancar, copiar y restaurar no se pisan entre sí.
    pub busy: tokio::sync::Mutex<()>,
    /// Se bloquea siempre antes que `state`.
    pub host: Mutex<Option<Host>>,
    pub hosting: tokio::sync::Mutex<()>,
    pub saved: Notify,
    pub kill: Notify,
    pub running: watch::Sender<bool>,
}

const FILE: &str = "bonfire.json";

impl Server {
    pub fn load(id: String, dir: PathBuf, dirs: &Dirs) -> Result<Server> {
        // Hasta la 0.1 se llamaba de otra manera.
        let (file, before) = (dir.join(FILE), dir.join("fogata.json"));
        if !file.exists() && before.exists() {
            std::fs::rename(&before, &file)?;
        }
        let record: Record = files::read_json(&file)?.with_context(|| format!("Falta {}", file.display()))?;
        let events = files::read_json(&dir.join("actividad.json")).ok().flatten().unwrap_or_default();
        let diary = files::read_json(&dir.join("jugadores.json")).ok().flatten().unwrap_or_default();
        let phase = match record.build {
            Some(_) if record.todo.is_empty() => Phase::Off,
            _ => Phase::NotInstalled(Trouble::new("La instalación quedó a medias", "Vuelve a intentarlo; no se pierde nada.")),
        };
        let backups = backup::list(&dirs.backups(&id));
        Ok(Server {
            id,
            dir,
            state: Mutex::new(State {
                record: Arc::new(record),
                phase,
                since: None,
                lines: VecDeque::new(),
                count: 0,
                players: vec![],
                refused: vec![],
                stdin: None,
                launched: None,
                called: false,
                usage: None,
                backups,
                addons: Arc::default(),
                job: None,
                fall: Fall::default(),
                sides: vec![],
                events,
                diary,
                played: false,
                falls: vec![],
                warned: None,
                backup_tried: None,
                backup_trouble: None,
                missed: vec![],
            }),
            ranks: Default::default(),
            busy: Default::default(),
            host: Default::default(),
            hosting: Default::default(),
            saved: Notify::new(),
            kill: Notify::new(),
            running: watch::Sender::new(false),
        })
    }

    pub fn save_new(dir: &std::path::Path, record: &Record) -> Result<()> {
        std::fs::create_dir_all(dir.join("servidor"))?;
        files::save_json(&dir.join(FILE), record)
    }

    pub fn files(&self) -> PathBuf {
        self.dir.join("servidor")
    }

    /// Donde se prepara otra versión del modpack antes de ponerla.
    pub fn stage(&self) -> PathBuf {
        self.dir.join("nuevo")
    }

    /// Lo que había antes de cambiar el modpack de versión.
    pub fn old(&self) -> PathBuf {
        self.dir.join("anterior")
    }

    /// Lo que llevaba cada jugador antes de devolverle otra cosa.
    pub fn aside(&self) -> PathBuf {
        self.dir.join("jugadores")
    }

    /// La imagen que eligió el usuario para reconocerlo.
    pub fn picture(&self) -> PathBuf {
        self.dir.join("icono.png")
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn record(&self) -> Arc<Record> {
        self.state().record.clone()
    }

    /// Cambia lo que se guarda de este servidor. Si no se puede escribir, sigue como
    /// estaba: la ventana enseñaría algo que se pierde al cerrarla.
    pub fn edit<T>(&self, change: impl FnOnce(&mut Record) -> T) -> Result<T> {
        let mut state = self.state();
        let mut next = Record::clone(&state.record);
        let out = change(&mut next);
        if next != *state.record {
            files::save_json(&self.dir.join(FILE), &next)?;
            state.record = Arc::new(next);
        }
        Ok(out)
    }

    /// Apunta algo que ya pasó. Aunque no se pueda escribir, mientras bonfire siga
    /// abierto es así.
    pub fn mark(&self, change: impl FnOnce(&mut Record)) {
        let mut state = self.state();
        let before = state.record.clone();
        change(Arc::make_mut(&mut state.record));
        if before != state.record {
            let _ = files::save_json(&self.dir.join(FILE), &*state.record);
        }
    }

    pub fn event(&self, what: What) {
        let mut state = self.state();
        state.events.push_front(Event { at: Local::now().naive_local(), what });
        state.events.truncate(EVENTS);
        // Es solo un diario: si no se puede guardar, el servidor sigue.
        let _ = files::save_json(&self.dir.join("actividad.json"), &state.events);
    }

    /// Deja dicho en la consola qué archivos no pasaron, si hubo alguno.
    pub(crate) fn left_out(&self, odd: &[String]) {
        if odd.is_empty() {
            return;
        }
        let few = odd.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        let more = if odd.len() > 5 { "…" } else { "" };
        self.state().push(Level::Warn, &format!("Se quedaron fuera, porque Windows no admite su nombre: {few}{more}"));
    }

    /// Cambia lo que se apunta de quien juega.
    pub fn note(&self, change: impl FnOnce(&mut Diary)) {
        let mut state = self.state();
        change(&mut state.diary);
        // Como la actividad: sin guardarlo, el servidor sigue.
        let _ = files::save_json(&self.dir.join("jugadores.json"), &state.diary);
    }

    pub fn friend_at(&self, ip: &str) -> Option<String> {
        let host = self.host.lock().unwrap();
        host.as_ref()?.friends().into_iter().find(|f| f.ip.to_string() == ip).map(|f| f.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lo que guardaba la 0.1, tal cual.
    #[test]
    fn abre_los_servidores_de_la_version_anterior() {
        let root = std::env::temp_dir().join(format!("bonfire-viejo-{}", std::process::id()));
        let dir = root.join("servidores/isla");
        std::fs::create_dir_all(&dir).unwrap();
        let old = r#"{"name":"Isla","flame":"alma","game":"minecraft","kind":"paper","version":"1.21.11",
            "build":{"label":"69","java":21,"jvm":["-XX:+UseG1GC"]},"port":25565,"memory":2048,"lan":false,"restart":true,
            "settings":{"dormir":1},"owner":{"operator":true},"friends":{"Ana":{"operator":false,"can_start":true}},
            "addons":[{"project":"fALzjamp","title":"Chunky","version":"1.4.40","file":"Chunky.jar","dependency":false}],
            "backups":{"hours":6,"keep":5},"created":"2026-12-21T21:46:05.123"}"#;
        std::fs::write(dir.join("fogata.json"), old).unwrap();
        let server = Server::load("isla".into(), dir.clone(), &Dirs { root: root.clone() }).unwrap();
        let record = server.record();
        assert_eq!((record.name.as_str(), record.world.as_str(), &record.icon), ("Isla", "world", &Icon::Fire));
        assert_eq!(record.land, Land::Bosque, "los de antes siguen donde estaban");
        assert_eq!(record.build.as_ref().unwrap().start, ["-jar", "server.jar"]);
        assert_eq!((record.addons[0].provider, record.addons[0].title.as_str()), (Provider::Modrinth, "Chunky"));
        assert!(record.friends["Ana"].can_start && server.state().phase == Phase::Off);
        assert!(dir.join("bonfire.json").exists() && !dir.join("fogata.json").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn sabe_con_que_mods_se_hizo_cada_copia() {
        let mut record = Record::new("Zombis".into(), "minecraft", "forge", "1.20.1");
        let day = |n: u32| chrono::NaiveDate::from_ymd_opt(2026, 12, n).unwrap().and_hms_opt(12, 0, 0).unwrap();
        // Cada cambio, con su fecha puesta a mano.
        let turn = |record: &mut Record, on: u32, to: Option<u32>, version: &str| {
            record.turn(to);
            record.eras.last_mut().unwrap().until = day(on);
            record.pack.as_mut().unwrap().version = version.into();
        };
        record.pack = Some(PackInfo {
            provider: Provider::CurseForge,
            project: "1".into(),
            slug: String::new(),
            title: "Zombis".into(),
            upload: String::new(),
            version: "v3.3".into(),
            icon: None,
        });
        assert_eq!(record.pack_then(day(1)), None);
        turn(&mut record, 5, None, "v3.4");
        assert_eq!((record.pack_then(day(1)), record.pack_then(day(6))), (Some("v3.3"), None));
        // Volver recupera los de antes, y lo jugado en medio es lo que no encaja.
        turn(&mut record, 7, Some(0), "v3.3");
        assert_eq!((record.pack_then(day(1)), record.pack_then(day(6)), record.pack_then(day(8))), (None, Some("v3.4"), None));
        // Pasar otra vez a la misma versión también vale.
        turn(&mut record, 9, None, "v3.4");
        assert_eq!((record.era, record.pack_then(day(6)), record.pack_then(day(8))), (2, None, Some("v3.3")));
        turn(&mut record, 11, None, "");
        assert_eq!((record.era, record.pack_then(day(10)), record.pack_then(day(12))), (3, Some("v3.4"), None));
    }
}
