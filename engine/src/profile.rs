//! El perfil de un juego: cómo se instala, se arranca y se ajusta. Es un
//! archivo TOML, así que añadir un juego no exige tocar el programa.

use crate::properties::told;
use crate::version::Version;
use anyhow::{Context, Result, anyhow, bail, ensure};
use regex_lite::Regex;
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use tunnel::{Port, Proto};

#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Puertos que se comparten, como `tcp:25565`. El primero es el del juego.
    #[serde(deserialize_with = "ports")]
    pub ports: Vec<Port>,
    /// Los que abren por su cuenta algunos mods.
    #[serde(default)]
    pub side_ports: Vec<SidePort>,
    /// Lo que hace el amigo dentro del juego para entrar.
    pub join_steps: Vec<String>,
    /// Con qué frase sale solo un servidor en el juego abierto en este PC.
    pub announce: Option<Announce>,
    /// Los programas con los que se abre, como se llaman en el menú Inicio.
    #[serde(default)]
    pub launchers: Vec<String>,
    pub terms: Option<Terms>,
    /// De dónde se pueden traer mundos que ya existen en el PC.
    pub import: Option<Import>,
    /// Lo que se enciende de entrada con un mapa hecho por otra persona.
    #[serde(default)]
    pub map_settings: BTreeMap<String, Value>,
    pub launch: Launch,
    pub log: LogRules,
    pub properties: Option<Properties>,
    /// Imagen de 64×64 que el juego muestra junto al servidor.
    pub icon: Option<String>,
    pub backup: BackupRules,
    /// Los archivos con quién puede entrar y quién manda. Son de este servidor y
    /// de ahora: ni van en las copias ni pasan a otro.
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

/// Un puerto de más que abre un mod, como el del chat de voz.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SidePort {
    /// Lo que va por ahí, para contárselo a la gente.
    pub name: String,
    pub proto: Proto,
    /// Los mods o plugins que lo abren. Su archivo se queda al quitarlos, y en ese
    /// número puede haber después otra cosa.
    pub mods: Vec<String>,
    /// Los archivos donde el mod puede guardar el número.
    pub files: Vec<String>,
    /// La línea que lo dice, con el grupo `port`. Cero o menos es el del juego.
    pub line: Pattern,
    /// Es una página que se abre en el navegador.
    #[serde(default)]
    pub page: bool,
}

/// Lo que el juego escucha para saber que hay un servidor en casa.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Announce {
    pub port: u16,
    /// Con `{name}` y `{port}`.
    pub say: String,
}

/// Condiciones que el usuario acepta él mismo antes de crear el servidor.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    pub label: String,
    pub url: String,
    pub file: String,
    pub content: String,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Import {
    Minecraft,
}

/// Una variante del servidor, por ejemplo Paper o Fabric.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Kind {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub source: Source,
    /// Por debajo de esta versión no se ofrece.
    pub oldest: String,
    pub addons: Option<Addons>,
    /// Con esto en la consola ya guardó todo. Algunos mods dejan el programa
    /// abierto para siempre; si después se calla, bonfire lo cierra. No se pone
    /// en los que siguen escribiendo en el disco más tarde, como Paper.
    pub saved: Option<Pattern>,
    pub shouts: Option<Shouts>,
    /// No se ofrece al crear uno nuevo; solo sale al importar.
    #[serde(default)]
    pub hidden: bool,
}

/// Este tipo anuncia el servidor a toda la casa por su cuenta, aunque desde ella
/// no se pueda entrar. Aquí dice dónde se apaga.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Shouts {
    /// Con `{world}`. Si ninguno está, se escribe el último.
    pub files: Vec<String>,
    pub key: String,
    /// Ese archivo nuevo, con `{value}`. El juego le añade lo que falte.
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
    /// Lo trajo el usuario: no se descarga ni se actualiza.
    Own,
}

