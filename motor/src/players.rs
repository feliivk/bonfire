//! Quién ha jugado en un servidor: cuánto, cómo sacarlo y cómo devolverle lo
//! que llevaba en una copia.

use crate::allowlist;
use crate::backup;
use crate::engine::Engine;
use crate::files;
use crate::nbt::{Leaf, keeping, leaves, pack, unpack};
use crate::profile::Players;
use crate::server::{Phase, Record, Server, State, What};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, NaiveDateTime, TimeDelta};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::time::sleep;
use zip::ZipArchive;

/// Lo que se espera a que el juego haga lo que se le pidió.
const ANSWER: Duration = Duration::from_secs(8);
/// Al salir, el juego dice que se fue un momento antes de guardar lo que lleva.
const SETTLES: TimeDelta = TimeDelta::seconds(3);
/// Y al entrar, lo lee un momento antes de decirlo.
const LOADS: Duration = Duration::from_millis(300);
/// Cuántas veces se puede deshacer una devolución en cada servidor.
const KEPT: usize = 20;
/// Lo que lleva alguien no pasa de unos pocos megas, ni con mods.
const LARGEST: u64 = 32 << 20;
const DATE: &str = "%Y-%m-%d_%H-%M-%S";

/// Lo que se apunta de cada uno en `jugadores.json`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub name: String,
    pub last: NaiveDateTime,
    /// Lo que jugó desde que el servidor lo lleva bonfire.
    pub seconds: u64,
    /// La invitación con la que entró la última vez.
    #[serde(default)]
    pub friend: Option<String>,
    /// Desde cuándo está dentro. Al abrir bonfire no hay nadie.
    #[serde(skip)]
    pub since: Option<NaiveDateTime>,
}

/// De cuántas personas se acuerda un servidor.
const REMEMBERED: usize = 500;

/// Quién ha jugado en un servidor, por su nombre en minúsculas.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Diary(BTreeMap<String, Seen>);

/// Alguien que ha jugado en un servidor, o que no puede entrar en él.
#[derive(Clone, PartialEq, Debug)]
pub struct Regular {
    pub name: String,
    /// Con qué invitación entra.
    pub friend: Option<String>,
    pub owner: bool,
    /// Desde cuándo está jugando.
    pub since: Option<NaiveDateTime>,
    /// La última vez que se le vio, si se sabe.
    pub last: Option<NaiveDateTime>,
    pub played: Duration,
    pub banned: bool,
    /// El juego guarda lo que lleva, así que se le puede devolver.
    pub things: bool,
}

/// Lo que llevaba alguien en un momento.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Things {
    /// Qué es y cuántos, en la mochila y puesto.
    pub items: Vec<(String, u32)>,
    pub level: u32,
}

/// El archivo de alguien, con lo que hace falta saber para mezclarlo con otro.
struct Sheet {
    data: Vec<u8>,
    things: Things,
    /// Con qué versión del juego se escribió.
    version: Option<i32>,
    alive: bool,
}

