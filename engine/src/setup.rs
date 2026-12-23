//! Montar un servidor: desde cero, con un modpack o trayendo uno que ya existía.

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
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::MutexGuard;
use tunnel::Port;

/// Lo que se espera por los nombres de los mods antes de seguir sin ellos.
const NAMING: Duration = Duration::from_secs(30);

pub struct NewServer {
    pub name: String,
    pub flame: Flame,
    pub land: Land,
    pub group: String,
    pub game: String,
    pub memory: u32,
    /// El usuario aceptó él mismo las condiciones del juego.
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
    /// Lo que averiguó [`Engine::look`], quizá corregido por el usuario.
    Import(Box<Found>),
}

impl Found {
    /// Lo que pasa al servidor nuevo, menos lo que se eligió en la ventana.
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

/// Lo que hay que hacer con lo que trae un archivo.
enum Contents {
    Files(Shape),
    Pack(packs::Pack),
    Instance(launchers::Instance),
}

/// Un archivo o una carpeta, ya abierto y sin tocar nada todavía.
pub(crate) struct Opened {
    tree: Tree,
    contents: Contents,
    pub found: Found,
}

/// Dónde se monta algo y qué mods sabrá abrir.
pub(crate) struct Place {
    pub root: PathBuf,
    /// La carpeta de los mods. El Minecraft original no tiene.
    pub mods: Option<PathBuf>,
    pub loaders: Vec<String>,
}

/// Las carpetas de un mundo. Paper guarda aparte el Nether y el End.
///
/// Puede estar dentro de otra, como `mundos/isla`, y Windows no distingue las
/// mayúsculas.
pub(crate) fn is_world(name: &str, world: &str) -> bool {
    let (name, world) = (name.to_lowercase(), world.to_lowercase());
    let world = world.trim_matches('/');
    let Some(rest) = name.strip_prefix(world).filter(|_| !world.is_empty()) else { return false };
    ["", "_nether", "_the_end"].contains(&rest.split('/').next().unwrap_or_default())
}

/// De los bytes de cada archivo a los que van en total.
pub(crate) fn adding(on: impl Fn(u64)) -> impl Fn(u64) {
    let sum = AtomicU64::new(0);
    move |more| on(sum.fetch_add(more, Ordering::Relaxed) + more)
}

/// Lo que vale una lista de versiones antes de volver a pedirla.
const FRESH: Duration = Duration::from_secs(60 * 60);

impl Engine {
    /// Las versiones que se pueden instalar, de nueva a vieja.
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
            // Sin internet vale la de antes.
            Err(e) => known.map(|(_, list)| list).ok_or(e),
        }
    }

    /// Lo que habría que descargar: nombre y tamaño.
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

    /// Los mundos que hay en este PC, del jugado hace menos al más antiguo: los
    /// de quien juega solo, los de otros launchers y los de otros servidores.
    pub async fn worlds(&self, game: &str) -> Vec<World> {
        let Ok(Some(Import::Minecraft)) = self.game(game).map(|g| g.import) else { return vec![] };
        let own = self.servers().into_iter().map(|s| (s.record(), s.files())).filter(|(r, _)| r.game == game);
        let own: Vec<(String, PathBuf)> = own.map(|(r, files)| (r.name.clone(), files.join(&r.world))).collect();
        let places = self.0.places.clone();
        let search = move || {
            let mut all: Vec<World> = places.saves.iter().flat_map(|dir| worlds::under(dir)).collect();
            all.extend(launchers::worlds(&places.launchers));
            let of_server = |(name, folder): (String, PathBuf)| {
                Some(World { name, place: "Otro servidor".into(), ..worlds::read(&folder).ok()? })
            };
            all.extend(own.into_iter().filter_map(of_server));
            all.sort_by_key(|w| std::cmp::Reverse(w.last_played));
            all
        };
        tokio::task::spawn_blocking(search).await.unwrap_or_default()
    }

    /// El mundo que hay en una carpeta o en un mapa descargado.
    pub async fn read_world(&self, path: &Path) -> Result<World> {
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || worlds::open(&path)).await?
    }

    /// Averigua qué es una carpeta o un archivo, sin tocarlo.
    pub async fn look(&self, game: &str, path: &Path) -> Result<Found> {
        let (game, path, homes) = (self.game(game)?.clone(), path.to_path_buf(), self.0.places.launchers.clone());
        tokio::task::spawn_blocking(move || Ok(detect::inspect(&path, &game)?.recognize(&homes))).await?
    }

    /// Los servidores que ya hay en este PC y todavía no son de bonfire.
    pub async fn nearby(&self, game: &str) -> Vec<Found> {
        let Ok(game) = self.game(game).cloned() else { return vec![] };
        let (own, places) = (self.0.dirs.root.clone(), self.0.places.clone());
        let search = move || {
            let found = detect::nearby(&places.servers);
            let found = found.iter().filter(|p| !p.starts_with(&own)).filter_map(|p| detect::inspect(p, &game).ok());
            found.map(|f| f.recognize(&places.launchers)).collect()
        };
        tokio::task::spawn_blocking(search).await.unwrap_or_default()
    }

    /// Registra el servidor y lo monta por detrás. Devuelve su identificador.
    pub fn create(&self, new: NewServer) -> Result<String> {
        let game = self.game(&new.game)?;
        let accepted = matches!(&new.way, NewWay::Import(found) if found.accepted);
        ensure!(new.terms || accepted || game.terms.is_none(), "Falta aceptar las condiciones de uso de {}.", game.name);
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

    /// Le da carpeta y puerto y empieza a montarlo.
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
        let id = id.context("No se pudo elegir una carpeta.")?;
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

    /// Vuelve a intentar una instalación que falló, por donde iba.
    pub async fn retry(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        {
            let mut state = server.state();
            ensure!(matches!(state.phase, Phase::NotInstalled(_)), "Este servidor ya está instalado.");
            state.phase = Phase::Installing;
        }
        self.build_or_explain(&server).await;
        Ok(())
    }

    async fn build_or_explain(&self, server: &Arc<Server>) {
        let _busy = server.busy.lock().await;
        let result = self.build(server).await;
        self.refresh_addons(server);
        server.state().phase = match result {
            Ok(()) => Phase::Off,
            Err(e) => Phase::NotInstalled(Trouble::new("No se pudo instalar", explain(&e))),
        };
        self.changed(server);
    }

    /// Hace los pasos apuntados, instala lo que falte y firma las condiciones.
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
                    let info = server.record().pack.clone().context("No se sabe qué modpack era.")?;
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
        // Lo aceptó al crearlo, y lo copiado podía traer otra cosa.
        if let Some(terms) = &self.game(&record.game)?.terms {
            files::save(&server.files().join(&terms.file), terms.content.as_bytes())?;
        }
        self.name_addons(server).await;
        // Aunque no se sepa de qué modpack son, lo que vino con él no se confunde
        // con lo que se añada después.
        if server.record().from_pack.is_empty() {
            let came: BTreeSet<String> = server.state().addons.iter().map(|a| a.file.clone()).collect();
            server.edit(|r| r.from_pack = came)?;
        }
        Ok(())
    }

    /// Busca la página de los mods que venían en el modpack o en la carpeta. Si
    /// no hay internet no pasa nada: se puede pedir después.
    pub(crate) async fn name_addons(&self, server: &Arc<Server>) {
        self.refresh_addons(server);
        if self.unnamed(&server.id) > 0 {
            let _working = self.work(server, "Buscando cómo se llaman sus mods");
            let _ = tokio::time::timeout(NAMING, self.identify(&server.id)).await;
        }
        self.follow_pack(server);
    }

    async fn copy_world(&self, server: &Arc<Server>, from: &Path) -> Result<()> {
        // Si vino antes un modpack, puede llamarla de otra manera.
        renew::follow_world(server, self.game(&server.record().game)?)?;
        // Si es el de otro servidor de bonfire, no se puede encender mientras se copia.
        let source = self.servers().into_iter().find(|s| from.starts_with(s.files()));
        let _still = match &source {
            Some(source) => Some(self.hold(source).await?),
            None => None,
        };
        let (from, to) = (from.to_path_buf(), server.files().join(&server.record().world));
        let (progress, one) = (self.progress(server, "Copiando tu mundo"), server.clone());
        let copy = move || -> Result<()> {
            // Uno que no se entiende se copia igual: quizá el juego sí lo pueda abrir.
            ensure!(from.is_file() || from.join(worlds::LEVEL).is_file(), "Ya no está en {}.", from.display());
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
        tokio::task::spawn_blocking(copy).await?.context("No se pudo copiar tu mundo")
    }

    /// Reserva el servidor del que se copia algo, que tiene que estar apagado.
    async fn hold<'a>(&self, source: &'a Arc<Server>) -> Result<MutexGuard<'a, ()>> {
        let busy = source.busy.lock().await;
        ensure!(!source.state().phase.alive(), "Apaga «{}» para poder copiarlo.", source.record().name);
        self.finish_cut(source).await?;
        Ok(busy)
    }

    async fn copy_folder(&self, server: &Arc<Server>, from: &Path, world: bool) -> Result<()> {
        // Si es otro de bonfire, no se puede encender mientras se copia.
        let source = self.servers().into_iter().find(|s| s.files() == from);
        let _still = match &source {
            Some(source) => Some(self.hold(source).await?),
            None => None,
        };
        let game = self.game(&server.record().game)?;
        // Uno exportado y ya descomprimido.
        let exported = || from.ends_with("servidor") && from.with_file_name("bonfire.json").is_file();
        let leave = match (&source, &game.operator) {
            // Al amigo que vuelva a entrar aquí ya se le dará permiso, si toca.
            (Some(_), Some(rules)) => vec![rules.file.clone()],
            (None, _) if exported() => strangers(game),
            _ => vec![],
        };
        let from = from.to_path_buf();
        let tree = tokio::task::spawn_blocking(move || Tree::open(&from)).await??;
        self.copy_tree(server, tree, Shape::Server, server.files(), world, leave).await
    }

    /// `leave` son los archivos sueltos que no se traen.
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
        let (progress, one) = (self.progress(server, "Copiando los archivos"), server.clone());
        let copy = move || -> Result<()> {
            if world {
                reachable(cut_off(&tree.broken, &name))?;
            }
            let goes = |to: &String| (world || !is_world(to, &name)) && !leave.contains(to);
            let place = |file: &str| shape.place(file).filter(goes);
            let total = tree.weigh(&|file| place(file).is_some());
            files::check_room(&to, total)?;
            one.left_out(&tree.copy(&to, &place, &adding(|done| progress(done, Some(total))))?);
            Ok(())
        };
        tokio::task::spawn_blocking(copy).await?.context("No se pudieron copiar los archivos")
    }

    /// Monta lo que trae un archivo. Con `adopt`, lo que diga manda sobre lo que
    /// se suponía antes de abrirlo.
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
        // De un modpack vale lo que diga, mientras sea una carpeta suya.
        let game = self.game(&server.record().game)?;
        if whole || renew::world_in(&server.files(), game).is_err() {
            renew::name_world(server, game)?;
        }
        Ok(())
    }

    pub(crate) async fn open_file(&self, server: &Arc<Server>, path: &Path) -> Result<Opened> {
        let _working = self.work(server, "Abriendo el archivo");
        let (path, homes) = (path.to_path_buf(), self.0.places.launchers.clone());
        let game = self.game(&server.record().game)?.clone();
        let open = move || {
            let found = detect::inspect(&path, &game)?.recognize(&homes);
            let tree = Tree::open(&found.path)?;
            let contents = match found.shape {
                Shape::Pack => packs::read(&tree)?.map(Contents::Pack),
                Shape::Instance => launchers::read(&tree)?.map(Contents::Instance),
                shape => Some(Contents::Files(shape)),
            };
            Ok(Opened { tree, contents: contents.context("Ese archivo cambió mientras se abría.")?, found })
        };
        tokio::task::spawn_blocking(open).await?
    }

    /// Un sitio donde montar los mods que pueda abrir `record`.
    pub(crate) fn place(&self, record: &Record, root: PathBuf) -> Result<Place> {
        let mods = self.kind(record)?.addons.as_ref().map(|a| root.join(&a.folder));
        Ok(Place { mods, loaders: self.loaders_of(record)?, root })
    }

    /// Deja en `place` lo que traía el archivo. Devuelve lo que otro launcher
    /// supiera de sus mods.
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

    /// Descarga lo que falte de esa versión y la deja lista. Hasta el final no
    /// se toca lo que hubiera.
    pub(crate) async fn install(&self, server: &Arc<Server>, version: &str, loader: Option<&str>) -> Result<()> {
        let source = self.kind(&server.record())?.source;
        ensure!(source != Source::Own, "Este servidor se importó con su propio programa, y bonfire no sabe descargarlo.");
        let Build { label, java, jvm, file, installer } = {
            let _working = self.work(server, "Buscando la versión");
            self.0.sources.build(source, version, loader).await?
        };
        let program = self.java_ready(server, java).await?;
        let http = &self.0.sources.http;
        let progress = self.progress(server, &format!("Descargando {}", file.name));
        let start = if installer {
            let kind = &server.record().kind;
            let archive = self.0.dirs.downloads().join(format!("{kind}-{version}-{label}.jar"));
            http.download_all(vec![(file, archive.clone())], &progress).await?;
            let _working = self.work(server, &format!("Montando {}", self.kind(&server.record())?.name));
            let hear = |line: &str| server.state().push(Level::Info, line);
            let mut closing = self.0.closing.subscribe();
            let stop = async { _ = closing.wait_for(|closing| *closing).await };
            loaders::install(&program, &archive, &server.files(), &hear, stop).await?;
            let _ = std::fs::remove_file(&archive);
            loaders::start(&server.files(), source, version, &label)
                .context("El instalador terminó, pero no dejó el servidor donde se esperaba.")?
        } else {
            let jar = server.files().join("server.jar");
            // Fabric no publica ninguna huella: al menos, que sea un programa.
            let blind = file.hash == Hash::Unknown;
            let first = if blind { jar.with_extension("nuevo") } else { jar.clone() };
            http.download(&file, &first, &progress).await?;
            if blind && !jar::is_program(&first) {
                let _ = std::fs::remove_file(&first);
                bail!("Lo que mandó {} no es un servidor. Prueba más tarde.", site(&file.url));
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

    /// El Java con el que se arranca: el que eligió el usuario, si todavía
    /// sirve, o el de bonfire.
    pub(crate) async fn java_for(&self, server: &Arc<Server>, build: &BuildInfo) -> Result<PathBuf> {
        let own = server.record().advanced.java.clone();
        match own.filter(|p| java::serves(p, build.java)) {
            Some(own) => Ok(own),
            None => self.java_ready(server, build.java).await,
        }
    }

    async fn java_ready(&self, server: &Arc<Server>, minimum: u32) -> Result<PathBuf> {
        let major = java::choose(minimum);
        let _one = self.0.java.lock().await;
        if let Some(found) = java::find(&self.0.dirs, major, self.0.system_java) {
            return Ok(found);
        }
        let package = self.0.sources.java(major).await?;
        let progress = self.progress(server, &format!("Descargando {}", package.name));
        java::install(&self.0.sources.http, &self.0.dirs, major, &package, &progress).await
    }

    /// El puerto pedido si está libre o el siguiente que nadie use.
    pub(crate) fn pick_port(&self, server: Option<&str>, game: &Profile, wanted: u16) -> Result<u16> {
        let first = game.ports[0];
        let others: Vec<u16> = self.servers().iter().filter(|s| server != Some(s.id.as_str())).map(|s| s.record().port).collect();
        (wanted..=wanted.saturating_add(3))
            .chain(first.number..=first.number.saturating_add(100))
            .find(|n| !others.contains(n) && tunnel::port_is_free(Port { proto: first.proto, number: *n }))
            .context("No queda ningún puerto libre para el servidor.")
    }

    /// Escribe el archivo de propiedades y el icono justo antes de arrancar.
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
            // Si no se eligió en la ventana, manda el archivo, que se puede cambiar a
            // mano. Y se escribe siempre: sin él, el juego empezaría un mundo nuevo.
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
            // Sin esto el servidor enciende igual: no se para por ello.
            let _ = rules.keep_to(&server.files(), &server.record().world, record.lan);
        }
        Ok(facts)
    }

    /// Vuelve a bajar el programa de la misma versión, por si le falta algo o se
    /// dañó. El mundo y los mods no se tocan.
    pub async fn reinstall(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), "Apaga el servidor antes de descargarlo otra vez.");
        self.finish_cut(&server).await?;
        let record = server.record();
        self.install(&server, &record.version, record.loader.as_deref()).await?;
        self.changed(&server);
        Ok(())
    }

    /// Cambia de versión, o vuelve a bajar la misma si salió otra compilación.
    /// Antes guarda una copia, y después pone al día lo añadido; lo que no tenga
    /// versión nueva se apaga. Devuelve esos nombres.
    pub async fn update(&self, id: &str, version: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), "Apaga el servidor antes de cambiar de versión.");
        self.finish_cut(&server).await?;
        let record = server.record();
        ensure!(record.pack.is_none(), "Este servidor sigue a su modpack, que es quien decide la versión.");
        ensure!(
            Version::parse(version) >= Version::parse(&record.version),
            "Minecraft no puede volver a una versión anterior sin dañar el mundo."
        );
        self.safeguard(&server, None).await?;
        let moved = version != record.version;
        // Se apunta antes de empezar. Si se corta, queda a medio instalar y se
        // termina al volver: con el programa nuevo y la versión de antes apuntada,
        // se podría elegir una más vieja que el mundo.
        server.edit(|r| {
            (r.version, r.loader, r.build) = (version.into(), None, None);
            // Lo que abría la versión anterior ya no existe.
            if moved {
                r.advanced.start = None;
            }
        })?;
        // Un Java elegido a mano puede ser viejo para la nueva; `java_for` lo ve.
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
            // Con uno hecho para otra versión, el servidor puede no arrancar.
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

