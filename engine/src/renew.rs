//! Cambiar un modpack de versión sin perder el mundo. Lo nuevo se prepara en
//! una carpeta aparte y lo que había espera unos días en otra, por si algo sale
//! mal y hay que volver.

use crate::addons::{self, Addon, Installed};
use crate::backup;
use crate::detect::Found;
use crate::engine::Engine;
use crate::files::{self, discard, relocate};
use crate::launchers;
use crate::profile::{Profile, Source};
use crate::properties::{self, WORLD};
use crate::providers::Upload;
use crate::server::{Before, PackInfo, Record, Server, What};
use crate::setup::is_world;
use crate::version::Version;
use anyhow::{Context, Result, anyhow, ensure};
use chrono::{Local, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Los días que se guarda la versión de antes.
pub const UNDO_DAYS: i64 = 7;
/// La carpeta de los mods de un servidor con modpack.
const MODS: &str = "mods";
/// Las carpetas que solo escribe el autor del modpack. Se cambian enteras: si se
/// mezclaran dos versiones, quedarían órdenes para mods que ya no están.
const WHOLE: [&str; 4] = [MODS, "kubejs", "scripts", "defaultconfigs"];
/// Algunos servidores se abren con este archivo, y el nuevo se llama igual.
const PROGRAM: &str = "server.jar";
const TRAIL: &str = "volver.json";

/// Lo que hace falta para volver atrás, junto a los archivos de entonces.
#[derive(Serialize, Deserialize)]
struct Trail {
    record: Record,
    /// Los archivos que no había, y que al volver sobran.
    added: Vec<String>,
}

/// De dónde sale la otra versión.
#[derive(Clone, PartialEq, Debug)]
pub enum PackFrom {
    /// Una de las publicadas.
    Upload(Upload),
    /// Un paquete para servidores, un modpack descargado o la instancia de otro
    /// launcher.
    File(PathBuf),
}

/// Los mods que cambiaron, por su nombre.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct PackChange {
    /// Vacía si el archivo no lo decía.
    pub version: String,
    pub updated: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Los añadió el usuario, y siguen ahí.
    pub kept: Vec<String>,
    /// Cambió Minecraft, así que los del usuario quedaron apagados.
    pub waiting: bool,
}

/// Qué hacer con los mods de antes.
#[derive(PartialEq, Debug, Default)]
struct Plan {
    change: PackChange,
    /// Los archivos que se llevan a la versión nueva.
    keep: Vec<String>,
    /// Los que el usuario tenía apagados.
    off: Vec<String>,
    /// Cuántos de los de antes siguen estando.
    shared: usize,
}

/// `from_pack` son los que vinieron con el modpack: los demás se quedan.
fn compare(old: &[Addon], new: &[Addon], from_pack: &BTreeSet<String>) -> Plan {
    let twin = |one: &Addon, all: &[Addon]| all.iter().position(|a| a.file == one.file || a.info.same(&one.info));
    let mut plan = Plan::default();
    for one in old {
        let title = one.title().to_string();
        let Some(next) = twin(one, new).map(|at| &new[at]) else {
            if !from_pack.contains(&one.file) {
                plan.change.kept.push(title);
                plan.keep.push(one.file.clone());
            } else if one.enabled {
                // Si estaba apagado, para el servidor no cambia nada.
                plan.change.removed.push(title);
            }
            continue;
        };
        plan.shared += 1;
        if (&next.file, next.size) != (&one.file, one.size) {
            plan.change.updated.push(title);
        }
        // Los que apagó bonfire los decide otra vez la versión nueva, salvo que
        // sigan siendo solo para jugar: encendidos podrían no dejarlo abrir.
        let useless = |a: &Addon| a.record.as_ref().is_some_and(|r| r.for_players);
        let waiting = one.record.as_ref().is_some_and(|r| r.waiting);
        let ours = one.info.client_only || waiting || useless(one) && !useless(next);
        if next.enabled && !one.enabled && !ours {
            plan.off.push(next.file.clone());
        }
    }
    let added = new.iter().filter(|a| a.enabled && twin(a, old).is_none());
    plan.change.added = added.map(|a| a.title().to_string()).collect();
    plan
}

/// Las palabras de un texto que parecen una versión: `3.4` o `v3.4b`.
fn versions(text: &str) -> impl Iterator<Item = &str> {
    let looks = |word: &&str| {
        let number = word.trim_start_matches(['v', 'V']);
        number.starts_with(|c: char| c.is_ascii_digit())
            && number.contains('.')
            && number.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
    };
    text.split(|c: char| c.is_whitespace() || "-_+()[]".contains(c)).filter(looks)
}

/// La versión que dice el nombre de un archivo, que no es la de Minecraft:
/// `Cursed Walking - 1.20.1 - v3.4 Server Pack.zip`.
pub(crate) fn version_in(path: &Path, game: &str) -> Option<String> {
    let name = path.file_stem()?.to_string_lossy().into_owned();
    versions(&name).find(|v| v.trim_start_matches(['v', 'V']) != game).map(String::from)
}