/// De dónde se saca lo que se devuelve.
#[derive(Clone, PartialEq, Debug)]
pub enum Keeper {
    /// Una copia de seguridad.
    Backup(String),
    /// Lo que llevaba justo antes de devolverle otra cosa.
    Before(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Keepsake {
    pub from: Keeper,
    pub at: NaiveDateTime,
    pub things: Things,
}

/// Lo que lleva ahora, si se entiende, y lo que se le puede devolver, de lo más
/// nuevo a lo más viejo.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Belongings {
    pub now: Option<Things>,
    pub kept: Vec<Keepsake>,
    /// En cuántas copias hay algo suyo que no sirve: son de otra versión del juego.
    pub foreign: usize,
}

/// Lo que puede llevar un nombre. El punto es de quien entra desde un móvil o
/// una consola. Va dentro de una orden: nada de espacios, `@` ni comillas.
pub(crate) fn is_name(text: &str) -> bool {
    (1..=32).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.".contains(&b))
}

/// El número de una cuenta. Va dentro de la ruta de un archivo.
fn is_account(text: &str) -> bool {
    text.len() == 36 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// `minecraft:diamond_sword` es «Diamond Sword». De un mod se dice cuál.
fn title(id: &str) -> String {
    let (from, name) = id.split_once(':').unwrap_or(("minecraft", id));
    let words = name.split(['_', '/']).filter(|w| !w.is_empty()).map(|word| {
        let mut letters = word.chars();
        letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default()
    });
    let name = words.collect::<Vec<_>>().join(" ");
    if from == "minecraft" { name } else { format!("{name} ({from})") }
}

impl Sheet {
    fn read(raw: &[u8]) -> Result<Sheet> {
        let data = unpack(raw)?;
        let (mut level, mut version, mut alive) = (0, None, true);
        // Un montón por sitio: lo que dice cada uno no va siempre en el mismo orden.
        let mut last = (String::new(), String::new());
        let mut piles: Vec<(String, u32)> = vec![];
        leaves(&data, &mut |path, leaf| {
            let (list, place, key) = match (path, &leaf) {
                ([one], Leaf::Int(n)) if one == "XpLevel" => return level = (*n).max(0) as u32,
                ([one], Leaf::Int(n)) if one == "DataVersion" => return version = Some(*n),
                ([one], Leaf::Float(n)) if one == "Health" => return alive = *n > 0.0,
                // Desde la 1.21.5, lo que se lleva puesto va aparte.
                ([list, place, key], _) if ["Inventory", "equipment"].contains(&list.as_str()) => (list, place, key),
                _ => return,
            };
            if (list, place) != (&last.0, &last.1) {
                last = (list.clone(), place.clone());
                piles.push((String::new(), 1));
            }
            let Some((id, many)) = piles.last_mut() else { return };
            match (key.as_str(), leaf) {
                ("id", Leaf::Text(text)) => *id = text,
                ("count", Leaf::Int(n)) => *many = n.max(0) as u32,
                // Así se escribía hasta la 1.20.4.
                ("Count", Leaf::Byte(n)) => *many = n.into(),
                _ => {}
            }
        })?;
        let mut items: Vec<(String, u32)> = vec![];
        for (id, many) in piles.into_iter().filter(|(id, many)| !id.is_empty() && id != "minecraft:air" && *many > 0) {
            let name = title(&id);
            match items.iter_mut().find(|(known, _)| *known == name) {
                Some((_, sum)) => *sum = sum.saturating_add(many),
                None => items.push((name, many)),
            }
        }
        Ok(Sheet { data, things: Things { items, level }, version, alive })
    }

    /// Cómo queda al devolverle esto: lo que no se pierde al morir sigue como ahora.
    /// Lo que escribió otra versión del juego no se puede mezclar.
    fn over(&self, now: Option<&Sheet>, rules: &Players) -> Result<Vec<u8>> {
        // Si lo de ahora está dañado, no hay nada que conservar.
        let Some(now) = now else { return Ok(self.data.clone()) };
        ensure!(self.version == now.version, "Esa copia es de otra versión del juego.");
        let place = rules.place.iter().filter(|_| now.alive);
        let names: Vec<&str> = rules.stays.iter().chain(place).map(String::as_str).collect();
        keeping(&self.data, &now.data, &names)
    }
}

/// Lo que lleva jugado según el propio juego, que cuenta veinte pasos por segundo.
fn playtime(raw: &[u8]) -> Option<Duration> {
    let all: Json = serde_json::from_slice(raw).ok()?;
    let custom = &all["stats"]["minecraft:custom"];
    // Ha tenido tres nombres.
    let ticks = [&custom["minecraft:play_time"], &custom["minecraft:play_one_minute"], &all["stat.playOneMinute"]];
    ticks.into_iter().find_map(Json::as_u64).map(|ticks| Duration::from_secs(ticks / 20))
}

/// Cada cuenta con su nombre, primero la que entró hace menos: sin cuentas de
/// pago, un mismo nombre puede tener dos. El juego las guarda en ese orden, y
/// Forge, además, en otra lista con otra forma.
fn accounts(root: &Path, rules: &Players) -> Vec<(String, String)> {
    let (mut all, mut known) = (vec![], HashSet::new());
    for file in &rules.names {
        let Ok(Some(raw)) = files::read(&root.join(file)) else { continue };
        let pairs: Vec<(String, String)> = match serde_json::from_slice(&raw) {
            Ok(Json::Array(list)) => {
                let text = |one: &Json, key: &str| one[key].as_str().map(str::to_string);
                list.iter().filter_map(|one| Some((text(one, "uuid")?, text(one, "name")?))).collect()
            }
            Ok(Json::Object(map)) => map.into_iter().filter_map(|(id, name)| Some((id, name.as_str()?.to_string()))).collect(),
            _ => continue,
        };
        for (id, name) in pairs.into_iter().filter(|(id, _)| is_account(id)) {
            // La primera vez que sale lleva el nombre que usa ahora.
            let id = id.to_lowercase();
            if known.insert(id.clone()) {
                all.push((id, name));
            }
        }
    }
    all
}

/// Dónde guarda el juego lo de alguien, según la versión.
fn places<'a>(patterns: &'a [String], world: &'a str, account: &'a str) -> impl Iterator<Item = String> + 'a {
    patterns.iter().map(move |p| p.replace("{world}", world).replace("{id}", account))
}

