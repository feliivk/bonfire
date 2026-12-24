//! A server: what is saved about it and how it is right now.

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
use crate::profile::{Text, Value};
use crate::providers::Provider;
use crate::schedule::Schedule;
use anyhow::{Context, Result};
use chrono::{Local, NaiveDateTime};
use i18n::t;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use tokio::sync::{Notify, mpsc, watch};
use tunnel::Host;

const LINES: usize = 2000;
const EVENTS: usize = 100;

/// What is saved about each server in `bonfire.json`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    pub flame: Flame,
    #[serde(default)]
    pub land: Land,
    #[serde(default)]
    pub icon: Icon,
    /// Empty if it is not in any group.
    #[serde(default)]
    pub group: String,
    pub game: String,
    pub kind: String,
    pub version: String,
    /// The mod loader version, if a specific one is needed.
    #[serde(default)]
    pub loader: Option<String>,
    #[serde(default)]
    pub pack: Option<PackInfo>,
    /// The mods the modpack brought. The rest were added by the user, and they stay even if the
    /// modpack changes version.
    #[serde(default)]
    pub from_pack: BTreeSet<String>,
    /// The user prefers to look after the mods one by one, whatever modpack they are from.
    #[serde(default)]
    pub loose: bool,
    /// How it was before the modpack changed version.
    #[serde(default)]
    pub before: Option<Before>,
    /// Which set of mods it has: each modpack change gets a new number, and going back restores the
    /// previous one.
    #[serde(default)]
    pub era: u32,
    /// The ones it had and until when. They say which mods each backup was made with.
    #[serde(default)]
    pub eras: Vec<Era>,
    /// Empty until the installation finishes.
    pub build: Option<BuildInfo>,
    /// What is left to finish setting it up.
    #[serde(default)]
    pub todo: Vec<Task>,
    /// The world folder.
    #[serde(default = "usual_world")]
    pub world: String,
    pub port: u16,
    /// Maximum megabytes of memory.
    pub memory: u32,
    #[serde(default)]
    pub advanced: Advanced,
    /// They can also join from the home network, without an invite.
    #[serde(default)]
    pub lan: bool,
    /// Turn it on again if it crashes.
    #[serde(default)]
    pub restart: bool,
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
    /// The settings already sent through the console.
    #[serde(default)]
    pub applied: BTreeMap<String, Value>,
    #[serde(default)]
    pub owner: Access,
    #[serde(default)]
    pub friends: BTreeMap<String, Access>,
    /// Players who stop being operators the next time it is turned on.
    #[serde(default)]
    pub demote: Vec<String>,
    #[serde(default)]
    pub addons: Vec<Installed>,
    /// Files already looked up on the mod sites and found on none.
    #[serde(default)]
    pub strangers: BTreeSet<String>,
    pub backups: BackupPlan,
    #[serde(default)]
    pub schedule: Option<Schedule>,
    /// The last one it had.
    #[serde(default)]
    pub schedule_before: Option<Schedule>,
    #[serde(default)]
    pub schedule_done: Option<NaiveDateTime>,
    /// The mods the world was last opened with, by the name others know them by. Opening it without
    /// one of them, whatever was its own disappears.
    #[serde(default)]
    pub(crate) opened: BTreeSet<String>,
    /// The backup that already holds what there is now.
    #[serde(default)]
    pub(crate) same: Option<Same>,
    /// If the window closed abruptly, this is how the one left running is found.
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
    /// Whether that mod was brought by its modpack, and not by the user.
    pub fn of_pack(&self, file: &str) -> bool {
        self.pack.is_some() && (self.from_pack.is_empty() || self.from_pack.contains(file))
    }

    /// The modpack version it had at that moment, if the mods were not the current ones. Empty if
    /// it was not known.
    pub fn pack_then(&self, at: NaiveDateTime) -> Option<&str> {
        let then = self.eras.iter().find(|era| era.until > at)?;
        let now = self.pack.as_ref().map(|p| p.version.as_str()).unwrap_or_default();
        let same = then.number == self.era || !now.is_empty() && then.version == now;
        (!same).then_some(then.version.as_str())
    }

    /// Switches to other mods: new ones, or those from an earlier time.
    pub(crate) fn turn(&mut self, to: Option<u32>) {
        let last = self.eras.iter().map(|e| e.number).max().unwrap_or(0).max(self.era);
        let version = self.pack.as_ref().map(|p| p.version.clone()).unwrap_or_default();
        self.eras.push(Era { until: Local::now().naive_local(), number: self.era, version });
        self.era = to.unwrap_or(last + 1);
    }

    /// A new one with the usual things, missing only what is its own.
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

    /// What is useful elsewhere: without friends, schedule or process.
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