impl Source {
    /// Quien entra también puede necesitar mods.
    pub fn modded(self) -> bool {
        matches!(self, Source::Fabric | Source::Forge | Source::NeoForge)
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Addons {
    /// «Plugins» o «Mods».
    pub title: String,
    pub one: String,
    pub folder: String,
    /// Cómo se llama esto en Modrinth.
    pub project_type: String,
    pub loaders: Vec<String>,
    pub curseforge: Option<CurseForge>,
    /// La plataforma en Hangar.
    pub hangar: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CurseForge {
    /// La sección de su página.
    pub class: String,
    /// El número con el que su buscador llama a cada cargador de mods.
    pub loader: Option<u32>,
}

#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    /// Al arrancar se sustituyen `{java}`, `{memory}`, `{temp}`, `{jvm}`,
    /// `{start}` y `{args}`. Las tres últimas pueden ser varias palabras.
    pub command: Vec<String>,
    pub stop: String,
    pub stop_seconds: u64,
    /// Mensaje para todos los que están jugando.
    pub say: Option<String>,
    /// Lo que el juego pide delante de una orden y la consola no.
    #[serde(default)]
    pub strip: String,
    /// Lo que también se puede decir al abrirlo, y decide bonfire.
    #[serde(default)]
    pub ours: Ours,
}

/// Con otro puerto no entraría nadie, y con otro mundo las copias guardarían el que
/// no es.
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Ours {
    pub port: Vec<String>,
    pub address: Vec<String>,
    pub world: Vec<String>,
    /// La carpeta de los mundos.
    pub worlds: Vec<String>,
}

/// Lo que se decía de eso en una orden escrita por otra persona.
#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct Said {
    /// Tal como estaba.
    pub words: Vec<String>,
    pub world: Option<String>,
    pub worlds: Option<String>,
    pub port: Option<String>,
}

impl Ours {
    /// Separa lo que decide bonfire del resto de palabras.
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
    /// Separa la hora y el nivel del texto. `trace` es lo que se pone delante de
    /// cada línea de un error que escribió Java por su cuenta.
    pub line: Pattern,
    pub ready: Pattern,
    pub joined: Pattern,
    pub left: Pattern,
    /// Dice que se rompió y ya no va a seguir.
    pub broken: Pattern,
    /// Lo que rompió, en las líneas de después: su texto va en `cause`.
    pub cause: Pattern,
    /// Empieza a cerrarse.
    pub closing: Pattern,
    /// Un mod que se rompe al arrancar: `mod` es su nombre interno y `name`, el
    /// que enseña.
    #[serde(default)]
    pub fails: Vec<Pattern>,
    /// Un mod que no encuentra otro: `needs` es el que falta.
    #[serde(default)]
    pub lacks: Vec<Pattern>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// Lo que se muestra mientras arranca.
#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub pattern: Pattern,
    pub text: String,
}

#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Properties {
    pub file: String,
    /// Lo que bonfire escribe siempre: `{port}`, `{address}` y `{name}`.
    pub fixed: BTreeMap<String, String>,
    /// La que dice si comprueba de quién es cada cuenta.
    pub accounts: Option<String>,
    /// Las que se saben explicar. El resto se muestra con su nombre.
    #[serde(default)]
    pub known: Vec<Known>,
}

/// Una propiedad del archivo que no tiene ajuste propio.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Known {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub help: String,
    #[serde(flatten)]
    pub input: Input,
    pub default: Value,
    /// Una contraseña: no se enseña.
    #[serde(default)]
    pub secret: bool,
    pub from: Option<String>,
    pub until: Option<String>,
}

/// Una línea del archivo de propiedades, lista para dibujarla.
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
    /// Rutas dentro de la carpeta del servidor que no se copian porque se
    /// vuelven a descargar o a crear.
    pub exclude: Vec<String>,
    /// Lo que no puede faltar, dentro del mundo. Sin otro archivo, la copia sirve.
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
    /// Para echar a quien usa el nombre de quien manda.
    pub taken: String,
    /// Un JSON con el `name` de cada uno.
    pub file: String,
}

/// Quién ha jugado, cómo sacarlo y dónde guarda el juego lo de cada uno.
#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Players {
    pub kick: String,
    /// Lo mismo, mientras se le devuelve lo suyo.
    pub hold: String,
    pub ban: String,
    pub pardon: String,
    /// Un JSON con el `name` de cada vetado.
    pub banned: String,
    /// Donde dice qué cuenta es cada nombre.
    pub names: Vec<String>,
    /// Lo que lleva cada uno, con `{world}` y `{id}`. Vale el primero que esté.
    pub things: Vec<String>,
    /// Lo que ha hecho, con el tiempo que lleva jugado.
    pub stats: Vec<String>,
    /// Lo que no cambia al devolverle a alguien lo que llevaba.
    pub stays: Vec<String>,
    /// Dónde está. Tampoco cambia, si sigue con vida.
    pub place: Vec<String>,
}