/// A quién no se deja entrar. Mientras el juego escribe el archivo puede no
/// entenderse.
fn banned(list: &Path, checked: bool) -> Option<Vec<String>> {
    files::read(list).ok()?.map_or(Some(vec![]), |raw| allowlist::names(&raw, checked).ok())
}

/// Todo lo que se sabe de quien ha jugado, primero quien está dentro y después
/// quien estuvo hace menos.
fn gather(root: &Path, record: &Record, rules: &Players, diary: &Diary, banned: &[String], now: NaiveDateTime) -> Vec<Regular> {
    let mut all: BTreeMap<String, Regular> = BTreeMap::new();
    let blank = |name: &str| Regular {
        name: name.into(),
        friend: record.friends.iter().find(|(_, a)| a.player.as_deref() == Some(name)).map(|(friend, _)| friend.clone()),
        owner: record.owner.player.as_deref() == Some(name),
        since: None,
        last: None,
        played: Duration::ZERO,
        banned: false,
        things: false,
    };
    for (account, name) in accounts(root, rules) {
        let here = |patterns| places(patterns, &record.world, &account).map(|p| root.join(p)).find(|p| p.is_file());
        // En la lista también están las cuentas que alguien buscó y nunca entraron.
        let Some(things) = here(&rules.things) else { continue };
        let one = all.entry(name.to_lowercase()).or_insert_with(|| blank(&name));
        one.things = true;
        let played = here(&rules.stats).and_then(|p| playtime(&files::read(&p).ok()??)).unwrap_or_default();
        one.played = one.played.max(played);
        // Con la fecha del archivo se sabe la de quien jugaba antes de traer el
        // servidor. Después no vale: también la cambia volver a una copia.
        let touched = things.metadata().and_then(|m| m.modified()).map(|at| DateTime::<Local>::from(at).naive_local());
        one.last = one.last.max(touched.ok().filter(|at| *at < record.created));
    }
    for (key, seen) in &diary.0 {
        let one = all.entry(key.clone()).or_insert_with(|| blank(&seen.name));
        let inside = seen.since.map_or(0, |since| (now - since).num_seconds().max(0) as u64);
        one.played = one.played.max(Duration::from_secs(seen.seconds + inside));
        one.friend = one.friend.take().or_else(|| seen.friend.clone().filter(|f| record.friends.contains_key(f)));
        (one.since, one.last) = (seen.since, Some(seen.last));
    }
    for name in banned {
        all.entry(name.to_lowercase()).or_insert_with(|| blank(name)).banned = true;
    }
    let mut all: Vec<Regular> = all.into_values().collect();
    // Quien lleva el servidor puede tener también una invitación, para su otro PC.
    all.iter_mut().filter(|one| one.owner).for_each(|one| one.friend = None);
    all.sort_by(|a, b| {
        let order = |r: &Regular| (r.since.is_none(), r.since, Reverse(r.last), Reverse(r.played));
        order(a).cmp(&order(b)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    all
}

impl Diary {
    /// Apunta que alguien entró a jugar.
    pub(crate) fn came(&mut self, name: &str, friend: Option<String>, now: NaiveDateTime) {
        let new = || Seen { name: name.into(), last: now, seconds: 0, friend: None, since: None };
        let seen = self.0.entry(name.to_lowercase()).or_insert_with(new);
        *seen = Seen { name: name.into(), last: now, friend, since: seen.since.or(Some(now)), seconds: seen.seconds };
        // Sin comprobar las cuentas, alguien podría entrar cada vez con otro nombre.
        while self.0.len() > REMEMBERED {
            let gone = self.0.iter().filter(|(_, seen)| seen.since.is_none()).min_by_key(|(_, seen)| seen.last);
            let Some(gone) = gone.map(|(key, _)| key.clone()) else { return };
            self.0.remove(&gone);
        }
    }

    /// Y que se fue. Sin nombre, todos: se apagó el servidor.
    pub(crate) fn went(&mut self, name: Option<&str>, now: NaiveDateTime) {
        let name = name.map(str::to_lowercase);
        for (_, seen) in self.0.iter_mut().filter(|(key, _)| name.as_ref().is_none_or(|n| n == *key)) {
            if let Some(since) = seen.since.take() {
                // El reloj del PC se pudo atrasar mientras tanto.
                seen.seconds += (now - since).num_seconds().max(0) as u64;
                seen.last = now;
            }
        }
    }

    fn last(&self, name: &str) -> Option<NaiveDateTime> {
        self.0.get(&name.to_lowercase()).map(|seen| seen.last)
    }
}

impl State {
    fn playing(&self, name: &str) -> bool {
        self.players.iter().any(|p| p.name.eq_ignore_ascii_case(name))
    }
}

/// Las devoluciones que se pueden deshacer: el archivo de antes, con su fecha.
fn before(dir: &Path) -> Vec<(String, String, NaiveDateTime)> {
    let read = |file: String| {
        let (account, date) = file.strip_suffix(".dat")?.split_once('_')?;
        let at = NaiveDateTime::parse_from_str(date, DATE).ok()?;
        is_account(account).then(|| (account.to_string(), file.clone(), at))
    };
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut all: Vec<_> = entries.filter_map(|e| read(e.file_name().into_string().ok()?)).collect();
    all.sort_by_key(|(.., at)| Reverse(*at));
    all
}

/// El primero de esos archivos que esté en la copia.
fn inside(archive: &Path, files: &[String]) -> Result<Option<Vec<u8>>> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(archive)?))?;
    let Some(name) = files.iter().find(|f| zip.index_for_name(f).is_some()) else { return Ok(None) };
    let mut raw = vec![];
    zip.by_name(name)?.take(LARGEST).read_to_end(&mut raw)?;
    Ok(Some(raw))
}