/// A backup and the fingerprint of the files it holds.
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
    /// What Java is told to open.
    #[serde(default = "usual_start")]
    pub start: Vec<String>,
}

pub(crate) fn usual_start() -> Vec<String> {
    vec!["-jar".into(), "server.jar".into()]
}

/// Which modpack it came from.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct PackInfo {
    pub provider: Provider,
    pub project: String,
    pub slug: String,
    pub title: String,
    /// The modpack's version, which is not Minecraft's.
    pub upload: String,
    pub version: String,
    /// The picture from its page.
    #[serde(default)]
    pub icon: Option<String>,
}

impl PackInfo {
    /// The same modpack, even if it is another version. It has a different number on each site, and
    /// the same name.
    pub fn is(&self, other: &PackInfo) -> bool {
        (self.provider, &self.project) == (other.provider, &other.project) || self.title.eq_ignore_ascii_case(&other.title)
    }
}

/// A server just before changing its modpack version. The files from then wait in [`Server::old`].
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Before {
    pub at: NaiveDateTime,
    /// The modpack version it had. Empty if it was not known.
    pub version: String,
    /// The backup made at that moment.
    pub copy: String,
    /// It is being returned to: its world goes with the mods from then, so both arrive or neither
    /// does.
    #[serde(default)]
    pub(crate) back: bool,
}

/// A step in setting up the server. They are noted down before starting and each is deleted as it
/// finishes, so a cut halfway loses nothing.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Task {
    /// Copy a world from this PC.
    World(PathBuf),
    /// Copy a server from this PC, with its world or without it.
    Folder { from: PathBuf, world: bool },
    /// Set up what a file brings: a server or a modpack.
    Archive(PathBuf),
    /// Download the modpack `pack` names.
    Pack,
}

/// What someone who knows what they are doing changes. Empty, bonfire decides.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Advanced {
    /// The Java program, if it is not the one bonfire picks.
    pub java: Option<PathBuf>,
    /// Replaces the recommended Java options.
    pub jvm: Option<String>,
    /// Replaces what Java opens, such as `-jar server.jar`.
    pub start: Option<String>,
    /// Added at the end.
    pub args: String,
    /// Lines of `server.properties` changed by hand.
    pub properties: BTreeMap<String, String>,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Access {
    pub operator: bool,
    #[serde(default)]
    pub can_start: bool,
    /// Which account they join the game with.
    #[serde(default)]
    pub player: Option<String>,
    /// Another one they joined with later. The operator permission belongs to the first until both
    /// are said to be theirs.
    #[serde(default)]
    pub pending: Option<String>,
    /// The game's file already says they are an operator. Without account checks it is not used:
    /// there the permission does not last.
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
    /// With what it is doing at that moment.
    Starting(String),
    On,
    Stopping,
    Crashed(Trouble),
    /// It was left running from another time and cannot be handled, only turned off.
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
    /// If it is because of its mods and it is known which.
    pub fix: Option<Fix>,
    /// The world could not be saved before opening it. It is possible to go on without the backup.
    pub unsaved: bool,
}

impl Trouble {
    pub fn new(title: &str, help: impl Into<String>) -> Trouble {
        Trouble { title: title.into(), help: help.into(), fix: None, unsaved: false }
    }
}

/// A long task with its progress.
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
    /// Someone on the home network.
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
    /// From 0 to 100, counting all cores.
    pub cpu: f32,
}

/// What happened, to tell on the server's front page.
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
    /// It would not finish turning off, and had to be closed.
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
    /// The backup worked, but another program did not allow reading these.
    BackupWithout(Vec<String>),
    BackupFailed(String),
    Restored,
    /// Tried to play under the name of whoever is in charge.
    Posed {
        player: String,
        friend: Option<String>,
    },
    Kicked(String),
    Banned(String),
    Pardoned(String),
    /// What they were carrying was returned from a backup.
    GaveBack(String),
    Updated(String),
    PackChanged {
        title: String,
        version: String,
    },
}

