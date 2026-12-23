//! Who has played on a server: how much, how to kick them and how to give them back what they were
//! carrying from a backup.

use crate::allowlist;
use crate::backup;
use crate::engine::Engine;
use crate::files;
use crate::nbt::{Leaf, keeping, leaves, pack, unpack};
use crate::profile::Players;
use crate::server::{Phase, Record, Server, State, What};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, NaiveDateTime, TimeDelta};
use i18n::t;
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

/// How long to wait for the game to do what it was asked.
const ANSWER: Duration = Duration::from_secs(8);
/// On leaving, the game says they left a moment before saving what they carry.
const SETTLES: TimeDelta = TimeDelta::seconds(3);
/// And on joining, it reads it a moment before saying so.
const LOADS: Duration = Duration::from_millis(300);
/// How many times a give-back can be undone on each server.
const KEPT: usize = 20;
/// What someone carries does not go past a few megabytes, even with mods.
const LARGEST: u64 = 32 << 20;
const DATE: &str = "%Y-%m-%d_%H-%M-%S";

/// What is recorded about each one in `jugadores.json`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub name: String,
    pub last: NaiveDateTime,
    /// What they have played since bonfire has been running the server.
    pub seconds: u64,
    /// The invitation they last came in with.
    #[serde(default)]
    pub friend: Option<String>,
    /// Since when they have been in. On opening bonfire there is nobody.
    #[serde(skip)]
    pub since: Option<NaiveDateTime>,
}

/// How many people a server remembers.
const REMEMBERED: usize = 500;

/// Who has played on a server, by their name in lowercase.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Diary(BTreeMap<String, Seen>);

/// Someone who has played on a server, or who cannot join it.
#[derive(Clone, PartialEq, Debug)]
pub struct Regular {
    pub name: String,
    /// Which invitation they come in with.
    pub friend: Option<String>,
    pub owner: bool,
    /// Since when they have been playing.
    pub since: Option<NaiveDateTime>,
    /// The last time they were seen, if known.
    pub last: Option<NaiveDateTime>,
    pub played: Duration,
    pub banned: bool,
    /// The game saves what they carry, so it can be given back.
    pub things: bool,
}

/// What someone was carrying at a given moment.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Things {
    /// What it is and how many, in the inventory and worn.
    pub items: Vec<(String, u32)>,
    pub level: u32,
}

/// Someone's file, with what needs to be known to merge it with another.
struct Sheet {
    data: Vec<u8>,
    things: Things,
    /// Which game version it was written with.
    version: Option<i32>,
    alive: bool,
}

/// Where what is given back is taken from.
#[derive(Clone, PartialEq, Debug)]
pub enum Keeper {
    /// A backup.
    Backup(String),
    /// What they were carrying just before being given something else back.
    Before(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Keepsake {
    pub from: Keeper,
    pub at: NaiveDateTime,
    pub things: Things,
}

/// What they are carrying now, if it can be understood, and what can be given back, from newest to
/// oldest.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Belongings {
    pub now: Option<Things>,
    pub kept: Vec<Keepsake>,
    /// In how many backups there is something of theirs that is no good: they are from another game
    /// version.
    pub foreign: usize,
}

/// What a name can contain. The dot is for people joining from a phone or a console. It goes inside
/// a command: no spaces, `@` or quotes.
pub(crate) fn is_name(text: &str) -> bool {
    (1..=32).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.".contains(&b))
}

/// An account's number. It goes inside a file path.
fn is_account(text: &str) -> bool {
    text.len() == 36 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// `minecraft:diamond_sword` is "Diamond Sword". For a mod's one, which mod is said.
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
        // One stack per slot: what each one says does not always come in the same order.
        let mut last = (String::new(), String::new());
        let mut piles: Vec<(String, u32)> = vec![];
        leaves(&data, &mut |path, leaf| {
            let (list, place, key) = match (path, &leaf) {
                ([one], Leaf::Int(n)) if one == "XpLevel" => return level = (*n).max(0) as u32,
                ([one], Leaf::Int(n)) if one == "DataVersion" => return version = Some(*n),
                ([one], Leaf::Float(n)) if one == "Health" => return alive = *n > 0.0,
                // Since 1.21.5, what is worn goes separately.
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
                // This is how it was written up to 1.20.4.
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

    /// How it ends up on giving this back: what is not lost on dying stays as it is now. What
    /// another game version wrote cannot be merged.
    fn over(&self, now: Option<&Sheet>, rules: &Players) -> Result<Vec<u8>> {
        // If the current one is damaged, there is nothing to keep.
        let Some(now) = now else { return Ok(self.data.clone()) };
        ensure!(self.version == now.version, t!("That backup is from another version of the game."));
        let place = rules.place.iter().filter(|_| now.alive);
        let names: Vec<&str> = rules.stays.iter().chain(place).map(String::as_str).collect();
        keeping(&self.data, &now.data, &names)
    }
}

/// How long they have played according to the game itself, which counts twenty ticks per second.
fn playtime(raw: &[u8]) -> Option<Duration> {
    let all: Json = serde_json::from_slice(raw).ok()?;
    let custom = &all["stats"]["minecraft:custom"];
    // It has had three names.
    let ticks = [&custom["minecraft:play_time"], &custom["minecraft:play_one_minute"], &all["stat.playOneMinute"]];
    ticks.into_iter().find_map(Json::as_u64).map(|ticks| Duration::from_secs(ticks / 20))
}

/// Each account with its name, the most recently joined first: without paid accounts, one name can
/// have two. The game keeps them in that order, and Forge also in another list with another shape.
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
            // The first time it appears it has the name they use now.
            let id = id.to_lowercase();
            if known.insert(id.clone()) {
                all.push((id, name));
            }
        }
    }
    all
}

/// Where the game keeps someone's things, depending on the version.
fn places<'a>(patterns: &'a [String], world: &'a str, account: &'a str) -> impl Iterator<Item = String> + 'a {
    patterns.iter().map(move |p| p.replace("{world}", world).replace("{id}", account))
}

