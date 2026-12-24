//! A game's profile: how it is installed, started and adjusted. It is a TOML file, so adding a game
//! does not require touching the program.

use crate::properties::told;
use crate::version::Version;
use anyhow::{Context, Result, anyhow, bail, ensure};
use i18n::t;
use regex_lite::Regex;
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Deref;
use tunnel::{Port, Proto};

/// A text of the profile that people read. The file has it in English, and it comes out
/// in the language in use: nobody has to remember to translate it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Text(String);

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        i18n::tr(&self.0)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self)
    }
}

impl<S: Into<String>> From<S> for Text {
    fn from(text: S) -> Text {
        Text(text.into())
    }
}

/// An order that also says something to whoever receives it: `{player}` and `{why}`.
#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Farewell {
    order: String,
    why: Text,
}

impl Farewell {
    /// Only the player is missing.
    pub fn order(&self) -> String {
        self.order.replace("{why}", &self.why)
    }
}

#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Ports that are shared, such as `tcp:25565`. The first is the game's.
    #[serde(deserialize_with = "ports")]
    pub ports: Vec<Port>,
    /// The ones some mods open on their own.
    #[serde(default)]
    pub side_ports: Vec<SidePort>,
    /// What the friend does inside the game to join.
    pub join_steps: Vec<Text>,
    /// What phrase makes a server show up on its own in the game open on this PC.
    pub announce: Option<Announce>,
    /// The programs it is opened with, as they are called in the Start menu.
    #[serde(default)]
    pub launchers: Vec<String>,
    pub terms: Option<Terms>,
    /// Where worlds that already exist on the PC can be brought from.
    pub import: Option<Import>,
    /// What is turned on to start with for a map made by someone else.
    #[serde(default)]
    pub map_settings: BTreeMap<String, Value>,
    pub launch: Launch,
    pub log: LogRules,
    pub properties: Option<Properties>,
    /// 64×64 image the game shows next to the server.
    pub icon: Option<String>,
    pub backup: BackupRules,
    /// The files with who can join and who is in charge. They belong to this server and to now:
    /// they neither go in backups nor pass to another one.
    #[serde(default)]
    pub people: Vec<String>,
    pub operator: Option<Operator>,
    pub players: Option<Players>,
    pub allowlist: Option<Allowlist>,
    pub kinds: Vec<Kind>,
    pub groups: Vec<Group>,
    pub settings: Vec<Setting>,
    pub templates: Vec<Template>,
    #[serde(default)]
    pub problems: Vec<Problem>,
}

/// An extra port a mod opens, such as the voice chat one.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SidePort {
    /// What goes through it, to tell people.
    pub name: Text,
    pub proto: Proto,
    /// The mods or plugins that open it. Their file stays when they are removed, and later there
    /// may be something else on that number.
    pub mods: Vec<String>,
    /// The files where the mod may save the number.
    pub files: Vec<String>,
    /// The line that says it, with the group `port`. Zero or less is the game's.
    pub line: Pattern,
    /// It is a page opened in the browser.
    #[serde(default)]
    pub page: bool,
}

/// What the game listens to in order to know there is a server at home.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Announce {
    pub port: u16,
    /// With `{name}` and `{port}`.
    pub say: String,
}

/// Terms the user accepts themselves before creating the server.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    pub label: Text,
    pub url: String,
    pub file: String,
    pub content: String,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Import {
    Minecraft,
}

/// A variant of the server, for example Paper or Fabric.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Kind {
    pub id: String,
    pub name: Text,
    pub summary: Text,
    pub source: Source,
    /// Below this version it is not offered.
    pub oldest: String,
    pub addons: Option<Addons>,
    /// With this in the console everything is saved. Some mods leave the program open forever; if
    /// it then goes silent, bonfire closes it. Not set on those that keep writing to disk later,
    /// such as Paper. Minecraft stopped saying it in 26.3: there it is given more time.
    pub saved: Option<Pattern>,
    pub shouts: Option<Shouts>,
    /// Not offered when creating a new one; only shows up when importing.
    #[serde(default)]
    pub hidden: bool,
}

