//! Setting up a server: from scratch, with a modpack or bringing in an existing one.

use crate::addons::{self, Installed};
use crate::art::{self, Flame, Icon};
use crate::backup::{cut_off, reachable};
use crate::detect::{self, Found, Shape};
use crate::engine::{Engine, check_name};
use crate::explain;
use crate::files;
use crate::http::{Hash, site};
use crate::jar;
use crate::java;
use crate::land::Land;
use crate::launchers;
use crate::loaders;
use crate::log::Level;
use crate::packs;
use crate::profile::{Import, Profile, Source, Value};
use crate::properties::{self, WORLD};
use crate::providers::{Project, Upload};
use crate::renew;
use crate::server::{BuildInfo, Launched, PackInfo, Phase, Record, Server, Task, Trouble, What, usual_start};
use crate::sources::{Build, Release};
use crate::tree::Tree;
use crate::version::Version;
use crate::worlds::{self, World};
use anyhow::{Context, Result, bail, ensure};
use chrono::Local;
use i18n::t;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::MutexGuard;
use tunnel::Port;

/// How long to wait for the mods' names before going on without them.
const NAMING: Duration = Duration::from_secs(30);

pub struct NewServer {
    pub name: String,
    pub flame: Flame,
    pub land: Land,
    pub group: String,
    pub game: String,
    pub memory: u32,
    /// The user accepted the game's terms themselves.
    pub terms: bool,
    pub way: NewWay,
}

pub enum NewWay {
    Scratch {
        kind: String,
        version: String,
        settings: BTreeMap<String, Value>,
        world: Option<PathBuf>,
    },
    Pack {
        project: Project,
        upload: Upload,
    },
    /// What [`Engine::look`] found out, perhaps corrected by the user.
    Import(Box<Found>),
}

impl Found {
    /// What passes to the new server, except what was chosen in the window.
    fn fill(&self, record: &mut Record) {
        record.kind = self.kind.clone();
        record.version = self.version.clone();
        record.loader = self.loader.clone();
        record.build = self.build.clone();
        record.advanced = self.advanced.clone();
        record.world = self.world.clone();
        record.settings = self.settings.clone();
        record.applied = self.applied.clone();
        record.lan = self.lan;
    }
}

/// What has to be done with what a file brings.
enum Contents {
    Files(Shape),
    Pack(packs::Pack),
    Instance(launchers::Instance),
}

/// A file or a folder, already open and with nothing touched yet.
pub(crate) struct Opened {
    tree: Tree,
    contents: Contents,
    pub found: Found,
}

/// Where something is set up and which mods it will know how to open.
pub(crate) struct Place {
    pub root: PathBuf,
    /// The mods folder. Vanilla Minecraft has none.
    pub mods: Option<PathBuf>,
    pub loaders: Vec<String>,
}

/// A world's folders. Paper keeps the Nether and the End apart.
///
/// It may be inside another, like `worlds/island`, and Windows does not tell uppercase from
/// lowercase.
pub(crate) fn is_world(name: &str, world: &str) -> bool {
    let (name, world) = (name.to_lowercase(), world.to_lowercase());
    let world = world.trim_matches('/');
    let Some(rest) = name.strip_prefix(world).filter(|_| !world.is_empty()) else { return false };
    ["", "_nether", "_the_end"].contains(&rest.split('/').next().unwrap_or_default())
}

/// From the bytes of each file to the total so far.
pub(crate) fn adding(on: impl Fn(u64)) -> impl Fn(u64) {
    let sum = AtomicU64::new(0);
    move |more| on(sum.fetch_add(more, Ordering::Relaxed) + more)
}

/// How long a list of versions is good for before asking for it again.
const FRESH: Duration = Duration::from_secs(60 * 60);