/// La lista del propio juego con quién puede entrar.
#[derive(Clone, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Allowlist {
    /// El ajuste que la enciende.
    pub setting: String,
    /// Un JSON con el `name` de cada uno.
    pub file: String,
    pub add: String,
    pub remove: String,
    /// Dejó fuera a alguien por no estar: `player` y, si se ve, `ip`.
    pub refused: Pattern,
    /// No hay ninguna cuenta con ese nombre.
    pub unknown: Pattern,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Setting {
    pub key: String,
    pub group: String,
    pub label: String,
    pub help: String,
    #[serde(flatten)]
    pub input: Input,
    pub default: Value,
    /// Solo cuenta al crear el mundo; después no se puede cambiar.
    #[serde(default)]
    pub creation: bool,
    /// Se pregunta también al crear un mundo, aunque se pueda cambiar después.
    #[serde(default)]
    pub asked: bool,
    pub targets: Vec<Target>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Input {
    Toggle,
    Choice {
        options: Vec<(String, String)>,
    },
    Number {
        min: i64,
        max: i64,
        #[serde(default)]
        unit: String,
    },
    Text {
        max: usize,
    },
}

/// Dónde se guarda un ajuste, que cambia según la versión del juego.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub from: Option<String>,
    pub until: Option<String>,
    /// Clave del archivo de propiedades. Se lee al arrancar.
    pub property: Option<String>,
    /// Orden que lo cambia sin reiniciar.
    pub command: Option<String>,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct Template {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
}

/// Un fallo conocido y lo que se puede hacer.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Problem {
    pub pattern: Pattern,
    pub title: String,
    pub help: String,
    /// Después de esto el servidor se cierra aunque ya estuviera encendido, y lo
    /// hace guardando todo, como si alguien lo hubiera apagado.
    #[serde(default)]
    pub closes: bool,
    /// Lo causa un mod sin decir cuál.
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
            // Un salto de línea colaría otra orden en la consola del servidor.
            (Input::Text { max }, Value::Text(v)) => v.chars().count() <= *max && !v.contains(char::is_control),
            _ => false,
        }
    }

    /// Entiende un valor escrito en un archivo. `None` si no encaja.
    pub fn read(&self, text: &str) -> Option<Value> {
        let value = match self {
            Input::Toggle => Value::Bool(text.trim().to_ascii_lowercase().parse().ok()?),
            Input::Number { .. } => Value::Int(text.trim().parse().ok()?),
            Input::Choice { .. } | Input::Text { .. } => Value::Text(text.into()),
        };
        self.accepts(&value).then_some(value)
    }

    /// El control que mejor le va a un valor del que no se sabe nada.
    fn guess(text: &str) -> Input {
        match text {
            "true" | "false" => Input::Toggle,
            _ if text.parse::<i64>().is_ok() => Input::Number { min: i64::MIN, max: i64::MAX, unit: String::new() },
            _ => Input::Text { max: 2000 },
        }
    }
}

impl Target {
    fn text(&self, value: &Value) -> String {
        let plain = value.to_string();
        self.values.get(&plain).cloned().unwrap_or(plain)
    }

    /// Lo contrario de [`Target::text`].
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
        ensure!(self.input.accepts(value), "«{value}» no vale para {}.", self.label);
        Ok(())
    }
}

impl Profile {
    pub fn parse(text: &str) -> Result<Profile> {
        let profile: Profile = toml::from_str(text).map_err(|e| {
            let line = 1 + e.span().map_or(0, |s| text[..s.start].matches('\n').count());
            anyhow!("Línea {line}: {}", e.message())
        })?;
        profile.check().with_context(|| format!("El perfil «{}» tiene un error", profile.id))?;
        Ok(profile)
    }