/// This type announces the server to the whole home on its own, even if it cannot be joined from
/// there. Here it says where that is turned off.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Shouts {
    /// With `{world}`. If none exists, the last one is written.
    pub files: Vec<String>,
    pub key: String,
    /// That new file, with `{value}`. The game adds whatever is missing.
    pub new: Option<String>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Paper,
    Mojang,
    Fabric,
    Forge,
    NeoForge,
    /// The user brought it: it is neither downloaded nor updated.
    Own,
}

impl Source {
    /// Whoever joins may need mods too.
    pub fn modded(self) -> bool {
        matches!(self, Source::Fabric | Source::Forge | Source::NeoForge)
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Addons {
    /// "Plugins" or "Mods".
    pub title: Text,
    pub one: Text,
    pub folder: String,
    /// What this is called on Modrinth.
    pub project_type: String,
    pub loaders: Vec<String>,
    pub curseforge: Option<CurseForge>,
    /// The platform on Hangar.
    pub hangar: Option<String>,
}

impl Addons {
    /// Mods, and not plugins.
    pub fn mods(&self) -> bool {
        self.project_type == "mod"
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CurseForge {
    /// The section of its page.
    pub class: String,
    /// The number its search calls each mod loader by.
    pub loader: Option<u32>,
}

#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    /// On startup `{java}`, `{memory}`, `{temp}`, `{jvm}`, `{start}` and `{args}` are replaced. The
    /// last three can be several words.
    pub command: Vec<String>,
    pub stop: String,
    pub stop_seconds: u64,
    /// Message for everyone who is playing.
    pub say: Option<String>,
    /// What the game requires in front of a command and the console does not.
    #[serde(default)]
    pub strip: String,
    /// What can also be said on opening it, and bonfire decides.
    #[serde(default)]
    pub ours: Ours,
}

/// With another port nobody would get in, and with another world the backups would save the wrong
/// one.
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Ours {
    pub port: Vec<String>,
    pub address: Vec<String>,
    pub world: Vec<String>,
    /// The worlds folder.
    pub worlds: Vec<String>,
}

/// What was said about that in a command written by someone else.
#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct Said {
    /// Just as it was.
    pub words: Vec<String>,
    pub world: Option<String>,
    pub worlds: Option<String>,
    pub port: Option<String>,
}

impl Ours {
    /// Separates what bonfire decides from the rest of the words.
    pub(crate) fn part(&self, words: Vec<String>) -> (Vec<String>, Said) {
        let (mut rest, mut said) = (vec![], Said::default());
        let mut words = words.into_iter().peekable();
        while let Some(word) = words.next() {
            let (name, joined) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (word.as_str(), None),
            };
            let is = |names: &[String]| names.iter().any(|n| n == name);
            let place = match () {
                () if is(&self.world) => Some(&mut said.world),
                () if is(&self.worlds) => Some(&mut said.worlds),
                () if is(&self.port) => Some(&mut said.port),
                () if is(&self.address) => None,
                () => {
                    rest.push(word);
                    continue;
                }
            };
            let next = || words.next_if(|next| !next.starts_with('-'));
            let value = joined.or_else(next);
            said.words.push(word.clone());
            said.words.extend(value.clone().filter(|_| !word.contains('=')));
            if let Some(place) = place {
                *place = value;
            }
        }
        (rest, said)
    }
}

#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct LogRules {
    /// Separates the time and level from the text. `trace` is what is put in front of each line of
    /// an error that Java wrote on its own.
    pub line: Pattern,
    pub ready: Pattern,
    pub joined: Pattern,
    pub left: Pattern,
    /// Says that it broke and is not going to carry on.
    pub broken: Pattern,
    /// What broke it, in the lines after: its text goes in `cause`.
    pub cause: Pattern,
    /// It starts closing.
    pub closing: Pattern,
    /// A mod that breaks on startup: `mod` is its internal name and `name`, the one it shows.
    #[serde(default)]
    pub fails: Vec<Pattern>,
    /// A mod that cannot find another: `needs` is the missing one.
    #[serde(default)]
    pub lacks: Vec<Pattern>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// What is shown while it starts.
#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub pattern: Pattern,
    pub text: Text,
}

