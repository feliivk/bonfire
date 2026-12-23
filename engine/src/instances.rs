//! Los servidores como instancias: copiarlos y llevárselos a otra parte.

use crate::art::Icon;
use crate::backup::{Survey, Zip, reachable, survey, weigh};
use crate::engine::{Engine, check_name};
use crate::files;
use crate::profile::Source;
use crate::properties;
use crate::server::{Record, Task, What};
use crate::setup::is_world;
use crate::tree::MOST;
use anyhow::{Context, Result, ensure};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;

/// Lo que se vuelve a crear solo, o es un rastro de este PC y de quien jugó.
pub(crate) const LEFT: [&str; 8] =
    ["logs", "crash-reports", "cache", "**/session.lock", "usercache.json", "usernamecache.json", "*.log", "hs_err_*"];
/// Lo que instala bonfire: no hace falta llevarlo. Los que abrían el servidor
/// antes tampoco, y pueden decir cosas de este PC.
const INSTALLED: [&str; 10] =
    ["libraries", "versions", "bundler", ".fabric", "server.jar", "*.jar", "*.bat", "*.cmd", "*.sh", "*.ps1"];

impl Engine {
    /// Otro servidor igual, con su mundo o sin él. Los amigos no pasan, porque
    /// cada invitación vale para un solo servidor.
    pub fn duplicate(&self, id: &str, name: &str, world: bool) -> Result<String> {
        let source = self.server(id)?;
        let record = source.record();
        ensure!(record.build.is_some() && record.todo.is_empty(), "Termina de instalarlo antes de copiarlo.");
        ensure!(!source.state().phase.alive(), "Apaga el servidor antes de copiarlo.");
        let picture = match record.icon {
            Icon::Picture(_) => files::read(&source.picture())?,
            _ => None,
        };
        let copy = Record {
            name: check_name(name)?,
            todo: vec![Task::Folder { from: source.files(), world }],
            applied: if world { record.applied.clone() } else { BTreeMap::new() },
            ..record.detached()
        };
        self.register(copy, picture.as_deref(), What::CopiedFrom(record.name.clone()))
    }

    /// Lo guarda en un archivo que se puede importar en otro bonfire. No lleva
    /// amigos, invitaciones, contraseñas, ni quién manda o está vetado.
    pub async fn export(&self, id: &str, to: &Path, world: bool) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), "Apaga el servidor antes de exportarlo.");
        self.finish_cut(&server).await?;
        let record = server.record();
        ensure!(record.build.is_some() && record.todo.is_empty(), "Termina de instalarlo antes de exportarlo.");
        ensure!(!to.starts_with(server.files()), "Guárdalo fuera de la carpeta del servidor.");
        let game = self.game(&record.game)?;
        let own = self.kind(&record)?.source == Source::Own;
        let rules = game.properties.clone();
        let secrets: Vec<String> = rules.iter().flat_map(|p| &p.known).filter(|k| k.secret).map(|k| k.key.clone()).collect();

        let mut shared = record.detached();
        // Las rutas y la cuenta son de este PC.
        (shared.advanced.java, shared.owner.player) = (None, None);
        shared.advanced.properties.retain(|key, _| !secrets.contains(key));
        let blank: BTreeMap<String, String> = secrets.into_iter().map(|key| (key, String::new())).collect();
        let picture = matches!(record.icon, Icon::Picture(_)).then(|| server.picture());

        let mut exclude: Vec<String> = LEFT.map(Into::into).into();
        exclude.extend(game.people.clone());
        if !own {
            exclude.extend(INSTALLED.map(String::from));
        }
        let (engine, progress) = (self.clone(), self.progress(&server, "Exportando"));
        let (root, to, folder) = (server.files(), to.to_path_buf(), record.world.clone());
        let write = move || {
            let Survey { files: mut names, mut broken } = survey(&root, &exclude)?;
            for all in [&mut names, &mut broken] {
                all.retain(|name| world || !is_world(name, &folder));
            }
            reachable(broken.first())?;
            ensure!(names.len() < MOST, "Tiene demasiados archivos para meterlos en uno solo.");
            let total = weigh(&root, &names);
            files::check_room(&to, total)?;
            Zip::write(&to, |zip| {
                zip.bytes("bonfire.json", &serde_json::to_vec_pretty(&shared)?)?;
                if let Some(raw) = picture.and_then(|p| files::read(&p).ok().flatten()) {
                    zip.bytes("icono.png", &raw)?;
                }
                let done = Cell::new(0);
                let on = |more: u64| {
                    done.set(done.get() + more);
                    progress(done.get(), Some(total));
                    engine.still_open()
                };
                for name in &names {
                    let inside = format!("servidor/{name}");
                    if rules.as_ref().is_some_and(|r| r.file == *name) {
                        let raw = files::read(&root.join(name))?.unwrap_or_default();
                        let text = files::text(&raw);
                        let known: Vec<String> = properties::read(&text).into_iter().map(|(key, _)| key).collect();
                        let hidden = blank.iter().filter(|(key, _)| known.contains(key)).map(|(k, v)| (k.clone(), v.clone()));
                        zip.bytes(&inside, properties::edit(&text, &hidden.collect()).as_bytes())?;
                        on(raw.len() as u64)?;
                    } else {
                        zip.file(&inside, &root.join(name), &on)?;
                    }
                }
                Ok(())
            })
        };
        tokio::task::spawn_blocking(write).await?.context("No se pudo exportar. ¿Queda espacio en ese disco?")
    }
}