/// How everything was at startup, to know whether a restart is needed.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Launched {
    pub port: u16,
    pub properties: BTreeMap<String, String>,
    pub memory: u32,
    pub advanced: Advanced,
    pub addons: Vec<String>,
    /// The same ones, by the name others know them by.
    pub keys: BTreeSet<String>,
}

/// What a mod opens on a port of its own: voice chat or the map.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Side {
    pub name: Text,
    pub page: bool,
}

pub(crate) struct State {
    pub record: Arc<Record>,
    pub phase: Phase,
    pub since: Option<NaiveDateTime>,
    pub lines: VecDeque<Line>,
    pub count: u64,
    /// Which of those lines is the last error the program gave since it was opened. The rest may be
    /// from another time, or bonfire's own.
    pub said: u64,
    pub players: Vec<Player>,
    /// They tried to join and are not on the game's list.
    pub refused: Vec<Player>,
    pub stdin: Option<mpsc::UnboundedSender<String>>,
    pub launched: Option<Launched>,
    /// A friend asked to turn it on, and whatever it is doing has to finish.
    pub called: bool,
    pub usage: Option<Usage>,
    pub backups: Vec<Backup>,
    pub addons: Arc<Vec<Addon>>,
    pub job: Option<Job>,
    pub fall: Fall,
    /// What is shared besides the game, with its port on this PC.
    pub sides: Vec<(Side, u16)>,
    /// The ports of its pages that were someone else's when it turned on. They are not shared.
    pub taken: Vec<u16>,
    pub events: VecDeque<Event>,
    /// Who has played, and how much.
    pub diary: Diary,
    /// Someone played since the last backup.
    pub played: bool,
    pub falls: Vec<Instant>,
    pub warned: Option<(NaiveDateTime, i64)>,
    pub backup_tried: Option<NaiveDateTime>,
    /// Why the last automatic backup failed.
    pub backup_trouble: Option<String>,
    /// The ones that could not be read last time.
    pub missed: Vec<String>,
}

impl State {
    /// The server program is open, and what is on its port is its own.
    pub fn running(&self) -> bool {
        self.launched.is_some() || self.phase == Phase::Orphan
    }