#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Properties {
    pub file: String,
    /// What bonfire always writes: `{port}`, `{address}` and `{name}`.
    pub fixed: BTreeMap<String, String>,
    /// The one that says whether it checks whose each account is.
    pub accounts: Option<String>,
    /// The ones that can be explained. The rest are shown with their name.
    #[serde(default)]
    pub known: Vec<Known>,
}

/// A property of the file that has no setting of its own.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Known {
    pub key: String,
    pub label: Text,
    #[serde(default)]
    pub help: Text,
    #[serde(flatten)]
    pub input: Input,
    pub default: Value,
    /// A password: it is not shown.
    #[serde(default)]
    pub secret: bool,
    pub from: Option<String>,
    pub until: Option<String>,
}

/// A line of the properties file, ready to be drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    pub key: String,
    pub label: Option<String>,
    pub help: String,
    pub input: Input,
    pub value: Value,
    pub secret: bool,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct BackupRules {
    /// Paths inside the server folder that are not copied because they get downloaded or created
    /// again.
    pub exclude: Vec<String>,
    /// What cannot be missing, inside the world. Without another file, the backup is good.
    pub vital: Vec<String>,
    pub before: Vec<String>,
    pub saved: Pattern,
    pub after: Vec<String>,
}

#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Operator {
    pub grant: String,
    pub revoke: String,
    /// For kicking whoever uses the name of someone in charge.
    pub taken: Farewell,
    /// A JSON with each one's `name`.
    pub file: String,
}

/// Who has played, how to kick them and where the game keeps each one's things.
#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Players {
    pub kick: Farewell,
    /// The same, while their things are being given back.
    pub hold: Farewell,
    pub ban: Farewell,
    pub pardon: String,
    /// A JSON with each banned one's `name`.
    pub banned: String,
    /// Where it says which account each name is.
    pub names: Vec<String>,
    /// What each one carries, with `{world}` and `{id}`. The first one that exists counts.
    pub things: Vec<String>,
    /// What they have done, with how long they have played.
    pub stats: Vec<String>,
    /// What does not change on giving someone back what they were carrying.
    pub stays: Vec<String>,
    /// Where they are. Does not change either, if they are still alive.
    pub place: Vec<String>,
}

/// The game's own list of who can join.
#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Allowlist {
    /// The setting that turns it on.
    pub setting: String,
    /// A JSON with each one's `name`.
    pub file: String,
    pub add: String,
    pub remove: String,
    /// It left someone out for not being on it: `player` and, if shown, `ip`.
    pub refused: Pattern,
    /// There is no account with that name.
    pub unknown: Pattern,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub name: Text,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Setting {
    pub key: String,
    pub group: String,
    pub label: Text,
    pub help: Text,
    #[serde(flatten)]
    pub input: Input,
    pub default: Value,
    /// Only counts when the world is created; it cannot be changed afterwards.
    #[serde(default)]
    pub creation: bool,
    /// Also asked when creating a world, even if it can be changed later.
    #[serde(default)]
    pub asked: bool,
    pub targets: Vec<Target>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Input {
    Toggle,
    Choice {
        options: Vec<(String, Text)>,
    },
    Number {
        min: i64,
        max: i64,
        #[serde(default)]
        unit: Text,
    },
    Text {
        max: usize,
    },
}

/// Where a setting is stored, which changes with the game version.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub from: Option<String>,
    pub until: Option<String>,
    /// Key in the properties file. Read on startup.
    pub property: Option<String>,
    /// Command that changes it without restarting.
    pub command: Option<String>,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct Template {
    pub id: String,
    pub name: Text,
    #[serde(default)]
    pub summary: Text,
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
}

/// A known failure and what can be done.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Problem {
    pub pattern: Pattern,
    pub title: Text,
    pub help: Text,
    /// After this the server closes even if it was already on, and does so saving everything, as if
    /// someone had turned it off.
    #[serde(default)]
    pub closes: bool,
    /// A mod causes it without saying which.
    #[serde(default)]
    pub mods: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Text(String),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Bool(v) => v.fmt(f),
            Value::Int(v) => v.fmt(f),
            Value::Text(v) => v.fmt(f),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Pattern(pub Regex);

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_str() == other.0.as_str()
    }
}

impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Regex::new(&String::deserialize(d)?).map(Pattern).map_err(D::Error::custom)
    }
}

fn ports<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Port>, D::Error> {
    Vec::<String>::deserialize(d)?.iter().map(|t| t.parse().map_err(D::Error::custom)).collect()
}

impl Input {
    pub fn accepts(&self, value: &Value) -> bool {
        match (self, value) {
            (Input::Toggle, Value::Bool(_)) => true,
            (Input::Choice { options }, Value::Text(v)) => options.iter().any(|(id, _)| id == v),
            (Input::Number { min, max, .. }, Value::Int(v)) => (min..=max).contains(&v),
            // A line break would slip another command into the server console.
            (Input::Text { max }, Value::Text(v)) => v.chars().count() <= *max && !v.contains(char::is_control),
            _ => false,
        }
    }

    /// Understands a value written in a file. `None` if it does not fit.
    pub fn read(&self, text: &str) -> Option<Value> {
        let value = match self {
            Input::Toggle => Value::Bool(text.trim().to_ascii_lowercase().parse().ok()?),
            Input::Number { .. } => Value::Int(text.trim().parse().ok()?),
            Input::Choice { .. } | Input::Text { .. } => Value::Text(text.into()),
        };
        self.accepts(&value).then_some(value)
    }

    /// The control that best suits a value nothing is known about.
    fn guess(text: &str) -> Input {
        match text {
            "true" | "false" => Input::Toggle,
            _ if text.parse::<i64>().is_ok() => Input::Number { min: i64::MIN, max: i64::MAX, unit: Text::default() },
            _ => Input::Text { max: 2000 },
        }
    }
}

impl Target {
    fn text(&self, value: &Value) -> String {
        let plain = value.to_string();
        self.values.get(&plain).cloned().unwrap_or(plain)
    }

    /// The opposite of [`Target::text`].
    fn plain<'a>(&'a self, text: &'a str) -> &'a str {
        self.values.iter().find(|(_, v)| *v == text).map_or(text, |(plain, _)| plain)
    }

    pub fn command(&self, value: &Value) -> Option<String> {
        self.command.as_ref().map(|c| c.replace("{}", &self.text(value)))
    }
}

impl Setting {
    pub fn target(&self, version: &str) -> Option<&Target> {
        let version = Version::parse(version)?;
        self.targets.iter().find(|t| version.within(t.from.as_deref(), t.until.as_deref()))
    }

    pub fn check(&self, value: &Value) -> Result<()> {
        ensure!(self.input.accepts(value), t!("“{value}” is not valid for {label}.", label = self.label));
        Ok(())
    }
}

impl Profile {
    pub fn parse(text: &str) -> Result<Profile> {
        let mut profile: Profile = toml::from_str(text).map_err(|e| {
            let line = 1 + e.span().map_or(0, |s| text[..s.start].matches('\n').count());
            anyhow!("line {line}: {}", e.message())
        })?;
        profile.check().with_context(|| format!("the profile {:?} has a mistake", profile.id))?;
        // Text that starts written, such as the one of the server list, is read as well.
        for setting in &mut profile.settings {
            if let (Input::Text { .. }, Value::Text(text)) = (&setting.input, &mut setting.default) {
                *text = i18n::tr(text).into();
            }
        }
        Ok(profile)
    }