/// Lo que un servidor hecho por otra persona cuenta de quien jugaba en él. Traerlo
/// le daría a su gente permiso para mandar aquí.
fn strangers(game: &Profile) -> Vec<String> {
    game.people.iter().cloned().chain(["usernamecache.json".into()]).collect()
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
    ensure!(Version::parse(version).is_some(), "Elige una versión.");
    for (key, value) in settings {
        game.setting(key).with_context(|| format!("No existe el ajuste «{key}»."))?.check(value)?;
    }
    let mut record = Record::new(String::new(), &game.id, kind, version);
    if let Some(path) = world {
        let world = worlds::open(path).context("No se pudo leer ese mundo")?;
        ensure!(
            world.fits(version),
            "«{}» es de la versión {}. Elige esa o una más nueva.",
            world.name,
            world.version.unwrap_or_default()
        );
        follow(game, &mut record, &world)?;
        if world.folder.is_file() {
            record.settings.extend(game.map_settings.clone());
        }
    }
    // Lo que se eligió en la ventana manda sobre lo que traía el mundo.
    record.settings.extend(settings.clone());
    Ok(record)
}

/// Deja apuntado que hay que copiar ese mundo, y sigue con las reglas que tenía.
fn follow(game: &Profile, record: &mut Record, world: &World) -> Result<()> {
    worlds::check_closed(&world.folder, &world.name)?;
    let lines: Vec<(String, String)> = world.lines.clone().into_iter().collect();
    record.settings.extend(game.adopt(&record.version, &lines).0);
    // Las reglas cambiaron de nombre: valen los de la versión que lo guardó.
    let version = world.version.as_ref().filter(|v| Version::parse(v).is_some()).unwrap_or(&record.version);
    record.applied = game.adopt_rules(version, &world.rules);
    record.settings.extend(record.applied.clone());
    record.todo.push(Task::World(world.folder.clone()));
    Ok(())
}

fn with_pack(game: &Profile, project: &Project, upload: &Upload) -> Record {
    // Al abrir el modpack se sabrá seguro; mientras, lo que dice su página.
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
    ensure!(!found.running, "Ese servidor está encendido. Apágalo para poder copiarlo entero.");
    game.kind(&found.kind)?;
    ensure!(Version::parse(&found.version).is_some(), "Elige la versión de {} de ese servidor.", game.name);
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