impl Engine {
    /// The versions that can be installed, newest to oldest.
    pub async fn releases(&self, game: &str, kind: &str) -> Result<Vec<Release>> {
        let kind = self.game(game)?.kind(kind)?;
        let known = self.0.releases.lock().unwrap().get(&kind.source).cloned();
        if let Some((at, list)) = &known
            && at.elapsed() < FRESH
        {
            return Ok(list.clone());
        }
        match self.0.sources.releases(kind.source, &kind.oldest).await {
            Ok(found) => {
                self.0.releases.lock().unwrap().insert(kind.source, (Instant::now(), found.clone()));
                Ok(found)
            }
            // Without internet the previous one will do.
            Err(e) => known.map(|(_, list)| list).ok_or(e),
        }
    }

    /// What would have to be downloaded: name and size.
    pub async fn downloads(&self, game: &str, kind: &str, version: &str) -> Result<Vec<(String, Option<u64>)>> {
        let kind = self.game(game)?.kind(kind)?;
        let build = self.0.sources.build(kind.source, version, None).await?;
        let mut list = vec![(build.file.name, build.file.size)];
        let major = java::choose(build.java);
        if java::find(&self.0.dirs, major, self.0.system_java).is_none() {
            let package = self.0.sources.java(major).await?;
            list.push((package.name, package.size));
        }
        Ok(list)
    }

    /// The worlds on this PC, from most recently played to oldest: single-player ones, those from
    /// other launchers and those from other servers.
    pub async fn worlds(&self, game: &str) -> Vec<World> {
        let Ok(Some(Import::Minecraft)) = self.game(game).map(|g| g.import) else { return vec![] };
        let own = self.servers().into_iter().map(|s| (s.record(), s.files())).filter(|(r, _)| r.game == game);
        let own: Vec<(String, PathBuf)> = own.map(|(r, files)| (r.name.clone(), files.join(&r.world))).collect();
        let places = self.0.places.clone();
        let search = move || {
            let mut all: Vec<World> = places.saves.iter().flat_map(|dir| worlds::under(dir)).collect();
            all.extend(launchers::worlds(&places.instances()));
            let of_server = |(name, folder): (String, PathBuf)| {
                Some(World { name, place: t!("Another server").into(), ..worlds::read(&folder).ok()? })
            };
            all.extend(own.into_iter().filter_map(of_server));
            all.sort_by_key(|w| std::cmp::Reverse(w.last_played));
            all
        };
        tokio::task::spawn_blocking(search).await.unwrap_or_default()
    }