    fn check(&self) -> Result<()> {
        let mut keys = BTreeSet::new();
        for s in &self.settings {
            ensure!(keys.insert(&s.key), "the setting {:?} is there twice", s.key);
            ensure!(self.groups.iter().any(|g| g.id == s.group), "there is no group {:?}", s.group);
            s.check(&s.default)?;
        }
        for t in &self.templates {
            for (key, value) in &t.settings {
                self.setting(key).with_context(|| format!("the template {:?} uses {key:?}", t.id))?.check(value)?;
            }
        }
        for (key, value) in &self.map_settings {
            self.setting(key).with_context(|| format!("maps use {key:?}"))?.check(value)?;
        }
        for kind in &self.kinds {
            ensure!(Version::parse(&kind.oldest).is_some(), "{:?} is not a version", kind.oldest);
        }
        ensure!(!self.ports.is_empty() && !self.kinds.is_empty() && !self.templates.is_empty(), "there is something missing");
        if let Some(list) = &self.allowlist {
            ensure!(keys.contains(&list.setting), "there is no setting {:?}", list.setting);
        }
        Ok(())
    }

    /// What does not go in a backup and, on going back to it, stays as it is.
    pub(crate) fn uncopied(&self) -> Vec<String> {
        [&self.backup.exclude[..], &self.people].concat()
    }