/// Cuál de dos versiones de un modpack es más nueva, si sus números lo dicen.
/// «v3.3» y «3.3 (patch)» cuentan como la misma.
pub fn pack_order(one: &str, other: &str) -> Option<Ordering> {
    let numbers = |text: &str| -> Option<Vec<u32>> {
        let word = versions(text).next()?.trim_start_matches(['v', 'V']);
        let mut all: Vec<u32> = word.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        while all.last() == Some(&0) {
            all.pop();
        }
        Some(all)
    };
    if one == other {
        return Some(Ordering::Equal);
    }
    Some(numbers(one)?.cmp(&numbers(other)?))
}

/// Lo que ya está preparado y este servidor va a usar. No pasan los mundos, ni
/// los archivos sueltos que ya están: son sus ajustes. Tampoco las listas de quién
/// entra y quién manda, aunque no haya ninguna.
fn useful(fresh: &Path, root: &Path, left: &[String], worlds: &[String]) -> Result<Vec<String>> {
    let mut files = backup::contents(fresh, left)?;
    files.retain(|file| {
        let whole = file.split_once('/').is_some_and(|(folder, _)| WHOLE.contains(&folder));
        !whole && !worlds.iter().any(|w| is_world(file, w)) && (file.contains('/') || !root.join(file).exists())
    });
    Ok(files)
}

/// Pone lo de `fresh` en `root` y deja en `old` lo que ocupaba su lugar.
fn exchange(fresh: &Path, root: &Path, old: &Path, files: &[String]) -> Result<()> {
    for folder in WHOLE.iter().filter(|f| fresh.join(f).is_dir()) {
        let (here, aside) = (root.join(folder), old.join(folder));
        match here.exists() {
            true => relocate(&here, &aside)?,
            // Vacía dice que no había: al volver, la de ahora se va.
            false => std::fs::create_dir_all(&aside)?,
        }
        relocate(&fresh.join(folder), &here)?;
    }
    for file in files {
        let to = root.join(file);
        if to.exists() {
            relocate(&to, &old.join(file))?;
        }
        relocate(&fresh.join(file), &to)?;
    }
    Ok(())
}

/// Lo contrario. Si se corta a la mitad, se puede repetir.
fn put_back(server: &Server, trail: Trail) -> Result<()> {
    let (old, root) = (server.old(), server.files());
    for folder in WHOLE.iter().filter(|f| old.join(f).is_dir()) {
        // Se aparta entera: borrándola aquí, un archivo en uso la dejaría a medias.
        let (here, gone) = (root.join(folder), server.stage().join(folder));
        discard(&gone)?;
        if here.exists() {
            relocate(&here, &gone)?;
        }
        relocate(&old.join(folder), &here)?;
    }
    for file in &trail.added {
        let _ = std::fs::remove_file(root.join(file));
    }
    for file in backup::contents(&old, &[TRAIL.into()])? {
        relocate(&old.join(&file), &root.join(&file))?;
    }
    let was = trail.record;
    // El nombre, los amigos y los ajustes son los de ahora.
    server.edit(|r| {
        if r.era != was.era {
            r.turn(Some(was.era));
        }
        (r.kind, r.version, r.loader, r.build) = (was.kind, was.version, was.loader, was.build);
        (r.pack, r.from_pack, r.loose) = (was.pack, was.from_pack, was.loose);
        (r.addons, r.strangers) = (was.addons, was.strangers);
        (r.advanced.start, r.before) = (was.advanced.start, None);
    })?;
    forget_trail(server)?;
    // Si no se dejan borrar, solo ocupan sitio.
    let _ = (discard(&old), discard(&server.stage()));
    Ok(())
}

/// Mientras exista, algo quedó a medias o se puede volver atrás. Por eso es lo
/// primero que se borra.
fn forget_trail(server: &Server) -> Result<()> {
    match std::fs::remove_file(server.old().join(TRAIL)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e).context("No se pudo olvidar la versión de antes"),
        _ => Ok(()),
    }
}

/// La versión de antes ya no hace falta.
fn forget(server: &Server) -> Result<()> {
    forget_trail(server)?;
    server.edit(|r| r.before = None)?;
    discard(&server.old())
}

/// Un cambio que no llegó al final se deshace, y volver atrás se termina. Dice si
/// tuvo que hacer algo.
fn recover(server: &Server) -> Result<bool> {
    let _ = discard(&server.stage());
    if server.record().before.is_some() {
        return Ok(false);
    }
    if let Some(trail) = files::read_json(&server.old().join(TRAIL))? {
        put_back(server, trail)?;
        return Ok(true);
    }
    // Si no se deja borrar, solo ocupa sitio.
    let _ = discard(&server.old());
    Ok(false)
}

/// Arregla lo que se cortó a la mitad, aunque fuera por un corte de luz. Sin esto
/// no se puede encender: el mundo se abriría con los mods de otra versión. Dice
/// si tuvo que hacer algo.
pub(crate) fn settle(server: &Server, game: &Profile) -> Result<bool> {
    let restored = backup::recover(&server.files()).context("Una copia quedó a medio restaurar")?;
    let back = server.record().before.as_ref().is_some_and(|b| b.back);
    if restored {
        accept_world(server, game, if back { arrive } else { |_| () })?;
    } else if back {
        server.edit(stay)?;
    }
    Ok(recover(server).context("El modpack quedó a medio cambiar")? || restored)
}