    /// The world in a folder or in a downloaded map.
    pub async fn read_world(&self, path: &Path) -> Result<World> {
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || worlds::open(&path)).await?
    }

    /// Finds out what a folder or a file is, without touching it.
    pub async fn look(&self, game: &str, path: &Path) -> Result<Found> {
        let (game, path, places) = (self.game(game)?.clone(), path.to_path_buf(), self.0.places.clone());
        tokio::task::spawn_blocking(move || Ok(detect::inspect(&path, &game)?.recognize(&places.instances()))).await?
    }

    /// The servers already on this PC that are not bonfire's yet.
    pub async fn nearby(&self, game: &str) -> Vec<Found> {
        let Ok(game) = self.game(game).cloned() else { return vec![] };
        let (own, places) = (self.0.dirs.root.clone(), self.0.places.clone());
        let search = move || {
            let (found, homes) = (detect::nearby(&places.servers), places.instances());
            let found = found.iter().filter(|p| !p.starts_with(&own)).filter_map(|p| detect::inspect(p, &game).ok());
            found.map(|f| f.recognize(&homes)).collect()
        };
        tokio::task::spawn_blocking(search).await.unwrap_or_default()
    }

    /// Registers the server and sets it up in the background. Returns its identifier.
    pub fn create(&self, new: NewServer) -> Result<String> {
        let game = self.game(&new.game)?;
        let accepted = matches!(&new.way, NewWay::Import(found) if found.accepted);
        ensure!(
            new.terms || accepted || game.terms.is_none(),
            t!("The {name} terms of use have not been accepted yet.", name = game.name)
        );
        let (mut record, picture, what) = match &new.way {
            NewWay::Scratch { kind, version, settings, world } => {
                (scratch(game, kind, version, settings, world.as_deref())?, None, What::Created)
            }
            NewWay::Pack { project, upload } => (with_pack(game, project, upload), None, What::Created),
            NewWay::Import(found) => (import(game, found)?, found.icon.as_deref(), What::Imported),
        };
        record.name = check_name(&new.name)?;
        record.group = self.spelled(check_group(&new.group)?);
        (record.flame, record.land, record.memory) = (new.flame, new.land, new.memory);
        self.register(record, picture, what)
    }

    /// Gives it a folder and a port and starts setting it up.
    pub(crate) fn register(&self, mut record: Record, picture: Option<&[u8]>, what: What) -> Result<String> {
        let game = self.game(&record.game)?;
        let wanted = if record.port == 0 { game.ports[0].number } else { record.port };
        record.port = self.pick_port(None, game, wanted)?;
        let picture = picture.and_then(|raw| art::square(raw, 64).ok());
        if picture.is_some() {
            record.icon = Icon::Picture(1);
        }

        let slug = files::slug(&record.name);
        let taken = |id: &str| {
            let dirs = &self.0.dirs;
            dirs.servers().join(id).exists() || dirs.backups(id).exists()
        };
        let id = (1..).map(|n| if n == 1 { slug.clone() } else { format!("{slug}-{n}") }).find(|id| !taken(id));
        let id = id.context(t!("Couldn't choose a folder."))?;
        let dir = self.0.dirs.servers().join(&id);
        Server::save_new(&dir, &record)?;
        let server = Arc::new(Server::load(id.clone(), dir, &self.0.dirs)?);
        if let Some(raw) = picture {
            files::save(&server.picture(), &raw)?;
        }
        server.event(what);
        server.state().phase = Phase::Installing;
        self.0.servers.lock().unwrap().insert(id.clone(), server.clone());
        self.touch();
        let engine = self.clone();
        tokio::spawn(async move { engine.build_or_explain(&server).await });
        Ok(id)
    }

    /// Retries a failed installation, from where it was.
    pub async fn retry(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        {
            let mut state = server.state();
            ensure!(matches!(state.phase, Phase::NotInstalled(_)), t!("This server is already installed."));
            state.phase = Phase::Installing;
        }
        self.build_or_explain(&server).await;
        Ok(())
    }

    async fn build_or_explain(&self, server: &Arc<Server>) {
        let busy = server.busy.lock().await;
        let result = self.build(server).await;
        self.refresh_addons(server);
        let phase = match result {
            Ok(()) => Phase::Off,
            Err(e) => Phase::NotInstalled(Trouble::new(t!("Couldn't install it"), explain(&e))),
        };
        {
            let mut state = server.state();
            // Whoever sees it has finished has to be able to turn it on right away.
            drop(busy);
            state.phase = phase;
        }
        self.changed(server);
    }

    /// Does the noted steps, installs what is missing and signs the terms.
    async fn build(&self, server: &Arc<Server>) -> Result<()> {
        while let Some(task) = server.record().todo.first().cloned() {
            match &task {
                Task::World(from) => self.copy_world(server, from).await?,
                Task::Folder { from, world } => {
                    self.copy_folder(server, from, *world).await?;
                    renew::name_world(server, self.game(&server.record().game)?)?;
                }
                Task::Archive(path) => self.mount(server, path, false).await?,
                Task::Pack => {
                    let info = server.record().pack.clone().context(t!("It's not known which modpack it was."))?;
                    let archive = self.fetch_pack(server, &info).await?;
                    self.mount(server, &archive, true).await?;
                    let _ = std::fs::remove_file(archive);
                }
            }
            server.edit(|r| _ = r.todo.remove(0))?;
        }
        let record = server.record();
        match &record.build {
            Some(build) => _ = self.java_for(server, build).await?,
            None => self.install(server, &record.version, record.loader.as_deref()).await?,
        }
        renew::follow_world(server, self.game(&record.game)?)?;
        // They accepted it on creating it, and what was copied might bring something else.
        if let Some(terms) = &self.game(&record.game)?.terms {
            files::save(&server.files().join(&terms.file), terms.content.as_bytes())?;
        }
        self.name_addons(server).await;
        // Even if it is not known which modpack they are from, what came with it is not confused
        // with what is added later.
        if server.record().from_pack.is_empty() {
            let came: BTreeSet<String> = server.state().addons.iter().map(|a| a.file.clone()).collect();
            server.edit(|r| r.from_pack = came)?;
        }
        Ok(())
    }

    /// Looks up the page of the mods that came in the modpack or the folder. Without internet
    /// nothing happens: it can be asked for later.
    pub(crate) async fn name_addons(&self, server: &Arc<Server>) {
        self.refresh_addons(server);
        if self.unnamed(&server.id) > 0 {
            let _working = self.work(server, t!("Finding out what its mods are called"));
            let _ = tokio::time::timeout(NAMING, self.identify(&server.id)).await;
        }
        let (engine, one) = (self.clone(), server.clone());
        let _ = tokio::task::spawn_blocking(move || engine.follow_pack(&one)).await;
    }

    async fn copy_world(&self, server: &Arc<Server>, from: &Path) -> Result<()> {
        // If a modpack came first, it may call it something else.
        renew::follow_world(server, self.game(&server.record().game)?)?;
        // If it is another bonfire server's, it cannot be turned on while it is being copied.
        let source = self.servers().into_iter().find(|s| from.starts_with(s.files()));
        let _still = match &source {
            Some(source) => Some(self.hold(source).await?),
            None => None,
        };
        let (from, to) = (from.to_path_buf(), server.files().join(&server.record().world));
        let (progress, one) = (self.progress(server, t!("Copying your world")), server.clone());
        let copy = move || -> Result<()> {
            // One that cannot be understood is copied anyway: maybe the game can open it.
            ensure!(from.is_file() || from.join(worlds::LEVEL).is_file(), t!("It's no longer in {path}.", path = from.display()));
            let folder = || from.file_name().unwrap_or_default().to_string_lossy().into_owned();
            worlds::check_closed(&from, &worlds::open(&from).map_or_else(|_| folder(), |world| world.name))?;
            let parts = worlds::parts(&from)?;
            let total = parts.iter().map(|p| p.size()).fold(0, u64::saturating_add);
            files::check_room(&to, total)?;
            let on = adding(|done| progress(done, Some(total)));
            for part in &parts {
                one.left_out(&part.copy(&to, &on)?);
            }
            Ok(())
        };
        tokio::task::spawn_blocking(copy).await?.context(t!("Couldn't copy your world"))
    }

    /// Reserves the server something is copied from, which has to be off.
    async fn hold<'a>(&self, source: &'a Arc<Server>) -> Result<MutexGuard<'a, ()>> {
        let busy = source.busy.lock().await;
        ensure!(!source.state().phase.alive(), t!("Turn off “{name}” so it can be copied.", name = source.record().name));
        self.finish_cut(source).await?;
        Ok(busy)
    }

    async fn copy_folder(&self, server: &Arc<Server>, from: &Path, world: bool) -> Result<()> {
        // If it is another of bonfire's, it cannot be turned on while it is being copied.
        let source = self.servers().into_iter().find(|s| s.files() == from);
        let _still = match &source {
            Some(source) => Some(self.hold(source).await?),
            None => None,
        };
        let game = self.game(&server.record().game)?;
        // One exported and already unzipped.
        let exported = || from.ends_with("servidor") && from.with_file_name("bonfire.json").is_file();
        let leave = match (&source, &game.operator) {
            // A friend who joins here again will be given permission then, if due.
            (Some(_), Some(rules)) => vec![rules.file.clone()],
            (None, _) if exported() => strangers(game),
            _ => vec![],
        };
        let from = from.to_path_buf();
        let tree = tokio::task::spawn_blocking(move || Tree::open(&from)).await??;
        self.copy_tree(server, tree, Shape::Server, server.files(), world, leave).await
    }

    /// `leave` are the loose files that are not brought over.
    async fn copy_tree(
        &self,
        server: &Arc<Server>,
        tree: Tree,
        shape: Shape,
        to: PathBuf,
        world: bool,
        leave: Vec<String>,
    ) -> Result<()> {
        let name = server.record().world.clone();
        let (progress, one) = (self.progress(server, t!("Copying the files")), server.clone());
        let copy = move || -> Result<()> {
            if world {
                reachable(cut_off(&tree.broken, &name))?;
            }
            let goes = |to: &String| (world || !is_world(to, &name)) && !leave.iter().any(|file| files::same_name(file, to));
            let place = |file: &str| shape.place(file).filter(goes);
            let total = tree.weigh(&|file| place(file).is_some());
            files::check_room(&to, total)?;
            one.left_out(&tree.copy(&to, &place, &adding(|done| progress(done, Some(total))))?);
            Ok(())
        };
        tokio::task::spawn_blocking(copy).await?.context(t!("Couldn't copy the files"))
    }

    /// Sets up what a file brings. With `adopt`, what it says wins over what was assumed before
    /// opening it.
    async fn mount(&self, server: &Arc<Server>, path: &Path, adopt: bool) -> Result<()> {
        let opened = self.open_file(server, path).await?;
        if adopt {
            server.edit(|r| opened.found.fill(r))?;
        }
        let place = self.place(&server.record(), server.files())?;
        let whole = matches!(opened.contents, Contents::Files(_));
        let known = self.unload(server, opened, place, true).await?;
        if !known.is_empty() {
            server.edit(|r| r.addons = known)?;
        }
        // What a modpack says is good, as long as it is a folder of its own.
        let game = self.game(&server.record().game)?;
        if whole || renew::world_in(&server.files(), game).is_err() {
            renew::name_world(server, game)?;
        }
        Ok(())
    }

    pub(crate) async fn open_file(&self, server: &Arc<Server>, path: &Path) -> Result<Opened> {
        let _working = self.work(server, t!("Opening the file"));
        let (path, places) = (path.to_path_buf(), self.0.places.clone());
        let game = self.game(&server.record().game)?.clone();
        let open = move || {
            let found = detect::inspect(&path, &game)?.recognize(&places.instances());
            let tree = Tree::open(&found.path)?;
            let contents = match found.shape {
                Shape::Pack => packs::read(&tree)?.map(Contents::Pack),
                Shape::Instance => launchers::read(&tree)?.map(Contents::Instance),
                shape => Some(Contents::Files(shape)),
            };
            Ok(Opened { tree, contents: contents.context(t!("That file changed while it was being opened."))?, found })
        };
        tokio::task::spawn_blocking(open).await?
    }

    /// A place to set up the mods `record` can open.
    pub(crate) fn place(&self, record: &Record, root: PathBuf) -> Result<Place> {
        let mods = self.kind(record)?.addons.as_ref().map(|a| root.join(&a.folder));
        Ok(Place { mods, loaders: self.loaders_of(record)?, root })
    }

    /// Leaves in `place` what the file brought. Returns whatever another launcher knew about its
    /// mods.
    pub(crate) async fn unload(&self, server: &Arc<Server>, opened: Opened, place: Place, world: bool) -> Result<Vec<Installed>> {
        let Opened { tree, contents, .. } = opened;
        match contents {
            Contents::Files(shape) => {
                let leave = match shape {
                    Shape::Export => strangers(self.game(&server.record().game)?),
                    _ => vec![],
                };
                self.copy_tree(server, tree, shape, place.root, world, leave).await.map(|()| vec![])
            }
            Contents::Pack(pack) => self.unpack(server, tree, pack, place).await.map(|()| vec![]),
            Contents::Instance(instance) => self.take_from(server, tree, instance, place).await,
        }
    }

    /// Downloads what is missing from that version and leaves it ready. Whatever was there is not
    /// touched until the end.
    pub(crate) async fn install(&self, server: &Arc<Server>, version: &str, loader: Option<&str>) -> Result<()> {
        let source = self.kind(&server.record())?.source;
        ensure!(source != Source::Own, t!("This server was imported with its own program, and bonfire can't download it."));
        let Build { label, java, jvm, file, installer } = {
            let _working = self.work(server, t!("Looking for the version"));
            self.0.sources.build(source, version, loader).await?
        };
        let program = self.java_ready(server, java).await?;
        let http = &self.0.sources.http;
        let progress = self.progress(server, &t!("Downloading {name}", name = file.name));
        let start = if installer {
            let kind = &server.record().kind;
            let archive = self.0.dirs.downloads().join(format!("{kind}-{version}-{label}.jar"));
            http.download_all(vec![(file, archive.clone())], &progress).await?;
            let _working = self.work(server, &t!("Setting up {name}", name = self.kind(&server.record())?.name));
            let hear = |line: &str| server.state().push(Level::Info, line);
            let mut closing = self.0.closing.subscribe();
            let stop = async { _ = closing.wait_for(|closing| *closing).await };
            loaders::install(&program, &archive, &server.files(), &hear, stop).await?;
            let _ = std::fs::remove_file(&archive);
            loaders::start(&server.files(), source, version, &label)
                .context(t!("The installer finished, but it didn't leave the server where it was expected."))?
        } else {
            let jar = server.files().join("server.jar");
            // Fabric publishes no hash: at least, it has to be a program.
            let blind = file.hash == Hash::Unknown;
            let first = if blind { jar.with_extension("nuevo") } else { jar.clone() };
            http.download(&file, &first, &progress).await?;
            if blind && !jar::is_program(&first) {
                let _ = std::fs::remove_file(&first);
                bail!(t!("What {site} sent is not a server. Try again later.", site = site(&file.url)));
            }
            if blind {
                std::fs::rename(&first, &jar)?;
            }
            usual_start()
        };
        server.edit(|r| {
            r.version = version.to_string();
            r.build = Some(BuildInfo { label, java, jvm, start });
        })
    }

    /// The Java it is started with: the one the user chose, if it still works, or bonfire's.
    pub(crate) async fn java_for(&self, server: &Arc<Server>, build: &BuildInfo) -> Result<PathBuf> {
        let own = server.record().advanced.java.clone();
        match own.filter(|p| java::serves(p, build.java)) {
            Some(own) => Ok(own),
            None => self.java_ready(server, build.java).await,
        }
    }

    async fn java_ready(&self, server: &Arc<Server>, minimum: u32) -> Result<PathBuf> {
        let major = java::choose(minimum);
        let here = || java::find(&self.0.dirs, major, self.0.system_java);
        // Without waiting its turn: another server may be downloading a different one for minutes.
        if let Some(found) = here() {
            return Ok(found);
        }
        let _one = self.0.java.lock().await;
        // Whoever was ahead may have brought this same one.
        if let Some(found) = here() {
            return Ok(found);
        }
        let package = self.0.sources.java(major).await?;
        let progress = self.progress(server, &t!("Downloading {name}", name = package.name));
        java::install(&self.0.sources.http, &self.0.dirs, major, &package, &progress).await
    }

    /// The requested port if it is free, or the next one nobody uses.
    pub(crate) fn pick_port(&self, server: Option<&str>, game: &Profile, wanted: u16) -> Result<u16> {
        let first = game.ports[0];
        let others: Vec<u16> = self.servers().iter().filter(|s| server != Some(s.id.as_str())).map(|s| s.record().port).collect();
        (wanted..=wanted.saturating_add(3))
            .chain(first.number..=first.number.saturating_add(100))
            .find(|n| !others.contains(n) && tunnel::port_is_free(Port { proto: first.proto, number: *n }))
            .context(t!("There are no free ports left for the server."))
    }

    /// Writes the properties file and the icon right before starting.
    pub(crate) fn write_files(&self, server: &Server) -> Result<Launched> {
        self.refresh_addons(server);
        let (facts, record) = {
            let state = server.state();
            (self.launch_facts(&state), state.record.clone())
        };
        let game = self.game(&record.game)?;
        if let Some(rules) = &game.properties {
            let path = server.files().join(&rules.file);
            let mut lines = facts.properties.clone();
            // If not chosen in the window, the file wins, since it can be changed by hand. And it
            // is always written: without it, the game would start a new world.
            if !lines.contains_key(WORLD) {
                renew::follow_world(server, game)?;
                lines.insert(WORLD.into(), server.record().world.clone());
            }
            let before = files::read(&path)?.map(|raw| files::text(&raw)).unwrap_or_default();
            files::save(&path, properties::edit(&before, &lines).as_bytes())?;
            renew::follow_world(server, game)?;
        }
        if let Some(icon) = &game.icon {
            files::save(&server.files().join(icon), &self.icon_of(server)?)?;
        }
        if let Some(rules) = game.kind(&record.kind).ok().and_then(|k| k.shouts.as_ref()) {
            // Without this the server turns on just the same: no stopping for it.
            let _ = rules.keep_to(&server.files(), &server.record().world, record.lan);
        }
        Ok(facts)
    }

    /// Downloads the program of the same version again, in case something is missing or it got
    /// damaged. The world and the mods are not touched.
    pub async fn reinstall(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), t!("Turn off the server before downloading it again."));
        self.finish_cut(&server).await?;
        let record = server.record();
        self.install(&server, &record.version, record.loader.as_deref()).await?;
        self.changed(&server);
        Ok(())
    }

    /// Changes version, or downloads the same one again if another build came out. It makes a
    /// backup first, and then brings what was added up to date; what has no new version is turned
    /// off. Returns those names.
    pub async fn update(&self, id: &str, version: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), t!("Turn off the server before changing its version."));
        self.finish_cut(&server).await?;
        let record = server.record();
        ensure!(record.pack.is_none(), t!("This server follows its modpack, which decides the version."));
        ensure!(
            Version::parse(version) >= Version::parse(&record.version),
            t!("Minecraft can't go back to an earlier version without damaging the world.")
        );
        self.safeguard(&server, None).await?;
        let moved = version != record.version;
        // It is noted down before starting. If it is cut off, it is left half installed and
        // finished on return: with the new program and the old version noted, one older than the
        // world could be chosen.
        server.edit(|r| {
            (r.version, r.loader, r.build) = (version.into(), None, None);
            // What opened the previous version no longer exists.
            if moved {
                r.advanced.start = None;
            }
        })?;
        // A Java chosen by hand may be too old for the new one; `java_for` sees to it.
        if let Err(e) = self.install(&server, version, None).await {
            server.edit(|r| {
                (r.version, r.loader, r.build) = (record.version.clone(), record.loader.clone(), record.build.clone());
                r.advanced.start = record.advanced.start.clone();
            })?;
            return Err(e);
        }
        if moved {
            server.event(What::Updated(version.into()));
        }

        let mut left_out = vec![];
        for old in &server.record().addons {
            if let Ok(Some(_)) = self.renew(&server, old).await {
                continue;
            }
            // With one made for another version, the server may not start.
            let dir = self.addon_folder(&server)?;
            if moved && (old.waiting || addons::is_on(&dir, &old.file)) {
                addons::enable(&dir, &old.file, false)?;
                server.edit(|r| r.addons.iter_mut().filter(|a| a.file == old.file).for_each(|a| a.waiting = true))?;
                left_out.push(old.title.clone());
            }
        }
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(left_out)
    }
}