/// Who is not let in. While the game is writing the file it may not parse.
fn banned(list: &Path, checked: bool) -> Option<Vec<String>> {
    files::read(list).ok()?.map_or(Some(vec![]), |raw| allowlist::names(&raw, checked).ok())
}

/// Everything known about who has played, first those inside and then those here most recently.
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
        // The list also has accounts that someone looked up and that never joined.
        let Some(things) = here(&rules.things) else { continue };
        let one = all.entry(name.to_lowercase()).or_insert_with(|| blank(&name));
        one.things = true;
        let played = here(&rules.stats).and_then(|p| playtime(&files::read(&p).ok()??)).unwrap_or_default();
        one.played = one.played.max(played);
        // The file date gives that of whoever played before the server was brought over. Later it
        // is no good: going back to a backup changes it too.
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
    // The owner may also have an invitation, for their other PC.
    all.iter_mut().filter(|one| one.owner).for_each(|one| one.friend = None);
    all.sort_by(|a, b| {
        let order = |r: &Regular| (r.since.is_none(), r.since, Reverse(r.last), Reverse(r.played));
        order(a).cmp(&order(b)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    all
}

impl Diary {
    /// Records that someone joined to play.
    pub(crate) fn came(&mut self, name: &str, friend: Option<String>, now: NaiveDateTime) {
        let new = || Seen { name: name.into(), last: now, seconds: 0, friend: None, since: None };
        let seen = self.0.entry(name.to_lowercase()).or_insert_with(new);
        *seen = Seen { name: name.into(), last: now, friend, since: seen.since.or(Some(now)), seconds: seen.seconds };
        // Without account checking, someone could join with a different name every time.
        while self.0.len() > REMEMBERED {
            let gone = self.0.iter().filter(|(_, seen)| seen.since.is_none()).min_by_key(|(_, seen)| seen.last);
            let Some(gone) = gone.map(|(key, _)| key.clone()) else { return };
            self.0.remove(&gone);
        }
    }

    /// And that they left. Without a name, everyone: the server turned off.
    pub(crate) fn went(&mut self, name: Option<&str>, now: NaiveDateTime) {
        let name = name.map(str::to_lowercase);
        for (_, seen) in self.0.iter_mut().filter(|(key, _)| name.as_ref().is_none_or(|n| n == *key)) {
            if let Some(since) = seen.since.take() {
                // The PC clock may have been set back in the meantime.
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

/// The give-backs that can be undone: the previous file, with its date.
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

/// The first of those files that is in the backup.
fn inside(archive: &Path, files: &[String]) -> Result<Option<Vec<u8>>> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(archive)?))?;
    let Some(name) = files.iter().find(|f| zip.index_for_name(f).is_some()) else { return Ok(None) };
    let mut raw = vec![];
    zip.by_name(name)?.take(LARGEST).read_to_end(&mut raw)?;
    Ok(Some(raw))
}

/// Who they are, and where their things may be.
struct Person {
    account: String,
    /// Inside the server folder.
    files: Vec<String>,
}

impl Engine {
    fn players_of(&self, server: &Server) -> Result<Players> {
        self.game(&server.record().game)?.players.clone().context(t!("It can't be done with this game yet."))
    }

    /// Who has played on that server, and who was banned.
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

    /// Sends a command about someone and waits for it to take effect.
    async fn order(&self, server: &Server, order: &str, player: &str, done: impl Fn() -> bool) -> Result<()> {
        ensure!(is_name(player), t!("That name has letters that Minecraft doesn't accept in a command."));
        ensure!(server.state().phase == Phase::On, t!("Turn on the server first: it's the game that does it."));
        self.command(&server.id, &order.replace("{player}", player))?;
        let end = Instant::now() + ANSWER;
        while !done() {
            ensure!(Instant::now() < end, t!("The server didn't answer. Look in Console to see what happened."));
            sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }

    /// Takes them out of the game. They can join again.
    pub async fn kick(&self, id: &str, player: &str) -> Result<()> {
        let server = self.server(id)?;
        let rules = self.players_of(&server)?;
        ensure!(server.state().playing(player), t!("{player} is no longer playing."));
        self.order(&server, &rules.kick.order(), player, || !server.state().playing(player)).await?;
        server.event(What::Kicked(player.into()));
        self.changed(&server);
        Ok(())
    }

    /// Stops letting them in, or lets them in again.
    pub async fn ban(&self, id: &str, player: &str, out: bool) -> Result<()> {
        let server = self.server(id)?;
        let rules = self.players_of(&server)?;
        let (list, checked) = (server.files().join(&rules.banned), self.checks_accounts(&server));
        let done = || banned(&list, checked).is_some_and(|all| all.iter().any(|n| n.eq_ignore_ascii_case(player)) == out);
        self.order(&server, &if out { rules.ban.order() } else { rules.pardon.clone() }, player, done).await?;
        server.event(if out { What::Banned(player.into()) } else { What::Pardoned(player.into()) });
        self.changed(&server);
        Ok(())
    }

    fn person(&self, server: &Server, rules: &Players, player: &str) -> Result<Person> {
        let (root, record) = (server.files(), server.record());
        let mut known = accounts(&root, rules).into_iter().filter(|(_, name)| name.eq_ignore_ascii_case(player));
        let files = |account: &str| places(&rules.things, &record.world, account).collect::<Vec<_>>();
        let found = known.find(|(account, _)| files(account).iter().any(|f| root.join(f).is_file()));
        let (account, _) = found.with_context(|| t!("The game has nothing saved for {player} in this world."))?;
        Ok(Person { files: files(&account), account })
    }

    /// What can be given back to someone: what they were carrying in each backup, if it is not the
    /// same as what they carry now.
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
            // Someone who did not play between two backups carries the same in both.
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

    /// Gives them back what they were carrying and their level. If they are playing, takes them out
    /// for a moment. What they carry now is saved, so it can be undone.
    pub async fn give_back(&self, id: &str, player: &str, from: &Keeper) -> Result<()> {
        let server = self.server(id)?;
        let rules = self.players_of(&server)?;
        let _busy = self.reserve(&server)?;
        self.finish_cut(&server).await?;
        let phase = server.state().phase.clone();
        ensure!(phase == Phase::On || phase.idle(), t!("Wait for the server to finish turning on or off."));
        let inside_game = || server.state().playing(player);
        // The game saves what they carry on leaving: with that person inside, it would be lost.
        if inside_game() {
            self.order(&server, &rules.hold.order(), player, || !inside_game()).await?;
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
                tokio::task::spawn_blocking(move || inside(&archive, &files)).await?.context(t!("The backup is damaged"))?
            }
            Keeper::Before(file) => {
                let known = before(&aside).into_iter().any(|(account, name, _)| name == *file && account == person.account);
                if known { files::read(&aside.join(file))? } else { None }
            }
        };
        let raw = raw.with_context(|| t!("There is nothing from {player} there."))?;
        let then = Sheet::read(&raw).context(t!("What is saved there is damaged. Nothing was changed."))?;
        let root = server.files();
        let target =
            person.files.iter().map(|f| root.join(f)).find(|p| p.is_file()).context(t!("That file is no longer there."))?;
        let old = files::read(&target)?.context(t!("That file is no longer there."))?;
        let new = pack(&then.over(Sheet::read(&old).ok().as_ref(), &rules)?)?;
        let now = Local::now().naive_local();
        let name = (0..).map(|late| format!("{}_{}.dat", person.account, (now + TimeDelta::seconds(late)).format(DATE)));
        let name = name.into_iter().find(|name| !aside.join(name).exists()).unwrap_or_default();
        files::save(&aside.join(&name), &old)?;
        let again = || t!("{player} came back too early. Ask them to wait outside and try again.");
        ensure!(!inside_game(), again());
        files::save(&target, &new)?;
        for (_, file, _) in before(&aside).into_iter().skip(KEPT) {
            let _ = std::fs::remove_file(aside.join(file));
        }
        server.event(What::GaveBack(player.into()));
        self.changed(&server);
        // The game reads their things an instant before saying they joined.
        sleep(LOADS).await;
        ensure!(!inside_game(), again());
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
    fn reads_what_someone_carries_in_each_version() {
        let few = |n: i8| named(1, "Count", &n.to_be_bytes());
        let many = |n: i32| named(3, "count", &n.to_be_bytes());
        let level = named(3, "XpLevel", &7i32.to_be_bytes());

        let old = [pile("minecraft:dirt", few(64)), pile("create:brass_ingot", few(3)), pile("minecraft:dirt", few(2))];
        let old = Sheet::read(&pack(&group("", &[level.clone(), list("Inventory", &old)]))).unwrap().things;
        assert_eq!(old.items, [("Dirt".to_string(), 66), ("Brass Ingot (create)".to_string(), 3)]);
        assert_eq!(old.level, 7);

        // Since 1.21.5, what is worn goes separately. And inside an item there may be others.
        let inside = group("components", &[list("minecraft:container", &[pile("minecraft:stone", many(64))])]);
        let bag = [named(8, "id", &text("minecraft:shulker_box")), many(1), inside, vec![0]].concat();
        let worn = group("equipment", &[named(10, "head", &pile("minecraft:iron_helmet", many(1)))]);
        let chest = list("EnderItems", &[pile("minecraft:elytra", many(1))]);
        let empty = pile("minecraft:air", many(1));
        let new = Sheet::read(&pack(&group("", &[list("Inventory", &[bag, empty]), worn, chest, level]))).unwrap().things;
        assert_eq!(
            new.items,
            [("Shulker Box".to_string(), 1), ("Iron Helmet".to_string(), 1)],
            "their ender chest does not count"
        );
        assert!(Sheet::read(b"nothing").is_err());
    }

    /// Someone's file, with their level, their health, where they are and what they keep in their
    /// ender chest.
    fn sheet(version: i32, level: i32, health: f32, place: i32, chest: &str) -> Sheet {
        let int = |name: &str, n: i32| named(3, name, &n.to_be_bytes());
        let mods = group("ForgeCaps", &[int("backpack", level)]);
        let life = named(5, "Health", &health.to_be_bytes());
        let chest = list("EnderItems", &[pile(chest, vec![])]);
        let world = int("WorldUUIDMost", place);
        let all = [int("DataVersion", version), int("XpLevel", level), life, int("Pos", place), world, chest, mods];
        Sheet::read(&pack(&group("", &all))).unwrap()
    }

    #[test]
    fn giving_back_their_things_keeps_what_they_stored_later() {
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
            assert_eq!(all["Pos"], all["WorldUUIDMost"], "the place and its world go together");
            ["XpLevel", "ForgeCaps/backpack", "Health", "Pos", "EnderItems/0/id"].map(|key| all[key].clone())
        };
        let copy = sheet(3465, 31, 20.0, 1, "nothing");
        let alive = sheet(3465, 0, 14.0, 2, "diamonds");
        assert_eq!(seen(copy.over(Some(&alive), &rules).unwrap()), ["31", "31", "20", "2", "diamonds"]);
        // They left without respawning: they cannot appear again where they died.
        let dead = sheet(3465, 0, 0.0, 2, "diamonds");
        assert_eq!(seen(copy.over(Some(&dead), &rules).unwrap()), ["31", "31", "20", "1", "diamonds"]);
        assert_eq!(seen(copy.over(None, &rules).unwrap()), ["31", "31", "20", "1", "nothing"], "with today's damaged, whole");
        let error = copy.over(Some(&sheet(3700, 0, 20.0, 2, "diamonds")), &rules).unwrap_err().to_string();
        assert!(error.contains("another version"), "{error}");
    }

    #[test]
    fn of_two_accounts_with_one_name_the_latest_goes_first() {
        let dir = std::env::temp_dir().join(format!("bonfire-accounts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rules = crate::profile::builtin().unwrap()[0].players.clone().unwrap();
        let id = |n: u8| format!("{n:08x}-0000-4000-8000-000000000000");
        let list = format!(
            r#"[{{"name":"Ana","uuid":"{}"}},{{"name":"Ana","uuid":"{}"}},{{"name":"Luis","uuid":"../x"}}]"#,
            id(9),
            id(1)
        );
        std::fs::write(dir.join("usercache.json"), list).unwrap();
        // The old one has no say over the one they use now.
        std::fs::write(dir.join("usernamecache.json"), format!(r#"{{"{}":"AnaVieja","{}":"Eva"}}"#, id(1), id(5))).unwrap();
        let found: Vec<(String, String)> = accounts(&dir, &rules);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, [(id(9), "Ana".into()), (id(1), "Ana".into()), (id(5), "Eva".to_string())]);
    }

    #[test]
    fn playtime_has_had_three_names() {
        let hour = Some(Duration::from_secs(3600));
        assert_eq!(playtime(br#"{"stats":{"minecraft:custom":{"minecraft:play_time":72000}}}"#), hour);
        assert_eq!(playtime(br#"{"stats":{"minecraft:custom":{"minecraft:play_one_minute":72000}}}"#), hour);
        assert_eq!(playtime(br#"{"stat.playOneMinute":72000,"stat.jump":3}"#), hour);
        assert_eq!((playtime(b"{}"), playtime(b"broken")), (None, None));
    }

    #[test]
    fn only_what_fits_in_a_command_or_a_path_gets_through() {
        assert!(["Steve", "_a_1", ".FromThePhone"].into_iter().all(is_name));
        assert!(["", "@a", "Ana Mar", "Ana\nstop", "../Ana", "Ñandú", &"a".repeat(33)].into_iter().all(|n| !is_name(n)));
        assert!(is_account("069a79f4-44e9-4726-a5be-fca90e38aaf5"));
        assert!(
            ["", "../../../../../../../../../bonfire.json", "069a79f444e94726a5befca90e38aaf5"].iter().all(|n| !is_account(n))
        );
    }

    #[test]
    fn counts_how_long_they_have_been_in() {
        let at = |text: &str| NaiveDateTime::parse_from_str(text, "%F %T").unwrap();
        let mut diary = Diary::default();
        diary.came("Ana", Some("ana".into()), at("2026-12-22 20:00:00"));
        // It got cut off and they joined again without being seen to leave.
        diary.came("ANA", None, at("2026-12-22 20:10:00"));
        diary.went(Some("ana"), at("2026-12-22 20:30:00"));
        diary.went(Some("ana"), at("2026-12-22 23:00:00"));
        let seen = &diary.0["ana"];
        assert_eq!((seen.name.as_str(), seen.seconds, seen.since), ("ANA", 1800, None));
        assert_eq!(seen.last, at("2026-12-22 20:30:00"), "leaving twice does not count twice");
        // Setting the PC clock back does not take away playtime.
        diary.came("ana", None, at("2026-12-22 20:40:00"));
        diary.went(None, at("2026-12-22 19:00:00"));
        assert_eq!(diary.0["ana"].seconds, 1800);

        // However many names go by, it keeps the latest and whoever is still inside.
        diary.came("Eva", None, at("2026-12-22 21:00:00"));
        for n in 0..REMEMBERED as i64 {
            let now = at("2026-12-22 21:00:00") + chrono::TimeDelta::seconds(n + 1);
            diary.came(&format!("nobody{n}"), None, now);
            diary.went(Some(&format!("nobody{n}")), now);
        }
        assert_eq!((diary.0.len(), diary.0.contains_key("eva"), diary.0.contains_key("ana")), (REMEMBERED, true, false));
    }
}
