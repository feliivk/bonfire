//! El perfil de un juego: cómo se instala, se arranca y se ajusta. Es un
//! archivo TOML, así que añadir un juego no exige tocar el programa.

use crate::version::Version;
use anyhow::{Context, Result, anyhow, bail, ensure};
use regex_lite::Regex;
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use tunel::Port;

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Puertos que se comparten, como `tcp:25565`. El primero es el del juego.
    #[serde(deserialize_with = "ports")]
    pub ports: Vec<Port>,
    /// Lo que hace el amigo dentro del juego para entrar.
    pub join_steps: Vec<String>,
    pub terms: Option<Terms>,
    /// De dónde se pueden traer mundos que ya existen en el PC.
    pub import: Option<Import>,
    pub launch: Launch,
    pub log: LogRules,
    pub properties: Option<Properties>,
    /// Imagen de 64×64 que el juego muestra junto al servidor.
    pub icon: Option<String>,
    pub backup: BackupRules,
    pub operator: Option<Operator>,
    pub kinds: Vec<Kind>,
    pub groups: Vec<Group>,
    pub settings: Vec<Setting>,
    pub templates: Vec<Template>,
    #[serde(default)]
    pub problems: Vec<Problem>,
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
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Paper,
    Mojang,
    Fabric,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Addons {
    /// «Plugins» o «Mods».
    pub title: String,
    pub one: String,
    pub folder: String,
    pub project_type: String,
    pub loaders: Vec<String>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    /// `{java}`, `{memory}` y `{jvm}` se sustituyen al arrancar.
    pub command: Vec<String>,
    pub stop: String,
    pub stop_seconds: u64,
    /// Mensaje para todos los que están jugando.
    pub say: Option<String>,
    /// Lo que el juego pide delante de una orden y la consola no.
    #[serde(default)]
    pub strip: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct LogRules {
    /// Separa la hora y el nivel del texto.
    pub line: Pattern,
    pub ready: Pattern,
    pub joined: Pattern,
    pub left: Pattern,
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// Lo que se muestra mientras arranca.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub pattern: Pattern,
    pub text: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Properties {
    pub file: String,
    /// Lo que Fogata escribe siempre: `{port}`, `{address}` y `{name}`.
    pub fixed: BTreeMap<String, String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct BackupRules {
    /// Rutas dentro de la carpeta del servidor que no se copian porque se
    /// vuelven a descargar o a crear.
    pub exclude: Vec<String>,
    pub before: Vec<String>,
    pub saved: Pattern,
    pub after: Vec<String>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Operator {
    pub grant: String,
    pub revoke: String,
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

impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Regex::new(&String::deserialize(d)?).map(Pattern).map_err(D::Error::custom)
    }
}

fn ports<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Port>, D::Error> {
    Vec::<String>::deserialize(d)?.iter().map(|t| t.parse().map_err(D::Error::custom)).collect()
}

impl Target {
    fn text(&self, value: &Value) -> String {
        let plain = value.to_string();
        self.values.get(&plain).cloned().unwrap_or(plain)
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
        let ok = match (&self.input, value) {
            (Input::Toggle, Value::Bool(_)) => true,
            (Input::Choice { options }, Value::Text(v)) => options.iter().any(|(id, _)| id == v),
            (Input::Number { min, max, .. }, Value::Int(v)) => (min..=max).contains(&v),
            // Un salto de línea colaría otra orden en la consola del servidor.
            (Input::Text { max }, Value::Text(v)) => v.chars().count() <= *max && !v.contains(char::is_control),
            _ => false,
        };
        ensure!(ok, "«{}» no vale para {}.", value, self.label);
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
        for kind in &self.kinds {
            ensure!(Version::parse(&kind.oldest).is_some(), "«{}» no es una versión", kind.oldest);
        }
        ensure!(!self.ports.is_empty() && !self.kinds.is_empty() && !self.templates.is_empty(), "faltan datos");
        Ok(())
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

    /// Lo que debe decir el archivo de propiedades del servidor.
    pub fn properties(&self, version: &str, chosen: &BTreeMap<String, Value>, facts: &Facts) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for setting in &self.settings {
            if let Some(target) = setting.target(version)
                && let Some(property) = &target.property
            {
                out.insert(property.clone(), target.text(self.value(setting, chosen)));
            }
        }
        for (key, value) in self.properties.iter().flat_map(|p| &p.fixed) {
            out.insert(key.clone(), facts.fill(value));
        }
        out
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
    [include_str!("../perfiles/minecraft.toml")].into_iter().map(Profile::parse).collect()
}
