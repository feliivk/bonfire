//! What gets changed on a server already set up: settings, name, icon, group and how it starts.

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
use i18n::t;
use std::path::{Path, PathBuf};

/// What can be changed about startup. Empty, bonfire decides.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Startup {
    pub java: String,
    pub jvm: String,
    pub start: String,
    pub args: String,
}

/// A newer profile may bring a setting for something that until now was only in the file. Until
/// someone chooses it in the window, what it already said holds; otherwise, it would be lost on
/// turning it on.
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
    /// Changes a setting. If the game allows it, it takes effect right away.
    pub fn set(&self, id: &str, key: &str, value: Value) -> Result<()> {
        let server = self.server(id)?;
        let record = server.record();
        let setting = self.game(&record.game)?.setting(key).context(t!("That setting doesn't exist."))?;
        ensure!(!setting.creation, t!("{label} can only be chosen when creating the world.", label = setting.label));
        setting.check(&value)?;
        let target = setting.target(&record.version);
        server.edit(|r| {
            r.settings.insert(key.into(), value.clone());
            // The last thing touched wins over what was written by hand.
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

    /// The files are written on turning it on. When off, they are also updated on the spot, so that
    /// whoever opens them sees what they chose.
    fn settle(&self, server: &Server) {
        if server.state().phase.idle() {
            let _ = self.write_files(server);
        }
    }

    /// All the lines of `server.properties`, with their control.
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
        let known = all.iter().find(|p| p.key == key).context(t!("That property doesn't exist."))?;
        ensure!(known.input.accepts(&value), t!("That value doesn't work for {key}."));
        let mut text = value.to_string();
        if key == WORLD {
            text = properties::folder(&text).ok().context(t!("That name doesn't work for the world's folder."))?;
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

    /// Empty, it takes it out of the group.
    pub fn set_group(&self, id: &str, group: &str) -> Result<()> {
        let group = self.spelled(check_group(group)?);
        self.edit(id, |r| r.group = group)
    }

    /// The way that group is already written. On the home page, "Friends" and "friends" are the
    /// same.
    pub(crate) fn spelled(&self, group: String) -> String {
        let known = self.servers().iter().map(|s| s.record().group.clone()).find(|g| same_group(g, &group));
        known.unwrap_or(group)
    }

    /// Renames a whole group.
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
        ensure!(!matches!(icon, Icon::Picture(_)), t!("The image is missing."));
        self.edit(id, |r| r.icon = icon)
    }

    /// A user's image, cropped to a square.
    pub fn set_picture(&self, id: &str, raw: &[u8]) -> Result<()> {
        let server = self.server(id)?;
        files::save(&server.picture(), &art::square(raw, 64)?)?;
        self.edit(id, |r| r.icon = Icon::Picture(Local::now().timestamp_millis() as u64))
    }

    /// A server's icon, as a 64×64 PNG.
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

    /// What bonfire would put if nothing is changed.
    pub fn usual_startup(&self, id: &str) -> Result<Startup> {
        let record = self.server(id)?.record();
        let build = record.build.as_ref();
        Ok(Startup {
            java: build.map(|b| format!("Java {choose}", choose = java::choose(b.java))).unwrap_or_default(),
            jvm: build.map(|b| line(&b.jvm)).unwrap_or_default(),
            start: build.map(|b| line(&b.start)).unwrap_or_default(),
            args: String::new(),
        })
    }

    pub fn set_startup(&self, id: &str, new: &Startup) -> Result<()> {
        let record = self.server(id)?.record();
        let java = Some(new.java.trim().trim_matches('"')).filter(|j| !j.is_empty()).map(PathBuf::from);
        if let (Some(java), Some(build)) = (&java, &record.build) {
            ensure!(
                java.is_file(),
                t!("There is no Java there. Choose the {program} file in its bin folder.", program = java::PROGRAM)
            );
            let version = java::version_of(java);
            ensure!(
                version.is_none_or(|v| v >= build.java),
                t!(
                    "That is Java {version}, and this server needs {java} or a newer one.",
                    version = version.unwrap_or_default(),
                    java = build.java
                )
            );
            ensure!(!java::narrow(java), t!("That Java is 32-bit, and with it a server can't use the memory it needs."));
        }
        // Memory has its own setting; written here too, the last one would win and there would be
        // no telling which.
        let (memory, jvm) = split_memory(words(&new.jvm));
        let (args, taken) = self.game(&record.game)?.launch.ours.part(words(&new.args));
        ensure!(
            taken == Said::default(),
            t!(
                "Remove “{line}”: bonfire sets the port, the address and the world, and they are changed in Settings.",
                line = line(&taken.words)
            )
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

    /// The full command it is turned on with, for reading.
    pub fn command_line(&self, id: &str) -> Result<String> {
        let record = self.server(id)?.record();
        let build = record.build.as_ref().context(t!("It's not installed yet."))?;
        let own = record.advanced.java.clone().filter(|p| java::serves(p, build.java));
        let found = || java::find(&self.0.dirs, java::choose(build.java), self.0.system_java);
        let program = own.or_else(found).unwrap_or_else(|| "java".into());
        let launch = &self.game(&record.game)?.launch;
        Ok(line(&command::build(launch, &record, build, &program, self.temp())?))
    }

    /// Where Java makes its internal connection. If that cannot be done in bonfire's folder, it is
    /// given one that does not exist: that way it uses the classic one, over `127.0.0.1`.
    pub(crate) fn temp(&self) -> &Path {
        self.0.temp.get_or_init(|| {
            let dir = self.0.dirs.temp();
            let works = std::fs::create_dir_all(&dir).is_ok() && java::can_meet_in(&dir);
            if works { dir } else { dir.join("ninguna") }
        })
    }

    /// For data that needs no checking: color, memory, schedule…
    pub fn edit(&self, id: &str, change: impl FnOnce(&mut Record)) -> Result<()> {
        let server = self.server(id)?;
        server.edit(change)?;
        self.changed(&server);
        Ok(())
    }

    /// Starts counting from now: saving a schedule turns nothing on.
    pub fn set_schedule(&self, id: &str, schedule: Option<Schedule>) -> Result<()> {
        let now = Local::now().naive_local();
        self.edit(id, |r| {
            // When setting it again, the previous one is suggested.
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

    /// The template that would be lost by saving another with that name.
    pub fn template_named(&self, id: &str, name: &str) -> Option<String> {
        let folder = self.0.dirs.templates().join(&self.server(id).ok()?.record().game);
        let old: Template = files::read_json(&folder.join(format!("{}.json", files::slug(name)))).ok()??;
        Some(old.name.to_string())
    }

    /// Saves a server's settings to use them on others. If there is already one with that name, it
    /// is replaced with this one.
    pub fn save_template(&self, id: &str, name: &str) -> Result<()> {
        let record = self.server(id)?.record();
        let name = check_name(name)?;
        let slug = files::slug(&name);
        let mut settings = record.settings.clone();
        settings.remove("semilla");
        let template = Template {
            id: format!("propia-{slug}"),
            name: name.into(),
            summary: t!("The settings of {name}.", name = record.name).into(),
            settings,
        };
        files::save_json(&self.0.dirs.templates().join(&record.game).join(format!("{slug}.json")), &template)
    }

    /// Sends the server and its backups to the system's recycle bin.
    pub async fn delete(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), t!("Turn off the server before deleting it."));
        let host = server.host.lock().unwrap().take();
        if let Some(host) = host {
            host.shutdown().await;
        }
        self.discard(&server.dir).await?;
        self.0.servers.lock().unwrap().remove(id);
        self.touch();
        // They go after: if the server could not be deleted, its backups stay.
        let copies = self.0.dirs.backups(id);
        let left = || t!("The server is gone, but its backups are still in “{path}”.", path = copies.display());
        self.discard(&copies).await.with_context(left)
    }

    /// Removes it from disk. It can be recovered from the system's recycle bin.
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
            done.context(t!("Couldn't move it to the recycle bin. Close whatever has it open and try again."))
        })
        .await?
    }
}
