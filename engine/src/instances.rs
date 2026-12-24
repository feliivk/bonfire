//! Servers as instances: copying them and taking them elsewhere.

use crate::art::Icon;
use crate::backup::{Survey, Zip, reachable, survey, weigh};
use crate::detect::Shape;
use crate::engine::{Engine, check_name};
use crate::files::{self, same_name};
use crate::profile::Source;
use crate::properties;
use crate::server::{Record, Task, What};
use crate::setup::is_world;
use crate::tree::MOST;
use crate::worlds::LEVEL;
use anyhow::{Context, Result, ensure};
use i18n::t;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;

/// What gets created again by itself, or is a trace of this PC and of who played.
pub(crate) const LEFT: [&str; 8] =
    ["logs", "crash-reports", "cache", "**/session.lock", "usercache.json", "usernamecache.json", "*.log", "hs_err_*"];
/// What bonfire installs: no need to take it along. Neither what opened the server before, which
/// may also say things about this PC.
const INSTALLED: [&str; 10] =
    ["libraries", "versions", "bundler", ".fabric", "server.jar", "*.jar", "*.bat", "*.cmd", "*.sh", "*.ps1"];

impl Engine {
    /// Another server like it, with or without its world. Friends do not carry over, because each
    /// invitation is good for a single server.
    pub fn duplicate(&self, id: &str, name: &str, world: bool) -> Result<String> {
        let source = self.server(id)?;
        let record = source.record();
        ensure!(record.build.is_some() && record.todo.is_empty(), t!("Finish installing it before duplicating it."));
        ensure!(!source.state().phase.alive(), t!("Turn off the server before duplicating it."));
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

    /// Saves it in a file that can be imported into another bonfire. It carries no friends,
    /// invitations, passwords, or who is in charge or banned.
    pub async fn export(&self, id: &str, to: &Path, world: bool) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(!server.state().phase.alive(), t!("Turn off the server before exporting it."));
        self.finish_cut(&server).await?;
        let record = server.record();
        ensure!(record.build.is_some() && record.todo.is_empty(), t!("Finish installing it before exporting it."));
        ensure!(!to.starts_with(server.files()), t!("Save it outside the server's folder."));
        let game = self.game(&record.game)?;
        let own = self.kind(&record)?.source == Source::Own;
        let rules = game.properties.clone();
        let secrets: Vec<String> = rules.iter().flat_map(|p| &p.known).filter(|k| k.secret).map(|k| k.key.clone()).collect();

        let mut shared = record.detached();
        // The paths and the account belong to this PC.
        (shared.advanced.java, shared.owner.player) = (None, None);
        shared.advanced.properties.retain(|key, _| !secrets.contains(key));
        let blank: BTreeMap<String, String> = secrets.into_iter().map(|key| (key, String::new())).collect();
        let picture = matches!(record.icon, Icon::Picture(_)).then(|| server.picture());

        let mut exclude: Vec<String> = LEFT.map(Into::into).into();
        exclude.extend(game.people.clone());
        if !own {
            exclude.extend(INSTALLED.map(String::from));
        }
        let (engine, progress) = (self.clone(), self.progress(&server, t!("Exporting")));
        let (root, to, folder) = (server.files(), to.to_path_buf(), record.world.clone());
        let write = move || {
            let Survey { files: mut names, mut broken } = survey(&root, &exclude)?;
            for all in [&mut names, &mut broken] {
                all.retain(|name| world || !is_world(name, &folder));
            }
            reachable(broken.first())?;
            // A world can be called like something that is not taken along, or like something an
            // import leaves out. Without a word, it would be missed on the other PC.
            let heart = format!("{folder}/{LEVEL}");
            let arrives = |name: &String| same_name(name, &heart) && Shape::Export.place(&format!("servidor/{name}")).is_some();
            ensure!(
                !world || names.iter().any(arrives) || !root.join(&heart).exists(),
                t!(
                    "The file would go without the world, because its folder is called “{world}”. Change its name.",
                    world = folder
                )
            );
            ensure!(names.len() < MOST, t!("It has too many files to put them all in a single one."));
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
        tokio::task::spawn_blocking(write).await?.context(t!("Couldn't export it. Is there space left on that drive?"))
    }
}