/// Quién es, y dónde puede estar lo suyo.
struct Person {
    account: String,
    /// Dentro de la carpeta del servidor.
    files: Vec<String>,
}

impl Engine {
    fn players_of(&self, server: &Server) -> Result<Players> {
        self.game(&server.record().game)?.players.clone().context("Con este juego todavía no se puede.")
    }

    /// Quién ha jugado en ese servidor, y a quién se le vetó.
    pub async fn regulars(&self, id: &str) -> Result<Vec<Regular>> {
        let server = self.server(id)?;
        let Ok(rules) = self.players_of(&server) else { return Ok(vec![]) };
        let (record, diary) = {
            let state = server.state();
            (state.record.clone(), state.diary.clone())
        };
        let (root, now, checked) = (server.files(), Local::now().naive_local(), self.checks_accounts(&server));
        let look = move || {
            let banned = banned(&root.join(&rules.banned), checked).unwrap_or_default();
            gather(&root, &record, &rules, &diary, &banned, now)
        };
        Ok(tokio::task::spawn_blocking(look).await?)
    }

    /// Manda una orden sobre alguien y espera a que se note.
    async fn order(&self, server: &Server, order: &str, player: &str, done: impl Fn() -> bool) -> Result<()> {
        ensure!(is_name(player), "Ese nombre lleva letras que Minecraft no acepta en una orden.");
        ensure!(server.state().phase == Phase::On, "Enciende el servidor primero: es el juego quien lo hace.");
        self.command(&server.id, &order.replace("{player}", player))?;
        let end = Instant::now() + ANSWER;
        while !done() {
            ensure!(Instant::now() < end, "El servidor no contestó. Mira en Consola qué pasó.");
            sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }

    /// Lo saca del juego. Puede volver a entrar.
    pub async fn kick(&self, id: &str, player: &str) -> Result<()> {
        let server = self.server(id)?;
        let rules = self.players_of(&server)?;
        ensure!(server.state().playing(player), "{player} ya no está jugando.");
        self.order(&server, &rules.kick, player, || !server.state().playing(player)).await?;
        server.event(What::Kicked(player.into()));
        self.changed(&server);
        Ok(())
    }

    /// No lo deja entrar más, o vuelve a dejarlo.
    pub async fn ban(&self, id: &str, player: &str, out: bool) -> Result<()> {
        let server = self.server(id)?;
        let rules = self.players_of(&server)?;
        let (list, checked) = (server.files().join(&rules.banned), self.checks_accounts(&server));
        let done = || banned(&list, checked).is_some_and(|all| all.iter().any(|n| n.eq_ignore_ascii_case(player)) == out);
        self.order(&server, if out { &rules.ban } else { &rules.pardon }, player, done).await?;
        server.event(if out { What::Banned(player.into()) } else { What::Pardoned(player.into()) });
        self.changed(&server);
        Ok(())
    }

    fn person(&self, server: &Server, rules: &Players, player: &str) -> Result<Person> {
        let (root, record) = (server.files(), server.record());
        let mut known = accounts(&root, rules).into_iter().filter(|(_, name)| name.eq_ignore_ascii_case(player));
        let files = |account: &str| places(&rules.things, &record.world, account).collect::<Vec<_>>();
        let found = known.find(|(account, _)| files(account).iter().any(|f| root.join(f).is_file()));
        let (account, _) = found.with_context(|| format!("El juego no guarda nada de {player} en este mundo."))?;
        Ok(Person { files: files(&account), account })
    }

    /// Lo que se le puede devolver a alguien: lo que llevaba en cada copia, si no
    /// es lo mismo que lleva ahora.
    pub async fn belongings(&self, id: &str, player: &str) -> Result<Belongings> {
        let server = self.server(id)?;
        let rules = self.players_of(&server)?;
        let person = self.person(&server, &rules, player)?;
        let copies = server.state().backups.clone();
        let (root, dir, aside) = (server.files(), self.0.dirs.backups(&server.id), server.aside());
        tokio::task::spawn_blocking(move || {
            let now = person.files.iter().find_map(|f| files::read(&root.join(f)).ok()?);
            let now = now.and_then(|raw| Sheet::read(&raw).ok());
            let mut found: Vec<(Keeper, NaiveDateTime, Vec<u8>)> = vec![];
            for copy in &copies {
                if let Ok(Some(raw)) = inside(&dir.join(&copy.file), &person.files) {
                    found.push((Keeper::Backup(copy.file.clone()), copy.at, raw));
                }
            }
            for (_, file, at) in before(&aside).into_iter().filter(|(account, ..)| *account == person.account) {
                if let Ok(Some(raw)) = files::read(&aside.join(&file)) {
                    found.push((Keeper::Before(file), at, raw));
                }
            }
            found.sort_by_key(|(_, at, _)| Reverse(*at));
            // Quien no jugó entre dos copias lleva lo mismo en las dos.
            let mut known: HashSet<Vec<u8>> = now.iter().map(|now| now.data.clone()).collect();
            let mut foreign = 0;
            let kept = found.into_iter().filter_map(|(from, at, raw)| {
                let then = Sheet::read(&raw).ok()?;
                let Ok(merged) = then.over(now.as_ref(), &rules) else {
                    foreign += 1;
                    return None;
                };
                known.insert(merged).then_some(Keepsake { from, at, things: then.things })
            });
            let kept = kept.collect();
            Belongings { kept, foreign, now: now.map(|now| now.things) }
        })
        .await
        .map_err(Into::into)
    }

    /// Le devuelve lo que llevaba y su nivel. Si está jugando, lo saca un momento.
    /// Lo que lleva ahora se guarda, para poder deshacerlo.
    pub async fn give_back(&self, id: &str, player: &str, from: &Keeper) -> Result<()> {
        let server = self.server(id)?;
        let rules = self.players_of(&server)?;
        let _busy = self.reserve(&server)?;
        self.finish_cut(&server).await?;
        let phase = server.state().phase.clone();
        ensure!(phase == Phase::On || phase.idle(), "Espera a que el servidor termine de encenderse o de apagarse.");
        let inside_game = || server.state().playing(player);
        // El juego guarda lo que lleva al salir: con esa persona dentro, se perdería.
        if inside_game() {
            self.order(&server, &rules.hold, player, || !inside_game()).await?;
        }
        let left = server.state().diary.last(player);
        if let Some(wait) = left.and_then(|at| (at + SETTLES - Local::now().naive_local()).to_std().ok()) {
            sleep(wait.min(Duration::from_secs(3))).await;
        }

        let person = self.person(&server, &rules, player)?;
        let aside = server.aside();
        let raw = match from {
            Keeper::Backup(file) => {
                let archive = backup::path(&self.0.dirs.backups(&server.id), file)?;
                let files = person.files.clone();
                tokio::task::spawn_blocking(move || inside(&archive, &files)).await?.context("La copia está dañada")?
            }
            Keeper::Before(file) => {
                let known = before(&aside).into_iter().any(|(account, name, _)| name == *file && account == person.account);
                if known { files::read(&aside.join(file))? } else { None }
            }
        };
        let raw = raw.with_context(|| format!("Ahí no hay nada de {player}."))?;
        let then = Sheet::read(&raw).context("Lo que hay guardado ahí está dañado. No se cambió nada.")?;
        let root = server.files();
        let target = person.files.iter().map(|f| root.join(f)).find(|p| p.is_file()).context("Ese archivo ya no está.")?;
        let old = files::read(&target)?.context("Ese archivo ya no está.")?;
        let new = pack(&then.over(Sheet::read(&old).ok().as_ref(), &rules)?)?;
        let now = Local::now().naive_local();
        let name = (0..).map(|late| format!("{}_{}.dat", person.account, (now + TimeDelta::seconds(late)).format(DATE)));
        let name = name.into_iter().find(|name| !aside.join(name).exists()).unwrap_or_default();
        files::save(&aside.join(&name), &old)?;
        const AGAIN: &str = "volvió a entrar antes de tiempo. Pídele que espere fuera y repítelo.";
        ensure!(!inside_game(), "{player} {AGAIN}");
        files::save(&target, &new)?;
        for (_, file, _) in before(&aside).into_iter().skip(KEPT) {
            let _ = std::fs::remove_file(aside.join(file));
        }
        server.event(What::GaveBack(player.into()));
        self.changed(&server);
        // El juego lee lo suyo un instante antes de decir que entró.
        sleep(LOADS).await;
        ensure!(!inside_game(), "{player} {AGAIN}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nbt::tests::{group, named, pack, text};

    const LIST: u8 = 9;

    fn pile(id: &str, count: Vec<u8>) -> Vec<u8> {
        [named(8, "id", &text(id)), count, vec![0]].concat()
    }

    fn list(name: &str, piles: &[Vec<u8>]) -> Vec<u8> {
        named(LIST, name, &[&[10], &(piles.len() as i32).to_be_bytes()[..], &piles.concat()].concat())
    }

    #[test]
    fn lee_lo_que_lleva_alguien_en_cada_version() {
        let few = |n: i8| named(1, "Count", &n.to_be_bytes());
        let many = |n: i32| named(3, "count", &n.to_be_bytes());
        let level = named(3, "XpLevel", &7i32.to_be_bytes());

        let old = [pile("minecraft:dirt", few(64)), pile("create:brass_ingot", few(3)), pile("minecraft:dirt", few(2))];
        let old = Sheet::read(&pack(&group("", &[level.clone(), list("Inventory", &old)]))).unwrap().things;
        assert_eq!(old.items, [("Dirt".to_string(), 66), ("Brass Ingot (create)".to_string(), 3)]);
        assert_eq!(old.level, 7);

        // Desde la 1.21.5, lo puesto va aparte. Y dentro de una cosa puede haber otras.
        let inside = group("components", &[list("minecraft:container", &[pile("minecraft:stone", many(64))])]);
        let bag = [named(8, "id", &text("minecraft:shulker_box")), many(1), inside, vec![0]].concat();
        let worn = group("equipment", &[named(10, "head", &pile("minecraft:iron_helmet", many(1)))]);
        let chest = list("EnderItems", &[pile("minecraft:elytra", many(1))]);
        let empty = pile("minecraft:air", many(1));
        let new = Sheet::read(&pack(&group("", &[list("Inventory", &[bag, empty]), worn, chest, level]))).unwrap().things;
        assert_eq!(new.items, [("Shulker Box".to_string(), 1), ("Iron Helmet".to_string(), 1)], "su cofre de ender no cuenta");
        assert!(Sheet::read(b"nada").is_err());
    }

    /// El archivo de alguien, con su nivel, su vida, dónde está y qué guarda en su
    /// cofre de ender.
    fn sheet(version: i32, level: i32, health: f32, place: i32, chest: &str) -> Sheet {
        let int = |name: &str, n: i32| named(3, name, &n.to_be_bytes());
        let mods = group("ForgeCaps", &[int("mochila", level)]);
        let life = named(5, "Health", &health.to_be_bytes());
        let chest = list("EnderItems", &[pile(chest, vec![])]);
        let world = int("WorldUUIDMost", place);
        let all = [int("DataVersion", version), int("XpLevel", level), life, int("Pos", place), world, chest, mods];
        Sheet::read(&pack(&group("", &all))).unwrap()
    }

    #[test]
    fn al_devolverle_lo_suyo_no_pierde_lo_que_guardo_despues() {
        let rules = crate::profile::builtin().unwrap()[0].players.clone().unwrap();
        let seen = |data: Vec<u8>| {
            let mut all = BTreeMap::new();
            leaves(&data, &mut |path, leaf| {
                let value = match leaf {
                    Leaf::Int(n) => n.to_string(),
                    Leaf::Float(n) => n.to_string(),
                    Leaf::Text(text) => text,
                    _ => return,
                };
                all.insert(path.join("/"), value);
            })
            .unwrap();
            assert_eq!(all["Pos"], all["WorldUUIDMost"], "el sitio y su mundo van juntos");
            ["XpLevel", "ForgeCaps/mochila", "Health", "Pos", "EnderItems/0/id"].map(|key| all[key].clone())
        };
        let copy = sheet(3465, 31, 20.0, 1, "nada");
        let alive = sheet(3465, 0, 14.0, 2, "diamantes");
        assert_eq!(seen(copy.over(Some(&alive), &rules).unwrap()), ["31", "31", "20", "2", "diamantes"]);
        // Se fue sin levantarse: donde murió no puede volver a aparecer.
        let dead = sheet(3465, 0, 0.0, 2, "diamantes");
        assert_eq!(seen(copy.over(Some(&dead), &rules).unwrap()), ["31", "31", "20", "1", "diamantes"]);
        assert_eq!(seen(copy.over(None, &rules).unwrap()), ["31", "31", "20", "1", "nada"], "con lo de ahora dañado, entera");
        let error = copy.over(Some(&sheet(3700, 0, 20.0, 2, "diamantes")), &rules).unwrap_err().to_string();
        assert!(error.contains("otra versión"), "{error}");
    }

    #[test]
    fn de_dos_cuentas_con_el_mismo_nombre_va_primero_la_ultima() {
        let dir = std::env::temp_dir().join(format!("bonfire-cuentas-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rules = crate::profile::builtin().unwrap()[0].players.clone().unwrap();
        let id = |n: u8| format!("{n:08x}-0000-4000-8000-000000000000");
        let list = format!(
            r#"[{{"name":"Ana","uuid":"{}"}},{{"name":"Ana","uuid":"{}"}},{{"name":"Luis","uuid":"../x"}}]"#,
            id(9),
            id(1)
        );
        std::fs::write(dir.join("usercache.json"), list).unwrap();
        // El de antes no manda sobre el que usa ahora.
        std::fs::write(dir.join("usernamecache.json"), format!(r#"{{"{}":"AnaVieja","{}":"Eva"}}"#, id(1), id(5))).unwrap();
        let found: Vec<(String, String)> = accounts(&dir, &rules);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, [(id(9), "Ana".into()), (id(1), "Ana".into()), (id(5), "Eva".to_string())]);
    }

    #[test]
    fn el_tiempo_jugado_ha_tenido_tres_nombres() {
        let hour = Some(Duration::from_secs(3600));
        assert_eq!(playtime(br#"{"stats":{"minecraft:custom":{"minecraft:play_time":72000}}}"#), hour);
        assert_eq!(playtime(br#"{"stats":{"minecraft:custom":{"minecraft:play_one_minute":72000}}}"#), hour);
        assert_eq!(playtime(br#"{"stat.playOneMinute":72000,"stat.jump":3}"#), hour);
        assert_eq!((playtime(b"{}"), playtime(b"roto")), (None, None));
    }

    #[test]
    fn solo_pasa_lo_que_cabe_en_una_orden_o_en_una_ruta() {
        assert!(["Steve", "_a_1", ".DesdeElMovil"].into_iter().all(is_name));
        assert!(["", "@a", "Ana Mar", "Ana\nstop", "../Ana", "Ñandú", &"a".repeat(33)].into_iter().all(|n| !is_name(n)));
        assert!(is_account("069a79f4-44e9-4726-a5be-fca90e38aaf5"));
        assert!(
            ["", "../../../../../../../../../bonfire.json", "069a79f444e94726a5befca90e38aaf5"].iter().all(|n| !is_account(n))
        );
    }

    #[test]
    fn cuenta_el_rato_que_lleva_dentro() {
        let at = |text: &str| NaiveDateTime::parse_from_str(text, "%F %T").unwrap();
        let mut diary = Diary::default();
        diary.came("Ana", Some("ana".into()), at("2026-12-22 20:00:00"));
        // Se cortó y volvió a entrar sin que se viera salir.
        diary.came("ANA", None, at("2026-12-22 20:10:00"));
        diary.went(Some("ana"), at("2026-12-22 20:30:00"));
        diary.went(Some("ana"), at("2026-12-22 23:00:00"));
        let seen = &diary.0["ana"];
        assert_eq!((seen.name.as_str(), seen.seconds, seen.since), ("ANA", 1800, None));
        assert_eq!(seen.last, at("2026-12-22 20:30:00"), "salir dos veces no cuenta dos veces");
        // Atrasar el reloj del PC no quita lo jugado.
        diary.came("ana", None, at("2026-12-22 20:40:00"));
        diary.went(None, at("2026-12-22 19:00:00"));
        assert_eq!(diary.0["ana"].seconds, 1800);

        // Por muchos nombres que pasen, se queda con los últimos y con quien siga dentro.
        diary.came("Eva", None, at("2026-12-22 21:00:00"));
        for n in 0..REMEMBERED as i64 {
            let now = at("2026-12-22 21:00:00") + chrono::TimeDelta::seconds(n + 1);
            diary.came(&format!("nadie{n}"), None, now);
            diary.went(Some(&format!("nadie{n}")), now);
        }
        assert_eq!((diary.0.len(), diary.0.contains_key("eva"), diary.0.contains_key("ana")), (REMEMBERED, true, false));
    }
}