/// What a server made by someone else says about who played on it. Bringing it over would give
/// their people permission to be in charge here.
pub(crate) fn strangers(game: &Profile) -> Vec<String> {
    // Those in `.txt` are the lists from before 1.7.6. Minecraft still looks for them on turning on, and
    // adds whoever they name to the ones it has now.
    let more = ["usernamecache.json", "ops.txt", "white-list.txt", "banned-players.txt", "banned-ips.txt"];
    game.people.iter().cloned().chain(more.map(String::from)).collect()
}

pub(crate) fn same_group(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

pub(crate) fn check_group(group: &str) -> Result<String> {
    if group.trim().is_empty() { Ok(String::new()) } else { check_name(group) }
}

fn scratch(
    game: &Profile,
    kind: &str,
    version: &str,
    settings: &BTreeMap<String, Value>,
    world: Option<&Path>,
) -> Result<Record> {
    game.kind(kind)?;
    ensure!(Version::parse(version).is_some(), t!("Choose a version."));
    for (key, value) in settings {
        game.setting(key).with_context(|| t!("The setting “{key}” doesn't exist."))?.check(value)?;
    }
    let mut record = Record::new(String::new(), &game.id, kind, version);
    if let Some(path) = world {
        let world = worlds::open(path).context(t!("Couldn't read that world"))?;
        ensure!(
            world.fits(version),
            t!(
                "“{name}” is from version {version}. Choose that one or a newer one.",
                name = world.name,
                version = world.version.unwrap_or_default()
            )
        );
        follow(game, &mut record, &world)?;
        if world.folder.is_file() {
            record.settings.extend(game.map_settings.clone());
        }
    }
    // What was chosen in the window wins over what the world brought.
    record.settings.extend(settings.clone());
    Ok(record)
}

/// Notes that the world has to be copied, and carries on with the rules it had.
fn follow(game: &Profile, record: &mut Record, world: &World) -> Result<()> {
    worlds::check_closed(&world.folder, &world.name)?;
    let lines: Vec<(String, String)> = world.lines.clone().into_iter().collect();
    record.settings.extend(game.adopt(&record.version, &lines).0);
    // The rules changed names: those of the version that saved it apply.
    let version = world.version.as_ref().filter(|v| Version::parse(v).is_some()).unwrap_or(&record.version);
    record.applied = game.adopt_rules(version, &world.rules);
    record.settings.extend(record.applied.clone());
    record.todo.push(Task::World(world.folder.clone()));
    Ok(())
}

fn with_pack(game: &Profile, project: &Project, upload: &Upload) -> Record {
    // Opening the modpack will tell for sure; meanwhile, what its page says.
    let version = upload.games.iter().filter(|g| Version::parse(g).is_some()).max_by_key(|g| Version::parse(g));
    let kind = packs::guess(game, &upload.loaders);
    let mut record = Record::new(String::new(), &game.id, &kind, version.map_or("", String::as_str));
    record.pack = Some(PackInfo {
        provider: project.provider,
        project: project.id.clone(),
        slug: project.slug.clone(),
        title: project.title.clone(),
        upload: upload.id.clone(),
        version: upload.name.clone(),
        icon: project.icon.clone(),
    });
    record.todo.push(Task::Pack);
    record
}

fn import(game: &Profile, found: &Found) -> Result<Record> {
    ensure!(!found.running, t!("That server is on. Turn it off so all of it can be copied."));
    game.kind(&found.kind)?;
    ensure!(Version::parse(&found.version).is_some(), t!("Choose the {name} version of that server.", name = game.name));
    let mut record = match &found.record {
        Some(record) => record.detached(),
        None => Record::new(String::new(), &game.id, &found.kind, &found.version),
    };
    found.fill(&mut record);
    record.pack = found.pack.clone();
    record.port = found.port.unwrap_or_default();
    record.created = Local::now().naive_local();
    record.todo = vec![match found.shape {
        Shape::Server if found.path.is_dir() => Task::Folder { from: found.path.clone(), world: found.lost.is_none() },
        Shape::Export if found.path.is_dir() => Task::Folder { from: found.path.join("servidor"), world: found.lost.is_none() },
        _ => Task::Archive(found.path.clone()),
    }];
    if let Some(world) = &found.away {
        record.todo.push(Task::World(world.clone()));
    }
    if let Some(world) = found.follow.as_ref().and_then(|folder| found.saves.iter().find(|w| w.folder == *folder)) {
        follow(game, &mut record, world)?;
    }
    Ok(record)
}
