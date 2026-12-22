//! Los servidores como instancias: copiarlos y llevárselos a otra parte.

use crate::art::Icon;
use crate::backup::{Zip, contents, weigh};
use crate::engine::{Engine, check_name};
use crate::files;
use crate::profile::Source;
use crate::properties;
use crate::server::{Record, Task, What};
use crate::setup::is_world;
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::path::Path;

/// Lo que se vuelve a crear solo, o es un rastro de este PC.
const LEFT: [&str; 7] = ["logs", "crash-reports", "cache", "*/session.lock", "usercache.json", "*.log", "hs_err_*"];
/// Lo que instala bonfire: no hace falta llevarlo.
const INSTALLED: [&str; 6] = ["libraries", "versions", "bundler", ".fabric", "server.jar", "*.jar"];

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
    /// amigos, invitaciones ni contraseñas.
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
        // Las rutas son de este PC.
        shared.advanced.java = None;
        shared.advanced.properties.retain(|key, _| !secrets.contains(key));
        let blank: BTreeMap<String, String> = secrets.into_iter().map(|key| (key, String::new())).collect();
        let picture = matches!(record.icon, Icon::Picture(_)).then(|| server.picture());

        let mut exclude: Vec<String> = LEFT.map(Into::into).into();
        if !own {
            exclude.extend(INSTALLED.map(String::from));
        }
        let progress = self.progress(&server, "Exportando");
        let (root, to, folder) = (server.files(), to.to_path_buf(), record.world.clone());
        let write = move || {
            let mut names = contents(&root, &exclude)?;
            names.retain(|name| world || !is_world(name, &folder));
            let total = weigh(&root, &names);
            files::check_room(&to, total)?;
            Zip::write(&to, |zip| {
                zip.bytes("bonfire.json", &serde_json::to_vec_pretty(&shared)?)?;
                if let Some(raw) = picture.and_then(|p| files::read(&p).ok().flatten()) {
                    zip.bytes("icono.png", &raw)?;
                }
                let mut done = 0;
                for name in &names {
                    let inside = format!("servidor/{name}");
                    if rules.as_ref().is_some_and(|r| r.file == *name) {
                        let raw = files::read(&root.join(name))?.unwrap_or_default();
                        let text = String::from_utf8_lossy(&raw);
                        let known: Vec<String> = properties::read(&text).into_iter().map(|(key, _)| key).collect();
                        let hidden = blank.iter().filter(|(key, _)| known.contains(key)).map(|(k, v)| (k.clone(), v.clone()));
                        zip.bytes(&inside, properties::edit(&text, &hidden.collect()).as_bytes())?;
                        done += raw.len() as u64;
                    } else {
                        done += zip.file(&inside, &root.join(name))?;
                    }
                    progress(done, Some(total));
                }
                Ok(())
            })
        };
        tokio::task::spawn_blocking(write).await?.context("No se pudo exportar. ¿Queda espacio en ese disco?")
    }
}