/// Ya está el mundo de la versión de antes: solo queda seguir hasta ella.
fn arrive(record: &mut Record) {
    record.before = None;
}

/// No llegó a cambiar nada, así que se puede volver a pedir.
fn stay(record: &mut Record) {
    if let Some(before) = &mut record.before {
        before.back = false;
    }
}

/// En qué carpeta está el mundo, según el archivo del juego. `None` si no hay
/// archivo.
pub(crate) fn world_in(root: &Path, game: &Profile) -> Result<Option<String>> {
    let Some(rules) = &game.properties else { return Ok(None) };
    let Some(raw) = files::read(&root.join(&rules.file))? else { return Ok(None) };
    let world = properties::world(&properties::read(&files::text(&raw)));
    // Ni las copias ni los cambios de versión lo tocarían.
    world.map(Some).map_err(|out| {
        anyhow!(
            "{} dice que el mundo está en «{out}», y eso no es una carpeta de este servidor. Cópialo dentro y pon en {WORLD} solo el nombre de su carpeta.",
            rules.file
        )
    })
}

/// Escribe en el archivo del juego en qué carpeta está el mundo. Lo que decía puede
/// valer solo donde estaba antes.
pub(crate) fn name_world(server: &Server, game: &Profile) -> Result<()> {
    let Some(rules) = &game.properties else { return Ok(()) };
    let bukkit = server.files().join(properties::BUKKIT);
    if let Some(yml) = files::read(&bukkit)?.map(|raw| files::text(&raw)).filter(|yml| properties::container(yml).is_some()) {
        files::save(&bukkit, properties::contained(&yml).as_bytes())?;
    }
    let (path, world) = (server.files().join(&rules.file), server.record().world.clone());
    let Some(raw) = files::read(&path)? else { return Ok(()) };
    let before = files::text(&raw);
    if properties::world(&properties::read(&before)).as_ref() == Ok(&world) {
        return Ok(());
    }
    files::save(&path, properties::edit(&before, &[(WORLD.to_string(), world)].into()).as_bytes())
}

/// Un modpack puede traer su mundo en otra carpeta, y también la puede cambiar
/// alguien a mano.
pub(crate) fn follow_world(server: &Server, game: &Profile) -> Result<()> {
    match world_in(&server.files(), game)? {
        Some(world) if world != server.record().world => server.edit(|r| r.world = world),
        _ => Ok(()),
    }
}

/// El mundo de una copia trae sus reglas, y hay que mandarlas todas otra vez. Si
/// entonces estaba en otra carpeta, vuelve a ser esa: con el nombre de ahora se
/// abriría un mundo vacío. `also` se apunta a la vez.
pub(crate) fn accept_world(server: &Server, game: &Profile, also: fn(&mut Record)) -> Result<()> {
    let then = world_in(&server.files(), game)?;
    server.edit(|r| {
        also(r);
        r.applied.clear();
        if let Some(world) = then {
            if let Some(chosen) = r.advanced.properties.get_mut(WORLD) {
                chosen.clone_from(&world);
            }
            r.world = world;
        }
    })
}

impl Found {
    /// La versión de su modpack, según él mismo o según el nombre del archivo.
    /// Vacía si no hay forma de saberla.
    pub fn pack_version(&self) -> String {
        let told = self.pack.as_ref().map(|p| p.version.clone()).filter(|v| !v.is_empty());
        told.or_else(|| version_in(&self.path, &self.version)).unwrap_or_default()
    }
}

impl Engine {
    /// Las versiones publicadas de un modpack que ya tiene un servidor.
    pub async fn pack_versions(&self, pack: &PackInfo) -> Result<Vec<Upload>> {
        let all = self.shop().pack_uploads(pack.provider, &pack.project).await?;
        ensure!(!all.is_empty(), "{} ya no tiene ninguna versión publicada.", pack.title);
        Ok(all)
    }

    /// Apunta de qué modpack son los mods de un servidor y cuáles trajo él, si
    /// se puede saber.
    pub(crate) fn follow_pack(&self, server: &Server) {
        let record = server.record();
        let known = record.pack.clone().filter(|pack| !pack.version.is_empty());
        if record.loose || record.build.is_none() || (known.is_some() && !record.from_pack.is_empty()) {
            return;
        }
        let files: Vec<String> = server.state().addons.iter().map(|a| a.file.clone()).collect();
        let same = |pack: &PackInfo| record.pack.as_ref().is_none_or(|known| known.is(pack));
        let found = launchers::pack_of(&self.0.places.launchers, &files).filter(|(pack, _)| same(pack));
        let (pack, own) = match (found, known) {
            (Some((_, own)), Some(known)) => (known, own),
            (Some((pack, own)), None) => (pack, own),
            (None, Some(known)) => (known, files.into_iter().collect()),
            (None, None) => return,
        };
        server.mark(|r| (r.pack, r.from_pack) = (Some(pack), own));
    }

