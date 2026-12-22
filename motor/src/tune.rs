//! Lo que se cambia de un servidor ya montado: ajustes, nombre, icono, grupo y
//! cómo arranca.

use crate::art::{self, Icon};
use crate::command::{self, line, split_memory, words};
use crate::engine::{Engine, check_name};
use crate::files;
use crate::java;
use crate::profile::{Profile, Property, Said, Template, Value};
use crate::properties::{self, WORLD};
use crate::schedule::Schedule;
use crate::server::{Phase, Record, Server};
use crate::setup::{check_group, same_group};
use anyhow::{Context, Result, ensure};
use chrono::Local;
use std::path::{Path, PathBuf};

/// Lo que se puede cambiar del arranque. Vacío, decide bonfire.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Startup {
    pub java: String,
    pub jvm: String,
    pub start: String,
    pub args: String,
}

/// Un perfil más nuevo puede traer un ajuste para algo que hasta ahora solo
/// estaba en el archivo. Mientras nadie lo elija en la ventana, vale lo que ya
/// decía; si no, se perdería al encender.
pub(crate) fn keep_lines(server: &Server, game: &Profile) -> Result<()> {
    let record = server.record();
    let Some(rules) = game.properties.as_ref().filter(|_| record.todo.is_empty()) else { return Ok(()) };
    let raw = files::read(&server.files().join(&rules.file))?.unwrap_or_default();
    let (mut told, mut own) = game.adopt(&record.version, &properties::read(&files::text(&raw)));
    let chosen = |key: &String| record.settings.contains_key(key);
    told.retain(|key, value| !chosen(key) && game.setting(key).is_some_and(|s| s.default != *value));
    own.retain(|key, _| game.owner_of(&record.version, key).is_some_and(|s| !chosen(&s.key)));
    own.retain(|key, _| !record.advanced.properties.contains_key(key));
    if told.is_empty() && own.is_empty() {
        return Ok(());
    }
    server.edit(|r| {
        r.settings.extend(told);
        r.advanced.properties.extend(own);
    })
}

impl Engine {
    /// Cambia un ajuste. Si el juego lo permite, se nota al momento.
    pub fn set(&self, id: &str, key: &str, value: Value) -> Result<()> {
        let server = self.server(id)?;
        let record = server.record();
        let setting = self.game(&record.game)?.setting(key).context("Ese ajuste no existe.")?;
        ensure!(!setting.creation, "{} solo se elige al crear el mundo.", setting.label);
        setting.check(&value)?;
        let target = setting.target(&record.version);
        server.edit(|r| {
            r.settings.insert(key.into(), value.clone());
            // Lo último que se toca manda sobre lo escrito a mano.
            if let Some(property) = target.and_then(|t| t.property.as_ref()) {
                r.advanced.properties.remove(property);
            }
        })?;
        if let Some(target) = target
            && let Some(command) = target.command(&value)
            && server.state().phase == Phase::On
            && server.state().send(&command)
            && target.property.is_none()
        {
            server.edit(|r| r.applied.insert(key.into(), value))?;
        }
        self.settle(&server);
        self.changed(&server);
        Ok(())
    }

    /// Los archivos se escriben al encender. Apagado, además se ponen al día en
    /// el acto, para que quien los abra vea lo que eligió.
    fn settle(&self, server: &Server) {
        if server.state().phase.idle() {
            let _ = self.write_files(server);
        }
    }

    /// Todas las líneas de `server.properties`, con su control.
    pub fn properties(&self, id: &str) -> Result<Vec<Property>> {
        let server = self.server(id)?;
        let facts = self.launch_facts(&server.state());
        let record = server.record();
        let game = self.game(&record.game)?;
        let Some(rules) = &game.properties else { return Ok(vec![]) };
        let raw = files::read(&server.files().join(&rules.file))?.unwrap_or_default();
        let lines = properties::read(&files::text(&raw));
        Ok(game.listing(&record.version, &lines, &facts.properties))
    }