    /// Whether that is shared from there. Voice and pages do not get in each other's way: one is UDP
    /// and the other TCP.
    pub fn shares(&self, side: &Side, number: u16) -> bool {
        self.sides.iter().any(|(other, n)| (other.page, *n) == (side.page, number))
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
    /// Always locked before `state`.
    pub ranks: Mutex<Ranks>,
    /// Installing, starting, backing up and restoring do not step on each other.
    pub busy: tokio::sync::Mutex<()>,
    /// Always locked before `state`.
    pub host: Mutex<Option<Host>>,
    pub hosting: tokio::sync::Mutex<()>,
    pub saved: Notify,
    pub kill: Notify,
    pub running: watch::Sender<bool>,
}

const FILE: &str = "bonfire.json";

impl Server {
    pub fn load(id: String, dir: PathBuf, dirs: &Dirs) -> Result<Server> {
        // Up to 0.1 it was called something else.
        let (file, before) = (dir.join(FILE), dir.join("fogata.json"));
        if !file.exists() && before.exists() {
            std::fs::rename(&before, &file)?;
        }
        let record: Record = files::read_json(&file)?.with_context(|| t!("{path} is missing", path = file.display()))?;
        let events = files::read_json(&dir.join("actividad.json")).ok().flatten().unwrap_or_default();
        let diary = files::read_json(&dir.join("jugadores.json")).ok().flatten().unwrap_or_default();
        let phase = match record.build {
            Some(_) if record.todo.is_empty() => Phase::Off,
            _ => Phase::NotInstalled(Trouble::new(t!("The installation was left half done"), t!("Try again; nothing is lost."))),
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
                said: 0,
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
                taken: vec![],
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

    /// Where another version of the modpack is prepared before putting it in.
    pub fn stage(&self) -> PathBuf {
        self.dir.join("nuevo")
    }

    /// What there was before the modpack changed version.
    pub fn old(&self) -> PathBuf {
        self.dir.join("anterior")
    }

    /// What each player was carrying before something else was returned to them.
    pub fn aside(&self) -> PathBuf {
        self.dir.join("jugadores")
    }

    /// The image the user chose to recognize it.
    pub fn picture(&self) -> PathBuf {
        self.dir.join("icono.png")
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn record(&self) -> Arc<Record> {
        self.state().record.clone()
    }

    /// Changes what is saved about this server. If it cannot be written, it stays as it was: the
    /// window would show something that is lost on closing it.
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

    /// Notes something that already happened. Even if it cannot be written, as long as bonfire
    /// stays open it is so.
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
        // It is only a log: if it cannot be saved, the server carries on.
        let _ = files::save_json(&self.dir.join("actividad.json"), &state.events);
    }

    /// Leaves in the console which files did not make it, if any.
    pub(crate) fn left_out(&self, odd: &[String]) {
        if odd.is_empty() {
            return;
        }
        let few = odd.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        let more = if odd.len() > 5 { "…" } else { "" };
        self.state().push(Level::Warn, &t!("They were left out, because Windows doesn't accept their name: {few}{more}"));
    }

    /// Changes what is noted about players.
    pub fn note(&self, change: impl FnOnce(&mut Diary)) {
        let mut state = self.state();
        change(&mut state.diary);
        // Like the activity: without saving it, the server carries on.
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

    /// What 0.1 saved, as is.
    #[test]
    fn opens_the_previous_version_servers() {
        let root = std::env::temp_dir().join(format!("bonfire-old-{}", std::process::id()));
        let dir = root.join("servidores/island");
        std::fs::create_dir_all(&dir).unwrap();
        let old = r#"{"name":"Island","flame":"alma","game":"minecraft","kind":"paper","version":"1.21.11",
            "build":{"label":"69","java":21,"jvm":["-XX:+UseG1GC"]},"port":25565,"memory":2048,"lan":false,"restart":true,
            "settings":{"dormir":1},"owner":{"operator":true},"friends":{"Ana":{"operator":false,"can_start":true}},
            "addons":[{"project":"fALzjamp","title":"Chunky","version":"1.4.40","file":"Chunky.jar","dependency":false}],
            "backups":{"hours":6,"keep":5},"created":"2026-12-21T21:46:05.123"}"#;
        std::fs::write(dir.join("fogata.json"), old).unwrap();
        let server = Server::load("island".into(), dir.clone(), &Dirs { root: root.clone() }).unwrap();
        let record = server.record();
        assert_eq!((record.name.as_str(), record.world.as_str(), &record.icon), ("Island", "world", &Icon::Fire));
        assert_eq!(record.land, Land::Forest, "the earlier ones are still where they were");
        assert_eq!(record.build.as_ref().unwrap().start, ["-jar", "server.jar"]);
        assert_eq!((record.addons[0].provider, record.addons[0].title.as_str()), (Provider::Modrinth, "Chunky"));
        assert!(record.friends["Ana"].can_start && server.state().phase == Phase::Off);
        assert!(dir.join("bonfire.json").exists() && !dir.join("fogata.json").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn knows_which_mods_each_backup_was_made_with() {
        let mut record = Record::new("Zombies".into(), "minecraft", "forge", "1.20.1");
        let day = |n: u32| chrono::NaiveDate::from_ymd_opt(2026, 12, n).unwrap().and_hms_opt(12, 0, 0).unwrap();
        // Each change, with its date set by hand.
        let turn = |record: &mut Record, on: u32, to: Option<u32>, version: &str| {
            record.turn(to);
            record.eras.last_mut().unwrap().until = day(on);
            record.pack.as_mut().unwrap().version = version.into();
        };
        record.pack = Some(PackInfo {
            provider: Provider::CurseForge,
            project: "1".into(),
            slug: String::new(),
            title: "Zombies".into(),
            upload: String::new(),
            version: "v3.3".into(),
            icon: None,
        });
        assert_eq!(record.pack_then(day(1)), None);
        turn(&mut record, 5, None, "v3.4");
        assert_eq!((record.pack_then(day(1)), record.pack_then(day(6))), (Some("v3.3"), None));
        // Going back restores the previous ones, and what was played in between is what does not
        // fit.
        turn(&mut record, 7, Some(0), "v3.3");
        assert_eq!((record.pack_then(day(1)), record.pack_then(day(6)), record.pack_then(day(8))), (None, Some("v3.4"), None));
        // Moving to the same version again also works.
        turn(&mut record, 9, None, "v3.4");
        assert_eq!((record.era, record.pack_then(day(6)), record.pack_then(day(8))), (2, None, Some("v3.3")));
        turn(&mut record, 11, None, "");
        assert_eq!((record.era, record.pack_then(day(10)), record.pack_then(day(12))), (3, Some("v3.4"), None));
    }
}