    /// Sus mods se cuidan uno a uno, como si no fueran de un modpack.
    pub async fn leave_pack(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        self.finish_cut(&server).await?;
        let one = server.clone();
        tokio::task::spawn_blocking(move || forget(&one)).await??;
        server.edit(|r| {
            (r.pack, r.loose) = (None, true);
            r.from_pack.clear();
        })?;
        self.changed(&server);
        Ok(())
    }

    /// Pone los mods y la configuración de otra versión del modpack. Se quedan
    /// el mundo, los ajustes y los mods que añadió el usuario.
    pub async fn change_pack(&self, id: &str, from: PackFrom) -> Result<PackChange> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), "Apaga el servidor antes de cambiar el modpack.");
        discard(&server.stage())?;
        self.finish_cut(&server).await?;
        // Alguien pudo meter o quitar un mod a mano con la ventana abierta.
        self.refresh_addons(&server);
        let result = match from {
            PackFrom::File(path) => self.change_to(&server, &path, None).await,
            PackFrom::Upload(upload) => {
                let known = server.record().pack.clone().context("Este servidor no sigue a ningún modpack.")?;
                let next = PackInfo { upload: upload.id, version: upload.name, ..known };
                let archive = self.fetch_pack(&server, &next).await?;
                let result = self.change_to(&server, &archive, Some(next)).await;
                let _ = std::fs::remove_file(archive);
                result
            }
        };
        let _ = discard(&server.stage());
        self.refresh_addons(&server);
        self.changed(&server);
        result
    }

    /// Con qué se abrirá, que puede no ser lo de ahora.
    fn next_program(&self, record: &Record, found: &Found) -> Result<Record> {
        let mut next = Record { before: None, ..record.clone() };
        let own = |kind: &str| Ok::<_, anyhow::Error>(self.game(&record.game)?.kind(kind)?.source == Source::Own);
        // Un paquete para servidores no siempre lo dice, y entonces es el mismo.
        if own(&found.kind)? || found.version.is_empty() {
            return Ok(next);
        }
        if own(&record.kind)? {
            ensure!(
                found.version == record.version,
                "Esa versión es para Minecraft {}, y este servidor se abre con su propio programa, que es para la {}.",
                found.version,
                record.version
            );
            return Ok(next);
        }
        ensure!(
            Version::parse(&found.version) >= Version::parse(&record.version),
            "Esa versión es para Minecraft {}, y volver atrás desde la {} dañaría el mundo.",
            found.version,
            record.version
        );
        (next.kind, next.version) = (found.kind.clone(), found.version.clone());
        next.loader = found.loader.clone().or(record.loader.clone().filter(|_| next.kind == record.kind));
        Ok(next)
    }

    async fn change_to(&self, server: &Arc<Server>, path: &Path, told: Option<PackInfo>) -> Result<PackChange> {
        let record = server.record();
        let opened = self.open_file(server, path).await?;
        let found = &opened.found;
        if let (Some(now), Some(other)) = (&record.pack, &found.pack) {
            ensure!(now.is(other), "Eso es {}, y este servidor lleva {}.", other.title, now.title);
        }
        let next = self.next_program(&record, found)?;
        let pack = match told.or(found.pack.clone()) {
            Some(pack) if !pack.version.is_empty() => Some(pack),
            other => {
                let version = found.pack_version();
                other.or(record.pack.clone()).map(|pack| PackInfo { upload: String::new(), version, ..pack })
            }
        };
        let icon = record.pack.as_ref().and_then(|p| p.icon.clone());
        let pack = pack.map(|pack| PackInfo { icon: pack.icon.or(icon), ..pack });
        let mut worlds = vec![record.world.clone(), found.world.clone()];

        // Todo llega antes a su propia carpeta: si falla, aquí no pasó nada.
        let place = self.place(&next, server.stage())?;
        let mods = place.mods.clone().filter(|m| m.ends_with(MODS)).context("Ese archivo no es de un servidor con mods.")?;
        std::fs::create_dir_all(&mods)?;
        let known = self.unload(server, opened, place, false).await?;
        for root in [server.files(), server.stage()] {
            worlds.extend(world_in(&root, self.game(&record.game)?)?);
        }
        let (old, records) = (server.state().addons.clone(), known.clone());
        let came = |file: &String| record.of_pack(file) || record.from_pack.contains(file);
        let own = old.iter().map(|a| a.file.clone()).filter(came).collect();
        let was = old.clone();
        let look = move || {
            let new = addons::list(&mods, &records, &[]);
            let plan = compare(&was, &new, &own);
            (plan, new.into_iter().map(|a| a.file).collect::<BTreeSet<_>>())
        };
        let (mut plan, files) = tokio::task::spawn_blocking(look).await?;
        ensure!(!files.is_empty(), "Ese archivo no lleva mods.");
        let (shared, lost) = (plan.shared, plan.change.removed.len());
        ensure!(
            lost <= shared * 2,
            "Parece otro modpack: solo trae {shared} de los {} mods que usa este servidor.",
            shared + lost
        );
        let moved = next.version != record.version;
        plan.change.version = pack.as_ref().map(|p| p.version.clone()).unwrap_or_default();
        plan.change.waiting = moved && !plan.keep.is_empty();

        // Aunque todavía no haya mundo: al volver, tampoco lo habrá.
        let copy = self.safeguard(server, None).await?.context("Este servidor no tiene ningún archivo.")?;
        // La de antes de la de ahora.
        forget(server)?;
        if let Err(e) = self.put_in(server, &next, &plan, &worlds).await {
            recover(server)
                .context("No se pudo cambiar el modpack ni volver atrás. Se intenta otra vez al encender el servidor.")?;
            return Err(e.context("No se pudo cambiar el modpack. Todo quedó como estaba."));
        }

        server.edit(|r| {
            let mut mine: Vec<Installed> = r.addons.iter().filter(|a| plan.keep.contains(&a.file)).cloned().collect();
            // Los que ya estaban apagados lo siguen estando cuando haya otra versión.
            let on = |file: &str| old.iter().any(|a| a.file == file && a.enabled);
            mine.iter_mut().filter(|a| moved && on(&a.file)).for_each(|a| a.waiting = true);
            r.turn(None);
            r.addons = known.into_iter().chain(mine).collect();
            r.strangers.retain(|file| plan.keep.contains(file));
            (r.pack, r.from_pack, r.loose) = (pack.clone(), files, false);
            let version = record.pack.as_ref().map(|p| p.version.clone()).unwrap_or_default();
            r.before = Some(Before { at: Local::now().naive_local(), version, copy: copy.file, back: false });
        })?;
        if let Some(PackInfo { title, version, .. }) = pack {
            server.event(What::PackChanged { title, version });
        }
        self.name_addons(server).await;
        Ok(plan.change)
    }

    /// Lo que ya está preparado pasa a ser lo que usa el servidor.
    async fn put_in(&self, server: &Arc<Server>, next: &Record, plan: &Plan, worlds: &[String]) -> Result<()> {
        let record = server.record();
        let (root, old, fresh) = (server.files(), server.old(), server.stage());
        let files = useful(&fresh, &root, &self.game(&record.game)?.uncopied(), worlds)?;
        let added = files.iter().filter(|file| !root.join(file).exists()).cloned().collect();

        let label = record.build.as_ref().map(|b| b.label.clone());
        let same_loader = next.loader.is_none() || next.loader == record.loader || next.loader == label;
        let moved = next.version != record.version;
        let other_program = moved || next.kind != record.kind || !same_loader;
        std::fs::create_dir_all(&old)?;
        if other_program && root.join(PROGRAM).exists() {
            // Antes de apuntar que se puede volver: a medio copiar no serviría.
            std::fs::copy(root.join(PROGRAM), old.join(PROGRAM))?;
            files::flush(&old.join(PROGRAM))?;
        }
        files::save_json(&old.join(TRAIL), &Trail { record: Record::clone(&record), added })?;
        if other_program {
            server.edit(|r| {
                (r.kind, r.loader) = (next.kind.clone(), next.loader.clone());
                // Lo que abría la versión anterior puede no existir ya.
                r.advanced.start = None;
            })?;
            self.install(server, &next.version, next.loader.as_deref()).await?;
        }
        let _working = self.work(server, "Cambiando los mods");
        let (keep, off) = (plan.keep.clone(), plan.off.clone());
        let swap = move || {
            exchange(&fresh, &root, &old, &files)?;
            let (here, before) = (root.join(MODS), old.join(MODS));
            for file in keep {
                let from = addons::find(&before, &file)?;
                std::fs::copy(&from, here.join(from.file_name().unwrap_or_default()))?;
                // Están hechos para el Minecraft de antes.
                if moved {
                    addons::enable(&here, &file, false)?;
                }
            }
            off.iter().try_for_each(|file| addons::enable(&here, file, false))
        };
        tokio::task::spawn_blocking(swap).await?
    }

    /// Vuelve a la versión del modpack que había antes, con el mundo de entonces.
    /// Lo de ahora queda en una copia. Con `anyway`, si no se puede copiar, queda
    /// aparte en una carpeta, y se devuelve cuál.
    pub async fn undo_pack(&self, id: &str, anyway: bool) -> Result<Option<PathBuf>> {
        const GONE: &str = "La versión de antes ya no se guarda.";
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), "Apaga el servidor antes de cambiar el modpack.");
        self.finish_cut(&server).await?;
        let before = server.record().before.clone().context(GONE)?;
        let trail: Trail = files::read_json(&server.old().join(TRAIL))?.context(GONE)?;
        let kept = backup::opens(&self.0.dirs.backups(id).join(&before.copy));
        ensure!(kept, "Falta la copia del mundo de entonces, y con el de ahora esa versión podría dañarlo.");
        // Se apunta antes: si se corta con ese mundo ya puesto, hay que terminar de
        // volver, porque los mods de ahora lo estropearían.
        server.edit(|r| r.before.iter_mut().for_each(|b| b.back = true))?;
        let aside = self.bring_back(&server, &before.copy, anyway, arrive).await?;
        let pack = trail.record.pack.clone();
        {
            let _working = self.work(&server, "Volviendo a la versión de antes");
            let one = server.clone();
            let done = tokio::task::spawn_blocking(move || put_back(&one, trail)).await?;
            done.context("Falta terminar de volver. Se intenta otra vez al encender el servidor.")?;
        }
        if let Some(PackInfo { title, version, .. }) = pack {
            server.event(What::PackChanged { title, version });
        }
        self.refresh_addons(&server);
        self.changed(&server);
        Ok(aside)
    }

    /// Lo que se cortó la última vez va antes que cualquier otra cosa.
    pub(crate) async fn finish_cut(&self, server: &Arc<Server>) -> Result<()> {
        let (one, game) = (server.clone(), self.game(&server.record().game)?.clone());
        if tokio::task::spawn_blocking(move || settle(&one, &game)).await?? {
            self.refresh_addons(server);
        }
        Ok(())
    }

    pub(crate) fn forget_old_pack(&self, server: &Server, now: NaiveDateTime) {
        let due = server.record().before.as_ref().is_some_and(|b| (now - b.at).num_days() >= UNDO_DAYS);
        if due && let Ok(_busy) = server.busy.try_lock() {
            let _ = forget(server);
            self.touch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jar::JarInfo;
    use crate::tree::tests::{put, temp};

    fn addon(file: &str, id: &str, enabled: bool) -> Addon {
        let info = JarInfo { ids: vec![id.into()], name: Some(id.to_uppercase()), ..JarInfo::default() };
        Addon { file: file.into(), enabled, size: 1, changed: None, record: None, info: info.into() }
    }

    #[test]
    fn compara_dos_versiones_del_modpack() {
        let old = [
            addon("a-1.jar", "a", true),
            addon("b-1.jar", "b", false),
            addon("c-1.jar", "c", true),
            addon("mio.jar", "mio", true),
            addon("e.jar", "e", true),
        ];
        let new = [
            addon("a-2.jar", "a", true),
            addon("b-1.jar", "b", true),
            addon("d-1.jar", "d", true),
            addon("e.jar", "e", true),
            addon("solo-pc.jar", "f", false),
        ];
        // Uno que ya estaba apagado y no vuelve no le importa a nadie.
        let old = [&old[..], &[addon("g.jar", "g", false)]].concat();
        let from_pack = old.iter().map(|a| a.file.clone()).filter(|f| f != "mio.jar").collect();
        let plan = compare(&old, &new, &from_pack);
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(plan.change.updated, names(&["A"]));
        assert_eq!(plan.change.added, names(&["D"]), "lo que queda apagado no se cuenta");
        assert_eq!(plan.change.removed, names(&["C"]));
        assert_eq!((plan.change.kept, plan.keep), (names(&["MIO"]), names(&["mio.jar"])));
        assert_eq!((plan.off, plan.shared), (names(&["b-1.jar"]), 3), "lo que apagó el usuario sigue apagado");
        // Sin modpack son todos del usuario, y se quedan los que el nuevo no trae.
        assert_eq!(compare(&old, &new, &BTreeSet::new()).keep, names(&["c-1.jar", "mio.jar", "g.jar"]));
    }

    #[test]
    fn sabe_cual_de_dos_versiones_es_mas_nueva() {
        assert_eq!(pack_order("v3.3 (patch)", "3.3"), Some(Ordering::Equal));
        assert_eq!(pack_order("v3.10", "v3.4"), Some(Ordering::Greater));
        assert_eq!(pack_order("Cursed Walking 3.3", "3.3.1"), Some(Ordering::Less));
        assert_eq!(pack_order("Navidad", "Navidad"), Some(Ordering::Equal));
        assert_eq!((pack_order("Navidad", "3.1"), pack_order("", "3.1")), (None, None));
    }

    #[test]
    fn saca_la_version_del_nombre_del_archivo() {
        let read = |name: &str| version_in(Path::new(name), "1.20.1");
        assert_eq!(read("Cursed Walking - 1.20.1 - v3.4 Server Pack.zip").as_deref(), Some("v3.4"));
        assert_eq!(read("cursed-walking-server-pack.zip"), None);
        assert_eq!(read("ServerFiles-2.10.zip").as_deref(), Some("2.10"));
        assert_eq!(read("Mi pack 1.20.1.mrpack"), None);
        assert_eq!(read("Better_MC_[FORGE]_v33.5b.zip").as_deref(), Some("v33.5b"));
    }

    #[test]
    fn cambia_los_archivos_y_sabe_volver() {
        let dir = temp("cambio");
        let (fresh, root, old) = (dir.join("nuevo"), dir.join("servidor"), dir.join("anterior"));
        for (file, text) in [
            ("mods/a-1.jar", "a1"),
            ("mods/viejo.jar", "v"),
            ("config/a.toml", "de antes"),
            ("config/mio.toml", "mío"),
            ("kubejs/viejo.js", "x"),
            ("server.properties", "motd=Hola"),
            ("mundo/level.dat", "mundo"),
        ] {
            put(&root, file, text);
        }
        for (file, text) in [
            ("mods/a-2.jar", "a2"),
            ("config/a.toml", "de ahora"),
            ("config/nuevo.toml", "n"),
            ("kubejs/nuevo.js", "y"),
            ("scripts/s.zs", "z"),
            ("server.properties", "motd=Del autor"),
            ("leeme.txt", "hola"),
            ("world/datapacks/a.zip", "otro mundo"),
            ("mundo/level.dat", "no"),
        ] {
            put(&fresh, file, text);
        }
        let photo = |dir: &Path| {
            let files = backup::contents(dir, &[]).unwrap();
            files.into_iter().map(|f| (f.clone(), std::fs::read_to_string(dir.join(f)).unwrap())).collect::<Vec<_>>()
        };
        let before = photo(&root);
        let files = useful(&fresh, &root, &["mods/*.jar".into()], &["mundo".into(), "world".into()]).unwrap();
        assert_eq!(files, ["config/a.toml", "config/nuevo.toml", "leeme.txt"]);
        let added: Vec<String> = files.iter().filter(|f| !root.join(f).exists()).cloned().collect();
        exchange(&fresh, &root, &old, &files).unwrap();
        let now = photo(&root);
        let has = |file: &str, text: &str| now.contains(&(file.to_string(), text.to_string()));
        assert!(has("mods/a-2.jar", "a2") && !root.join("mods/viejo.jar").exists());
        assert!(has("config/a.toml", "de ahora") && has("config/mio.toml", "mío") && has("kubejs/nuevo.js", "y"));
        assert!(!root.join("kubejs/viejo.js").exists(), "los scripts de dos versiones no se mezclan");
        assert!(has("server.properties", "motd=Hola") && has("mundo/level.dat", "mundo") && !root.join("world").exists());

        let record = Record::new("Zombis".into(), "minecraft", "forge", "1.20.1");
        Server::save_new(&dir, &record).unwrap();
        let dirs = files::Dirs { root: dir.clone() };
        let server = Server::load("zombis".into(), dir.clone(), &dirs).unwrap();
        files::save_json(&old.join(TRAIL), &Trail { record, added }).unwrap();
        recover(&server).unwrap();
        let mut after = photo(&root);
        after.retain(|(file, _)| !file.starts_with("scripts/"));
        assert_eq!(after, before, "volver deja todo como estaba");
        assert!(!old.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn game() -> Profile {
        crate::profile::builtin().unwrap().remove(0)
    }

    #[test]
    fn el_mundo_es_el_que_diga_el_archivo() {
        let dir = temp("carpeta-del-mundo");
        Server::save_new(&dir, &Record::new("Isla".into(), "minecraft", "forge", "1.20.1")).unwrap();
        let server = Server::load("isla".into(), dir.clone(), &files::Dirs { root: dir.clone() }).unwrap();
        let world = || server.record().world.clone();
        follow_world(&server, &game()).unwrap();
        assert_eq!(world(), "world", "sin archivo no cambia");
        put(&server.files(), "server.properties", "motd=Hola\nlevel-name=isla perdida\n");
        follow_world(&server, &game()).unwrap();
        assert_eq!(world(), "isla perdida");
        for bad in ["../fuera", "C:/otro", ""] {
            put(&server.files(), "server.properties", format!("level-name={bad}\n"));
            let error = follow_world(&server, &game()).unwrap_err().to_string();
            assert!(error.contains(&format!("«{bad}»")) && error.contains("Cópialo dentro"), "{error}");
            assert_eq!(world(), "isla perdida", "{bad}");
        }
        put(&server.files(), "server.properties", "motd=Hola\n");
        follow_world(&server, &game()).unwrap();
        assert_eq!(world(), "world", "si no lo dice, es la de siempre");
        // La copia es de antes de cambiarle el nombre en la ventana.
        let chosen = |r: &mut Record| _ = r.advanced.properties.insert(WORLD.into(), "nueva".into());
        server.edit(chosen).unwrap();
        put(&server.files(), "server.properties", "level-name=vieja\n");
        accept_world(&server, &game(), |_| ()).unwrap();
        assert_eq!((world().as_str(), server.record().advanced.properties[WORLD].as_str()), ("vieja", "vieja"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Un servidor con los mods de la v2 y los de la v1 esperando en `anterior`.
    fn halfway(name: &str) -> (PathBuf, Server) {
        let dir = temp(name);
        let record = Record::new("Zombis".into(), "minecraft", "forge", "1.20.1");
        Server::save_new(&dir, &record).unwrap();
        let server = Server::load("zombis".into(), dir.clone(), &files::Dirs { root: dir.clone() }).unwrap();
        for (file, text) in [("mods/a-2.jar", "a2"), ("config/a.toml", "v2"), ("config/nuevo.toml", "v2")] {
            put(&server.files(), file, text);
        }
        for (file, text) in [("mods/a-1.jar", "a1"), ("config/a.toml", "v1")] {
            put(&server.old(), file, text);
        }
        files::save_json(&server.old().join(TRAIL), &Trail { record, added: vec!["config/nuevo.toml".into()] }).unwrap();
        (dir, server)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut all = backup::contents(dir, &[]).unwrap_or_default();
        all.sort();
        all
    }

    /// Un corte de luz puede caer entre dos pasos cualesquiera.
    #[test]
    fn si_se_corta_al_volver_se_termina() {
        let old = ["config/a.toml", "mods/a-1.jar"];
        type Cut = fn(&Path, &Path, &Path);
        let cuts: [(&str, Cut); 4] = [
            ("sin empezar", |_, _, _| {}),
            ("con los mods apartados", |root, _, stage| relocate(&root.join("mods"), &stage.join("mods")).unwrap()),
            ("con los mods puestos", |root, old, stage| {
                relocate(&root.join("mods"), &stage.join("mods")).unwrap();
                relocate(&old.join("mods"), &root.join("mods")).unwrap();
            }),
            ("con todo puesto", |root, old, stage| {
                relocate(&root.join("mods"), &stage.join("mods")).unwrap();
                relocate(&old.join("mods"), &root.join("mods")).unwrap();
                std::fs::remove_file(root.join("config/nuevo.toml")).unwrap();
                relocate(&old.join("config/a.toml"), &root.join("config/a.toml")).unwrap();
            }),
        ];
        for (when, cut) in cuts {
            let (dir, server) = halfway("corte-volver");
            cut(&server.files(), &server.old(), &server.stage());
            assert!(settle(&server, &game()).unwrap(), "{when}");
            assert_eq!(names(&server.files()), old, "{when}");
            assert_eq!(std::fs::read_to_string(server.files().join("config/a.toml")).unwrap(), "v1", "{when}");
            assert!(!server.old().exists() && !server.stage().exists(), "{when}");
            assert!(!settle(&server, &game()).unwrap(), "{when}: no queda nada por hacer");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// El mundo de entonces ya está puesto y todavía no han vuelto sus mods: con los
    /// de ahora se estropearía.
    #[test]
    fn el_mundo_y_los_mods_de_antes_vuelven_los_dos_o_ninguno() {
        let (dir, server) = halfway("vuelta-cortada");
        let root = server.files();
        let side = |name: &str| root.with_added_extension(name);
        let before = Before { at: Local::now().naive_local(), version: "v1".into(), copy: "x.zip".into(), back: true };
        server.edit(|r| r.before = Some(before.clone())).unwrap();

        // Se cortó sacando la copia del zip: no cambió nada.
        put(&root, "world/level.dat", "v2");
        put(&side("restaurando"), "world/level.dat", "v1");
        assert!(!settle(&server, &game()).unwrap());
        assert_eq!(server.record().before, Some(Before { back: false, ..before.clone() }), "se puede volver a pedir");
        assert!(root.join("mods/a-2.jar").exists());

        // Se cortó con el de ahora ya fuera.
        server.edit(|r| r.before = Some(before)).unwrap();
        relocate(&root.join("world"), &side("cambiado").join("world")).unwrap();
        put(&side("restaurando"), "world/level.dat", "v1");
        assert!(settle(&server, &game()).unwrap());
        assert_eq!(names(&root), ["config/a.toml", "mods/a-1.jar", "world/level.dat"]);
        assert_eq!(std::fs::read_to_string(root.join("world/level.dat")).unwrap(), "v1");
        assert!(server.record().before.is_none() && !server.old().exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn olvidar_la_de_antes_no_toca_la_de_ahora() {
        let (dir, server) = halfway("olvidar");
        let now = names(&server.files());
        // Se corta con media carpeta borrada: lo que queda ya no sirve para volver.
        server
            .edit(|r| {
                r.before = Some(Before {
                    at: Local::now().naive_local(),
                    version: "v1".into(),
                    copy: "la-de-antes.zip".into(),
                    back: false,
                })
            })
            .unwrap();
        assert!(!settle(&server, &game()).unwrap() && server.old().join(TRAIL).exists(), "mientras se pueda volver, espera");
        forget_trail(&server).unwrap();
        server.edit(|r| r.before = None).unwrap();
        assert!(!settle(&server, &game()).unwrap());
        assert_eq!((names(&server.files()), server.old().exists()), (now, false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Un mod abierto por otro programa no se puede mover ni borrar.
    #[cfg(windows)]
    #[test]
    fn si_no_puede_volver_no_pierde_nada() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, server) = halfway("ocupado");
        let (now, then) = (names(&server.files()), names(&server.old()));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(server.files().join("mods/a-2.jar")).unwrap();
        assert!(format!("{:#}", settle(&server, &game()).unwrap_err()).contains("a medio cambiar"));
        assert_eq!((names(&server.files()), names(&server.old())), (now, then));
        drop(lock);
        assert!(settle(&server, &game()).unwrap());
        assert_eq!(names(&server.files()), ["config/a.toml", "mods/a-1.jar"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