    fn check(&self) -> Result<()> {
        let mut keys = BTreeSet::new();
        for s in &self.settings {
            ensure!(keys.insert(&s.key), "el ajuste «{}» está repetido", s.key);
            ensure!(self.groups.iter().any(|g| g.id == s.group), "no existe el grupo «{}»", s.group);
            s.check(&s.default)?;
        }
        for t in &self.templates {
            for (key, value) in &t.settings {
                self.setting(key).with_context(|| format!("la plantilla «{}» usa «{key}»", t.id))?.check(value)?;
            }
        }
        for (key, value) in &self.map_settings {
            self.setting(key).with_context(|| format!("los mapas usan «{key}»"))?.check(value)?;
        }
        for kind in &self.kinds {
            ensure!(Version::parse(&kind.oldest).is_some(), "«{}» no es una versión", kind.oldest);
        }
        ensure!(!self.ports.is_empty() && !self.kinds.is_empty() && !self.templates.is_empty(), "faltan datos");
        if let Some(list) = &self.allowlist {
            ensure!(keys.contains(&list.setting), "no existe el ajuste «{}»", list.setting);
        }
        Ok(())
    }

    /// Lo que no va en una copia y, al volver a ella, se queda como esté.
    pub(crate) fn uncopied(&self) -> Vec<String> {
        [&self.backup.exclude[..], &self.people].concat()
    }

    pub fn setting(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.key == key)
    }

    pub fn kind(&self, id: &str) -> Result<&Kind> {
        match self.kinds.iter().find(|k| k.id == id) {
            Some(kind) => Ok(kind),
            None => bail!("{} no tiene el tipo «{id}».", self.name),
        }
    }

    pub fn value<'a>(&self, setting: &'a Setting, chosen: &'a BTreeMap<String, Value>) -> &'a Value {
        chosen.get(&setting.key).filter(|v| setting.check(v).is_ok()).unwrap_or(&setting.default)
    }

    /// Los ajustes que en esa versión son una línea del archivo.
    fn lined<'a, 'v>(&'a self, version: &'v str) -> impl Iterator<Item = (&'a Setting, &'a Target, &'a String)> + use<'a, 'v> {
        self.settings.iter().filter_map(move |s| {
            let target = s.target(version)?;
            Some((s, target, target.property.as_ref()?))
        })
    }

    /// Lo que debe decir el archivo de propiedades del servidor. `own` es lo
    /// que el usuario cambió a mano y gana a los ajustes.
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

    /// Reparte lo que ya decía un archivo: lo que tiene ajuste, a su ajuste; lo
    /// que no encaja en él, a las propiedades tal como estaba.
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

    /// Las reglas que un mundo ya tenía, para no enseñar las de fábrica.
    pub fn adopt_rules(&self, version: &str, rules: &BTreeMap<String, String>) -> BTreeMap<String, Value> {
        let find = |s: &Setting| {
            let target = s.target(version).filter(|t| t.property.is_none())?;
            let rule = target.command.as_ref()?.strip_prefix("gamerule ")?.strip_suffix(" {}")?;
            s.input.read(target.plain(rules.get(rule)?))
        };
        self.settings.iter().filter_map(|s| Some((s.key.clone(), find(s)?))).collect()
    }

    /// El ajuste que escribe esa línea, si hay uno, y su valor para ese texto.
    pub fn owner_of(&self, version: &str, key: &str) -> Option<&Setting> {
        self.lined(version).find(|(_, _, k)| *k == key).map(|(s, ..)| s)
    }

    /// El archivo entero para editarlo: lo que ya tiene, lo que escriben los
    /// ajustes y lo que se sabe que existe en esa versión.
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
                (Some(s), _) => (Some(&s.label), s.help.as_str(), Some(&s.input)),
                (_, Some(k)) => (Some(&k.label), k.help.as_str(), Some(&k.input)),
                _ => (None, "", None),
            };
            let text = written.or_else(|| known.map(|k| k.default.to_string())).unwrap_or_default();
            // Un valor que no encaja en su control se enseña como está.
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
                label: label.cloned(),
                help: help.into(),
                input,
                value,
                secret: known.is_some_and(|k| k.secret),
            }
        };
        keys.into_iter().filter(|k| !rules.fixed.contains_key(*k)).map(one).collect()
    }

    /// Órdenes para los ajustes que no están en el archivo de propiedades y
    /// cambiaron desde la última vez. Los que se tocan dentro del juego se
    /// respetan. Devuelve la clave, el valor y la orden.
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

/// Lo que se sustituye en los valores fijos del perfil.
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