    pub fn set_property(&self, id: &str, key: &str, value: Value) -> Result<()> {
        let server = self.server(id)?;
        let record = server.record();
        if let Some(setting) = self.game(&record.game)?.owner_of(&record.version, key) {
            return self.set(id, &setting.key, value);
        }
        let all = self.properties(id)?;
        let known = all.iter().find(|p| p.key == key).context("Esa propiedad no existe.")?;
        ensure!(known.input.accepts(&value), "Ese valor no sirve para {key}.");
        let mut text = value.to_string();
        if key == WORLD {
            text = properties::folder(&text).ok().context("Ese nombre no sirve para la carpeta del mundo.")?;
        }
        self.edit(id, |r| {
            if key == WORLD {
                r.world = text.clone();
            }
            r.advanced.properties.insert(key.into(), text);
        })?;
        self.settle(&server);
        Ok(())
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<()> {
        let name = check_name(name)?;
        self.edit(id, |r| r.name = name)
    }

    /// Vacío, lo saca del grupo.
    pub fn set_group(&self, id: &str, group: &str) -> Result<()> {
        let group = self.spelled(check_group(group)?);
        self.edit(id, |r| r.group = group)
    }

    /// Como ya se escribe ese grupo. En la portada, «Amigos» y «amigos» son el mismo.
    pub(crate) fn spelled(&self, group: String) -> String {
        let known = self.servers().iter().map(|s| s.record().group.clone()).find(|g| same_group(g, &group));
        known.unwrap_or(group)
    }

    /// Le cambia el nombre a un grupo entero.
    pub fn rename_group(&self, old: &str, new: &str) -> Result<()> {
        let new = check_group(new)?;
        let new = if same_group(old, &new) { new } else { self.spelled(new) };
        for server in self.servers().iter().filter(|s| same_group(&s.record().group, old)) {
            server.edit(|r| r.group = new.clone())?;
        }
        self.touch();
        Ok(())
    }

    pub fn set_icon(&self, id: &str, icon: Icon) -> Result<()> {
        ensure!(!matches!(icon, Icon::Picture(_)), "Falta la imagen.");
        self.edit(id, |r| r.icon = icon)
    }

    /// Una imagen del usuario, recortada en un cuadrado.
    pub fn set_picture(&self, id: &str, raw: &[u8]) -> Result<()> {
        let server = self.server(id)?;
        files::save(&server.picture(), &art::square(raw, 64)?)?;
        self.edit(id, |r| r.icon = Icon::Picture(Local::now().timestamp_millis() as u64))
    }

    /// El icono de un servidor, en PNG de 64×64.
    pub fn icon(&self, id: &str) -> Result<Vec<u8>> {
        self.icon_of(&*self.server(id)?)
    }

    pub(crate) fn icon_of(&self, server: &Server) -> Result<Vec<u8>> {
        let record = server.record();
        let picture = files::read(&server.picture()).ok().flatten();
        art::png(&art::icon(&record.icon, record.flame, picture.as_deref()))
    }

    pub fn startup(&self, id: &str) -> Result<Startup> {
        let record = self.server(id)?.record();
        let own = &record.advanced;
        Ok(Startup {
            java: own.java.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            jvm: own.jvm.clone().unwrap_or_default(),
            start: own.start.clone().unwrap_or_default(),
            args: own.args.clone(),
        })
    }

    /// Lo que pondría bonfire si no se cambia nada.
    pub fn usual_startup(&self, id: &str) -> Result<Startup> {
        let record = self.server(id)?.record();
        let build = record.build.as_ref();
        Ok(Startup {
            java: build.map(|b| format!("Java {}", java::choose(b.java))).unwrap_or_default(),
            jvm: build.map(|b| line(&b.jvm)).unwrap_or_default(),
            start: build.map(|b| line(&b.start)).unwrap_or_default(),
            args: String::new(),
        })
    }

    pub fn set_startup(&self, id: &str, new: &Startup) -> Result<()> {
        let record = self.server(id)?.record();
        let java = Some(new.java.trim().trim_matches('"')).filter(|j| !j.is_empty()).map(PathBuf::from);
        if let (Some(java), Some(build)) = (&java, &record.build) {
            ensure!(java.is_file(), "Ahí no hay ningún Java. Elige el archivo java.exe de su carpeta bin.");
            let version = java::version_of(java);
            ensure!(
                version.is_none_or(|v| v >= build.java),
                "Ese es Java {}, y este servidor necesita el {} o uno más nuevo.",
                version.unwrap_or_default(),
                build.java
            );
            ensure!(!java::narrow(java), "Ese Java es de 32 bits, y con él un servidor no puede usar la memoria que necesita.");
        }
        // La memoria tiene su propio ajuste; escrita aquí también, mandaría la
        // última y no se sabría cuál.
        let (memory, jvm) = split_memory(words(&new.jvm));
        let (args, taken) = self.game(&record.game)?.launch.ours.part(words(&new.args));
        ensure!(
            taken == Said::default(),
            "Quita «{}»: el puerto, la dirección y el mundo los pone bonfire, y se cambian en Ajustes.",
            line(&taken.words)
        );
        let filled = |text: String| Some(text).filter(|t| !t.is_empty());
        self.edit(id, |r| {
            r.memory = memory.unwrap_or(r.memory);
            r.advanced.java = java;
            r.advanced.jvm = filled(line(&jvm));
            r.advanced.start = filled(line(&words(&new.start)));
            r.advanced.args = line(&args);
        })
    }

    /// La orden completa con la que se enciende, para leerla.
    pub fn command_line(&self, id: &str) -> Result<String> {
        let record = self.server(id)?.record();
        let build = record.build.as_ref().context("Todavía no está instalado.")?;
        let own = record.advanced.java.clone().filter(|p| java::serves(p, build.java));
        let found = || java::find(&self.0.dirs, java::choose(build.java), self.0.system_java);
        let program = own.or_else(found).unwrap_or_else(|| "java".into());
        let launch = &self.game(&record.game)?.launch;
        Ok(line(&command::build(launch, &record, build, &program, self.temp())?))
    }

    /// Donde Java hace su conexión interna. Si en la carpeta de bonfire no se
    /// puede, se le da una que no existe: así usa la clásica, por `127.0.0.1`.
    pub(crate) fn temp(&self) -> &Path {
        self.0.temp.get_or_init(|| {
            let dir = self.0.dirs.temp();
            let works = std::fs::create_dir_all(&dir).is_ok() && java::can_meet_in(&dir);
            if works { dir } else { dir.join("ninguna") }
        })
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
            // Al volver a ponerlo se propone el que había.
            r.schedule_before = r.schedule.or(r.schedule_before);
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

    /// La plantilla que se perdería al guardar otra con ese nombre.
    pub fn template_named(&self, id: &str, name: &str) -> Option<String> {
        let folder = self.0.dirs.templates().join(&self.server(id).ok()?.record().game);
        let old: Template = files::read_json(&folder.join(format!("{}.json", files::slug(name)))).ok()??;
        Some(old.name)
    }

    /// Guarda los ajustes de un servidor para usarlos en otros. Si ya hay una con ese
    /// nombre, la cambia por esta.
    pub fn save_template(&self, id: &str, name: &str) -> Result<()> {
        let record = self.server(id)?.record();
        let name = check_name(name)?;
        let slug = files::slug(&name);
        let mut settings = record.settings.clone();
        settings.remove("semilla");
        let template =
            Template { id: format!("propia-{slug}"), name, summary: format!("Los ajustes de {}.", record.name), settings };
        files::save_json(&self.0.dirs.templates().join(&record.game).join(format!("{slug}.json")), &template)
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
        self.discard(&server.dir).await?;
        self.0.servers.lock().unwrap().remove(id);
        self.touch();
        // Van después: si el servidor no se pudo borrar, sus copias siguen.
        let copies = self.0.dirs.backups(id);
        let left = || format!("El servidor ya no está, pero sus copias siguen en «{}».", copies.display());
        self.discard(&copies).await.with_context(left)
    }

    /// Lo quita del disco. Se puede recuperar desde la papelera del sistema.
    pub(crate) async fn discard(&self, path: &Path) -> Result<()> {
        let (path, bin) = (path.to_path_buf(), self.0.places.bin);
        tokio::task::spawn_blocking(move || {
            if !path.exists() {
                return Ok(());
            }
            let done = match bin {
                true => trash::delete(&path).map_err(anyhow::Error::from),
                false if path.is_dir() => std::fs::remove_dir_all(&path).map_err(Into::into),
                false => std::fs::remove_file(&path).map_err(Into::into),
            };
            done.context("No se pudo mover a la papelera. Cierra lo que lo tenga abierto y repítelo.")
        })
        .await?
    }
}