    pub fn setting(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.key == key)
    }

    pub fn kind(&self, id: &str) -> Result<&Kind> {
        match self.kinds.iter().find(|k| k.id == id) {
            Some(kind) => Ok(kind),
            None => bail!(t!("{name} doesn't have the type “{id}”.", name = self.name)),
        }
    }

    pub fn value<'a>(&self, setting: &'a Setting, chosen: &'a BTreeMap<String, Value>) -> &'a Value {
        chosen.get(&setting.key).filter(|v| setting.check(v).is_ok()).unwrap_or(&setting.default)
    }

    /// The settings that in that version are a line of the file.
    fn lined<'a, 'v>(&'a self, version: &'v str) -> impl Iterator<Item = (&'a Setting, &'a Target, &'a String)> + use<'a, 'v> {
        self.settings.iter().filter_map(move |s| {
            let target = s.target(version)?;
            Some((s, target, target.property.as_ref()?))
        })
    }

    /// What the server's properties file must say. `own` is what the user changed by hand and it
    /// wins over the settings.
    pub fn properties(
        &self,
        version: &str,
        chosen: &BTreeMap<String, Value>,
        own: &BTreeMap<String, String>,
        facts: &Facts,
    ) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> =
            self.lined(version).map(|(s, t, key)| (key.clone(), t.text(self.value(s, chosen)))).collect();
        out.extend(own.clone());
        for (key, value) in self.properties.iter().flat_map(|p| &p.fixed) {
            out.insert(key.clone(), facts.fill(value));
        }
        out
    }

    /// Distributes what a file already said: what has a setting, to its setting; what does not fit
    /// in it, to the properties just as it was.
    pub fn adopt(&self, version: &str, lines: &[(String, String)]) -> (BTreeMap<String, Value>, BTreeMap<String, String>) {
        let (mut settings, mut own) = (BTreeMap::new(), BTreeMap::new());
        for (setting, target, key) in self.lined(version) {
            let Some(text) = told(lines, key) else { continue };
            match setting.input.read(target.plain(text)) {
                Some(value) => _ = settings.insert(setting.key.clone(), value),
                None => _ = own.insert(key.clone(), text.to_string()),
            }
        }
        (settings, own)
    }

    /// The rules a world already had, so as not to show the factory ones.
    pub fn adopt_rules(&self, version: &str, rules: &BTreeMap<String, String>) -> BTreeMap<String, Value> {
        let find = |s: &Setting| {
            let target = s.target(version).filter(|t| t.property.is_none())?;
            let rule = target.command.as_ref()?.strip_prefix("gamerule ")?.strip_suffix(" {}")?;
            s.input.read(target.plain(rules.get(rule)?))
        };
        self.settings.iter().filter_map(|s| Some((s.key.clone(), find(s)?))).collect()
    }

    /// The setting that writes that line, if there is one, and its value for that text.
    pub fn owner_of(&self, version: &str, key: &str) -> Option<&Setting> {
        self.lined(version).find(|(_, _, k)| *k == key).map(|(s, ..)| s)
    }

    /// The whole file for editing: what it already has, what the settings write and what is known
    /// to exist in that version.
    pub fn listing(&self, version: &str, file: &[(String, String)], now: &BTreeMap<String, String>) -> Vec<Property> {
        let Some(rules) = &self.properties else { return vec![] };
        let fits = |k: &Known| Version::parse(version).is_some_and(|v| v.within(k.from.as_deref(), k.until.as_deref()));
        let mut keys: Vec<&String> = file.iter().map(|(k, _)| k).chain(now.keys()).collect();
        keys.extend(rules.known.iter().filter(|k| fits(k)).map(|k| &k.key));
        keys.sort();
        keys.dedup();
        let one = |key: &String| {
            let written = now.get(key).cloned().or_else(|| told(file, key).map(String::from));
            let known = rules.known.iter().find(|k| k.key == *key);
            let owner = self.owner_of(version, key);
            let (label, help, input) = match (owner, known) {
                (Some(s), _) => (Some(&s.label), &*s.help, Some(&s.input)),
                (_, Some(k)) => (Some(&k.label), &*k.help, Some(&k.input)),
                _ => (None, "", None),
            };
            let text = written.or_else(|| known.map(|k| k.default.to_string())).unwrap_or_default();
            // A value that does not fit its control is shown as it is.
            let read = |i: &Input| {
                let plain = match owner.and_then(|s| s.target(version)) {
                    Some(target) => target.plain(&text),
                    None => text.as_str(),
                };
                Some((i.clone(), i.read(plain)?))
            };
            let (input, value) = input.and_then(read).unwrap_or_else(|| {
                let input = Input::guess(&text);
                let value = input.read(&text).unwrap_or(Value::Text(text.clone()));
                (input, value)
            });
            Property {
                key: key.clone(),
                label: label.map(|l| l.to_string()),
                help: help.into(),
                input,
                value,
                secret: known.is_some_and(|k| k.secret),
            }
        };
        keys.into_iter().filter(|k| !rules.fixed.contains_key(*k)).map(one).collect()
    }

    /// Commands for the settings that are not in the properties file and changed since last time.
    /// Those touched inside the game are respected. Returns the key, the value and the command.
    pub fn commands(
        &self,
        version: &str,
        chosen: &BTreeMap<String, Value>,
        applied: &BTreeMap<String, Value>,
    ) -> Vec<(String, Value, String)> {
        let mut out = vec![];
        for setting in &self.settings {
            let Some(target) = setting.target(version).filter(|t| t.property.is_none()) else {
                continue;
            };
            let value = self.value(setting, chosen);
            if applied.get(&setting.key).unwrap_or(&setting.default) != value
                && let Some(command) = target.command(value)
            {
                out.push((setting.key.clone(), value.clone(), command));
            }
        }
        out
    }
}

/// What is replaced in the profile's fixed values.
pub struct Facts<'a> {
    pub port: u16,
    pub address: &'a str,
    pub name: &'a str,
}

impl Facts<'_> {
    fn fill(&self, text: &str) -> String {
        text.replace("{port}", &self.port.to_string()).replace("{address}", self.address).replace("{name}", self.name)
    }
}

pub fn builtin() -> Result<Vec<Profile>> {
    [include_str!("../profiles/minecraft.toml")].into_iter().map(Profile::parse).collect()
}
