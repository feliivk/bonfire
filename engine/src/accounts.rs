//! Who is who: how each player gets in, which account they use and which one is given operator
//! permission.

use crate::engine::Engine;
use crate::files;
use crate::profile::{Operator, Profile};
use crate::server::{Access, Launched, Phase, Player, Record, Server, What, Who};
use anyhow::Result;
use serde_json::Value as Json;
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::sleep;

/// How long the game may take to write to its file what it was asked.
const LAG: Duration = Duration::from_secs(30);
/// How many times the same thing is asked, in case it did not find the account.
const TRIES: u32 = 3;

/// How long to watch after someone joins with the name of someone in charge, and how often to
/// check.
const WATCH: Duration = Duration::from_secs(5);
const LOOK: Duration = Duration::from_millis(100);

/// The address the console shows: `127.0.0.1`, `[::1]`, `[fe80::1%5]`…
fn address(text: &str) -> Option<IpAddr> {
    let text = text.trim_matches(['[', ']']);
    let ip: IpAddr = text.split('%').next()?.parse().ok()?;
    Some(ip.to_canonical())
}

/// Where someone came from: the owner, from this PC; each friend, through the tunnel and with their
/// own address.
///
/// `port` is used to check that someone really is connected from there. The console repeats things
/// players type, and one could look like a join.
pub(crate) fn who(server: &Server, ip: &str, port: Option<&str>) -> Who {
    let Some(ip) = address(ip) else { return Who::Unknown };
    let game = server.state().launched.as_ref().map(|l| l.port);
    let told = game.zip(port.and_then(|port| port.parse().ok()));
    if told.is_some_and(|(game, port)| tunnel::is_connected(game, SocketAddr::new(ip, port)) == Some(false)) {
        return Who::Unknown;
    }
    match ip {
        IpAddr::V4(Ipv4Addr::LOCALHOST) | IpAddr::V6(Ipv6Addr::LOCALHOST) => Who::Owner,
        ip => server.friend_at(&ip.to_string()).map_or(Who::Unknown, Who::Friend),
    }
}

fn has(names: &[String], player: &str) -> bool {
    names.iter().any(|name| name.eq_ignore_ascii_case(player))
}

/// Whether they can be named in a command. Without account checking someone can be called `@a`, and
/// it would be a command for everyone.
fn nameable(player: &str) -> bool {
    !player.is_empty() && !player.starts_with('@') && player.bytes().all(|b| b.is_ascii_graphic())
}

/// Whether the game checks whose each account is. If not, anyone can take whatever name they like.
fn checks(game: &Profile, launched: Option<&Launched>) -> bool {
    let key = game.properties.as_ref().and_then(|p| p.accounts.as_ref());
    let told = key.zip(launched).and_then(|(key, launched)| launched.properties.get(key));
    told.is_none_or(|text| text.eq_ignore_ascii_case("true"))
}

/// The permission goes with the account's number, and one person has one if accounts are checked
/// and another if not. Console ones are of neither type.
pub(crate) fn suits(one: &Json, checked: bool) -> bool {
    let kind = one["uuid"].as_str().and_then(|id| id.split('-').nth(2)?.chars().next());
    kind != Some(if checked { '3' } else { '4' })
}

/// The operators the game's file lists and that count now.
fn listed(raw: &[u8], checked: bool) -> Result<Vec<String>> {
    let list: Vec<Json> = serde_json::from_slice(raw)?;
    Ok(list.iter().filter(|one| suits(one, checked)).filter_map(|one| one["name"].as_str().map(String::from)).collect())
}

/// What is known about the operators since the server was turned on.
#[derive(Default)]
pub(crate) struct Ranks {
    /// The last thing requested for each one.
    asked: HashMap<String, Asked>,
    /// Who was one the last time it was checked, and the time before.
    seen: [Vec<String>; 2],
    /// Until when to watch that nobody else is one.
    watch: Option<Instant>,
}

struct Asked {
    grant: bool,
    at: Instant,
    times: u32,
    /// The opposite had been requested recently, and may also be on its way.
    crossed: bool,
}

impl Ranks {
    /// What was requested, while the game's file may be lagging behind.
    fn asked(&self, player: &str) -> Option<bool> {
        self.asked.get(player).filter(|a| a.at.elapsed() < LAG || a.times >= TRIES).map(|a| a.grant)
    }

    fn ask(&mut self, player: &str, grant: bool) {
        let last = self.asked.get(player);
        let times = last.filter(|a| a.grant == grant).map_or(0, |a| a.times) + 1;
        let crossed = last.is_some_and(|a| a.at.elapsed() < LAG && (a.grant != grant || a.crossed));
        self.asked.insert(player.into(), Asked { grant, at: Instant::now(), times, crossed });
    }

    /// What the game's file says may be from before the last command.
    fn crossed(&self, player: &str) -> bool {
        self.asked.get(player).is_some_and(|a| a.crossed && a.at.elapsed() < LAG)
    }

    fn gave(&self, player: &str) -> bool {
        self.asked.get(player).is_some_and(|a| a.grant)
    }
}

impl Record {
    fn access(&self, who: &Who) -> Option<&Access> {
        match who {
            Who::Owner => Some(&self.owner),
            Who::Friend(name) => self.friends.get(name),
            Who::Unknown => None,
        }
    }

    fn access_mut(&mut self, who: &Who) -> Option<&mut Access> {
        match who {
            Who::Owner => Some(&mut self.owner),
            Who::Friend(name) => self.friends.get_mut(name),
            Who::Unknown => None,
        }
    }

    fn accesses(&self) -> impl Iterator<Item = &Access> {
        self.friends.values().chain([&self.owner])
    }

    fn accesses_mut(&mut self) -> impl Iterator<Item = &mut Access> {
        self.friends.values_mut().chain([&mut self.owner])
    }

    /// Someone is in charge and plays under that name.
    fn commands(&self, player: &str) -> bool {
        self.accesses().any(|a| a.operator && a.player.as_deref().is_some_and(|own| own.eq_ignore_ascii_case(player)))
    }

    /// Came in through the slot of someone in charge, and with the name of someone in charge.
    fn rules(&self, player: &Player) -> bool {
        self.access(&player.who).is_some_and(|a| a.operator) && self.commands(&player.name)
    }

    /// Someone with an invitation uses the name of someone in charge, without having that
    /// permission.
    fn poses(&self, player: &Player) -> bool {
        matches!(player.who, Who::Friend(_)) && self.commands(&player.name) && !self.rules(player)
    }

    /// Records which account someone came in with. Operator permission belongs to an account: if
    /// another arrives later through the same slot, it waits to be confirmed as theirs. `operator`:
    /// the game had already given it.
    fn meet(&mut self, player: &Player, operator: bool) {
        let name = Some(player.name.clone());
        let taken = self.accesses().any(|a| a.player == name);
        let owner = player.who == Who::Owner;
        let operator = operator && !has(&self.demote, &player.name);
        match self.access_mut(&player.who) {
            Some(access) if access.player == name => access.pending = None,
            // It is another person's, who came to play here. Or the owner's, who came in earlier
            // from another PC with an invitation: there is no knowing, so it asks.
            Some(access) if taken => {
                if owner && access.player.is_none() {
                    access.pending = name;
                }
            }
            Some(access) if access.player.is_some() && (access.operator || access.granted) => access.pending = name,
            Some(access) => {
                (access.player, access.pending, access.granted) = (name, None, operator);
                access.operator |= operator;
            }
            None => {}
        }
    }

    /// What was changed from inside the game, with `/op` and `/deop`.
    fn recall(&mut self, now: &[String]) {
        let mut known: Vec<String> = self.accesses().filter(|a| a.operator).filter_map(|a| a.player.clone()).collect();
        known.extend(self.demote.clone());
        for access in self.accesses_mut().filter(|a| a.operator == a.granted) {
            let Some(player) = &access.player else { continue };
            // They have it through another invitation, or it closed before the game took it away.
            if !access.operator && has(&known, player) {
                continue;
            }
            access.granted = has(now, player);
            access.operator = access.granted;
        }
    }

    /// The commands still needed for whoever should be in charge to be, with whether each one
    /// grants the permission.
    ///
    /// With account checking, it belongs to an account and it always has it. Without it, to whoever
    /// comes in through its slot and only while playing; there only the one bonfire gave is
    /// removed.
    fn orders(&mut self, ranks: &Ranks, players: &[Player], checked: bool, listed: Option<&[String]>) -> BTreeMap<String, bool> {
        let command: Vec<String> = match checked {
            true => self.accesses().filter(|a| a.operator).filter_map(|a| a.player.clone()).collect(),
            false => players.iter().filter(|p| self.rules(p)).map(|p| p.name.clone()).collect(),
        };
        let written = |player: &str| listed.map(|all| has(all, player));
        let now = |player: &str| ranks.asked(player).or_else(|| written(player));
        let mut orders = BTreeMap::new();

        let mut demote = std::mem::take(&mut self.demote);
        demote.extend(ranks.asked.iter().filter(|(_, a)| a.grant).map(|(player, _)| player.clone()));
        for access in self.accesses_mut().filter(|a| !a.operator) {
            demote.extend(access.player.clone().filter(|_| std::mem::take(&mut access.granted)));
        }
        demote.sort();
        demote.dedup();
        demote.retain(|player| {
            if has(&command, player) {
                return false;
            }
            let still = now(player).unwrap_or(true);
            if still {
                orders.insert(player.clone(), false);
            }
            // Taken as done when the file says so, a while after asking.
            still || ranks.asked(player).is_some()
        });
        self.demote = demote;

        if checked {
            // What is already done is not checked again: it can be changed in the game.
            for access in self.accesses_mut().filter(|a| a.operator && !a.granted) {
                let Some(player) = &access.player else { continue };
                let has_it = now(player).unwrap_or(false);
                access.granted = has_it && written(player).unwrap_or(false) && !ranks.crossed(player);
                if !has_it {
                    orders.insert(player.clone(), true);
                }
            }
        } else {
            orders.extend(command.into_iter().filter(|player| !now(player).unwrap_or(false)).map(|player| (player, true)));
        }
        orders
    }
}

impl Engine {
    /// Whether the game checks accounts now or, when off, once it is turned on.
    pub(crate) fn checks_accounts(&self, server: &Server) -> bool {
        let state = server.state();
        let Ok(game) = self.game(&state.record.game) else { return true };
        state.launched.as_ref().map_or_else(|| checks(game, Some(&self.launch_facts(&state))), |on| checks(game, Some(on)))
    }

    /// Whom the game gave that permission, if it can be known.
    fn listed(&self, server: &Server, rules: &Operator, checked: bool) -> Option<Vec<String>> {
        match files::read(&server.files().join(&rules.file)).ok()? {
            Some(raw) => listed(&raw, checked).ok(),
            None => Some(vec![]),
        }
    }

    /// Someone joined. Returns whether they get kicked for being named like someone in charge:
    /// without account checking, that is enough to play as that person.
    pub(crate) fn meet(&self, server: &Arc<Server>, game: &Profile, player: &Player) -> bool {
        let checked = checks(game, server.state().launched.as_ref());
        if !checked && server.record().poses(player) {
            if let Some(rules) = game.operator.as_ref().filter(|_| nameable(&player.name)) {
                server.state().send(&rules.taken.order().replace("{player}", &player.name));
            }
            // If it was given by hand it is removed too: that name can no longer be trusted.
            server.mark(|r| r.demote.push(player.name.clone()));
            self.watch_operators(server);
            server.event(What::Posed { player: player.name.clone(), friend: player.friend() });
            return true;
        }
        // From another PC at home there is no knowing who it is, and they take the place of someone
        // in charge.
        if !checked && player.who == Who::Unknown && server.ranks.lock().unwrap().gave(&player.name) {
            self.watch_operators(server);
        }
        let known = game.operator.as_ref().and_then(|rules| self.listed(server, rules, checked)).unwrap_or_default();
        let listed = has(&known, &player.name);
        let asked = {
            let mut ranks = server.ranks.lock().unwrap();
            // The game stores each name's number, and until they joined it may have been the one
            // from when accounts were not checked.
            if checked && ranks.gave(&player.name) && !listed {
                ranks.asked.remove(&player.name);
            }
            ranks.asked(&player.name)
        };
        server.mark(|r| r.meet(player, checked && asked.unwrap_or(listed)));
        false
    }

    /// Before turning on. Without account checking nobody starts as operator: anyone joining with
    /// that name would be one. It is left over if the server closed with someone in charge inside.
    /// And when checking them again, those no longer count.
    pub(crate) fn reset_operators(&self, server: &Server, game: &Profile, launched: &Launched) -> Result<()> {
        *server.ranks.lock().unwrap() = Ranks::default();
        let Some(rules) = &game.operator else { return Ok(()) };
        let (path, record, checked) = (server.files().join(&rules.file), server.record(), checks(game, Some(launched)));
        let ours: Vec<String> = record.accesses().filter_map(|a| a.player.clone()).chain(record.demote.clone()).collect();
        let old = |one: &Json| one["name"].as_str().is_some_and(|name| has(&ours, name)) && !(checked && suits(one, true));
        let list = files::read(&path)?.and_then(|raw| serde_json::from_slice::<Vec<Json>>(&raw).ok()).unwrap_or_default();
        let (gone, kept): (Vec<Json>, Vec<Json>) = list.into_iter().partition(old);
        if !gone.is_empty() {
            files::save_json(&path, &kept)?;
        }
        let gone: Vec<String> = gone.iter().filter_map(|one| one["name"].as_str().map(String::from)).collect();
        server.mark(|r| {
            if !checked {
                r.demote.clear();
            }
            let again = |a: &&mut Access| !checked || a.player.as_deref().is_some_and(|player| has(&gone, player));
            r.accesses_mut().filter(again).for_each(|a| a.granted = false);
        });
        Ok(())
    }

    /// What was changed from inside the game. Checked on opening, when no command is on its way.
    pub(crate) fn recall_operators(&self, server: &Server, game: &Profile) {
        let Some(rules) = &game.operator else { return };
        let checked = checks(game, server.state().launched.as_ref());
        let Some(now) = self.listed(server, rules, checked) else { return };
        if checked {
            server.mark(|r| r.recall(&now));
        }
        server.ranks.lock().unwrap().seen = [now.clone(), now];
    }

    /// Grants and removes operator permission as appropriate. When off it does nothing: it stays
    /// pending until turned on.
    pub(crate) fn sync_operators(&self, server: &Server) -> Result<()> {
        let game = self.game(&server.record().game)?;
        let Some(rules) = &game.operator else { return Ok(()) };
        // One at a time: they go out in the same order they are decided.
        let mut ranks = server.ranks.lock().unwrap();
        let (players, checked) = {
            let state = server.state();
            if state.phase != Phase::On {
                return Ok(());
            }
            (state.players.clone(), checks(game, state.launched.as_ref()))
        };
        let listed = self.listed(server, rules, checked);
        let mut orders = BTreeMap::new();
        server.mark(|r| orders = r.orders(&ranks, &players, checked, listed.as_deref()));
        for (player, grant) in orders.into_iter().filter(|(player, _)| nameable(player)) {
            let order = if grant { &rules.grant } else { &rules.revoke };
            if server.state().send(&order.replace("{player}", &player)) {
                ranks.ask(&player, grant);
            }
        }
        Ok(())
    }

    /// Checks every so often whether the game has done what it was asked.
    pub(crate) fn follow_operators(&self, server: &Server) {
        let record = server.record();
        let Ok(game) = self.game(&record.game) else { return };
        let Some(rules) = &game.operator else { return };
        let checked = {
            let state = server.state();
            if state.phase != Phase::On {
                return;
            }
            checks(game, state.launched.as_ref())
        };
        let waiting = record.accesses().any(|a| a.player.is_some() && a.operator != a.granted);
        if waiting || !record.demote.is_empty() {
            let _ = self.sync_operators(server);
        }
        if let Some(now) = self.listed(server, rules, checked).filter(|_| !checked) {
            let mut ranks = server.ranks.lock().unwrap();
            if ranks.watch.is_none() {
                ranks.seen = [now, std::mem::take(&mut ranks.seen[0])];
            }
        }
    }

    /// Someone joining with the name of someone in charge is an operator for an instant, until
    /// kicked, and that is enough to give the permission to another account of theirs. For a while
    /// it is removed from anyone who did not have it before.
    fn watch_operators(&self, server: &Arc<Server>) {
        let already = server.ranks.lock().unwrap().watch.replace(Instant::now() + WATCH).is_some();
        if already {
            return;
        }
        let (engine, server) = (self.clone(), server.clone());
        tokio::spawn(async move {
            while engine.undo_operators(&server) {
                sleep(LOOK).await;
            }
        });
    }

    /// Returns `false` when there is no need to keep watching.
    fn undo_operators(&self, server: &Server) -> bool {
        let record = server.record();
        let rules = self.game(&record.game).ok().and_then(|game| game.operator.as_ref());
        let now = rules.and_then(|rules| self.listed(server, rules, false));
        let mut ranks = server.ranks.lock().unwrap();
        let mut state = server.state();
        let over = state.phase != Phase::On || ranks.watch.is_none_or(|until| until < Instant::now());
        let Some(rules) = rules.filter(|_| !over) else {
            ranks.watch = None;
            return false;
        };
        let trusted = |name: &String| state.players.iter().any(|p| p.name == *name && record.rules(p));
        let new: Vec<String> = now
            .unwrap_or_default()
            .into_iter()
            .filter(|name| nameable(name) && !has(&ranks.seen[1], name) && !ranks.gave(name) && !trusted(name))
            .filter(|name| ranks.asked.get(name).is_none_or(|a| a.at.elapsed() > 3 * LOOK))
            .collect();
        for name in new {
            state.send(&rules.revoke.replace("{player}", &name));
            ranks.ask(&name, false);
        }
        true
    }

    /// The other account they came in with is theirs too, and keeps the permission.
    pub fn accept_account(&self, id: &str, friend: Option<&str>) -> Result<()> {
        let server = self.server(id)?;
        let who = friend.map_or(Who::Owner, |name| Who::Friend(name.into()));
        server.edit(|r| {
            let Some(access) = r.access_mut(&who).filter(|a| a.pending.is_some()) else { return };
            let old = std::mem::replace(&mut access.player, access.pending.take());
            access.granted = false;
            r.demote.extend(old);
        })?;
        self.sync_operators(&server)?;
        self.changed(&server);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn understands_console_addresses() {
        let read = |text| address(text).map(|ip| ip.to_string());
        assert_eq!(read("127.77.0.3").as_deref(), Some("127.77.0.3"));
        for own in ["127.0.0.1", "[::ffff:127.0.0.1]"] {
            assert_eq!(read(own).as_deref(), Some("127.0.0.1"));
        }
        for own in ["[::1]", "[0:0:0:0:0:0:0:1%0]", "0:0:0:0:0:0:0:1"] {
            assert_eq!(read(own).as_deref(), Some("::1"));
        }
        assert_eq!(read("odd"), None);
    }

    fn at(who: Who, name: &str) -> Player {
        Player { name: name.into(), who }
    }

    #[test]
    fn permission_belongs_to_an_account_not_to_a_pc() {
        let mut r = Record::new("Island".into(), "minecraft", "paper", "26.3");
        let luis = || Who::Friend("Luis".into());
        r.friends.insert("Luis".into(), Access::default());
        r.meet(&at(Who::Owner, "Steve"), false);
        assert_eq!(r.owner.player.as_deref(), Some("Steve"), "the first one to arrive from this PC");

        // Their sister plays on the same PC, or someone opened another door to it.
        r.meet(&at(Who::Owner, "Eva"), false);
        assert_eq!((r.owner.player.as_deref(), r.owner.pending.as_deref()), (Some("Steve"), Some("Eva")));
        r.meet(&at(Who::Owner, "Steve"), false);
        assert_eq!(r.owner.pending, None, "the usual one came back");

        // With no permission to lose, the account changes without asking.
        r.meet(&at(luis(), "Luis_1"), false);
        r.meet(&at(luis(), "Luis_2"), false);
        assert_eq!(r.friends["Luis"].player.as_deref(), Some("Luis_2"));
        r.friends.get_mut("Luis").unwrap().operator = true;
        r.meet(&at(luis(), "Luis_3"), false);
        assert_eq!(r.friends["Luis"].player.as_deref(), Some("Luis_2"));

        // The owner, visiting at Luis's place, does not become Luis.
        r.meet(&at(luis(), "Steve"), false);
        assert_eq!((r.friends["Luis"].player.as_deref(), r.owner.player.as_deref()), (Some("Luis_2"), Some("Steve")));
        r.meet(&at(Who::Unknown, "Nobody"), true);
        assert!(!r.accesses().any(|a| a.player.as_deref() == Some("Nobody")));
    }

    #[test]
    fn asks_if_the_owner_already_came_in_with_an_invitation() {
        let mut r = Record::new("Island".into(), "minecraft", "paper", "26.3");
        r.friends.insert("Notebook".into(), Access::default());
        r.meet(&at(Who::Friend("Notebook".into()), "Steve"), false);
        r.meet(&at(Who::Owner, "Steve"), false);
        assert_eq!((r.owner.player.as_deref(), r.owner.pending.as_deref()), (None, Some("Steve")));
        // It was a visiting friend: the owner plays later.
        r.meet(&at(Who::Owner, "Marta"), false);
        assert_eq!((r.owner.player.as_deref(), r.owner.pending.as_deref()), (Some("Marta"), None));
    }

    fn names(all: &[&str]) -> Vec<String> {
        all.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn account_number_says_whether_the_permission_counts() {
        let raw = br#"[{"uuid":"069a79f4-44e9-4726-a5be-fca90e38aaf5","name":"Steve"},
            {"uuid":"5627dd98-e6be-3c21-b8a8-e92344183641","name":"Eva"},
            {"uuid":"00000000-0000-0000-0009-01f1e2d3c4b5","name":".Phone"},{"name":"Raro"}]"#;
        assert_eq!(listed(raw, true).unwrap(), ["Steve", ".Phone", "Raro"]);
        assert_eq!(listed(raw, false).unwrap(), ["Eva", ".Phone", "Raro"]);
        assert!(listed(b"[{", true).is_err());
    }

    #[test]
    fn remembers_what_was_changed_inside_the_game() {
        let start = |operator, granted| {
            let mut r = Record::new("Island".into(), "minecraft", "paper", "26.3");
            r.owner = Access { player: Some("Steve".into()), operator: true, granted: true, ..Access::default() };
            r.friends.insert("Luis".into(), Access { player: Some("Luis_1".into()), operator, granted, ..Access::default() });
            // The owner also comes in from another PC, without permission on that invitation.
            r.friends.insert("Notebook".into(), Access { player: Some("Steve".into()), ..Access::default() });
            r
        };
        let luis = |r: &Record| (r.friends["Luis"].operator, r.friends["Luis"].granted);
        let mut r = start(false, false);
        r.recall(&names(&["Steve", "Luis_1"]));
        assert_eq!((luis(&r), r.friends["Notebook"].operator), ((true, true), false), "it was given with /op");
        let mut r = start(true, true);
        r.recall(&names(&["Steve"]));
        assert_eq!((luis(&r), r.owner.operator), ((false, false), true), "it was taken away with /deop");
        // It was requested, and the game closed before doing it: it has to be requested again.
        let mut r = start(true, false);
        r.recall(&[]);
        assert_eq!(luis(&r), (true, false));
    }

    #[test]
    fn bonfire_does_not_remove_one_given_by_hand() {
        // Without account checking, and the one in charge plays from another PC at home.
        let mut r = Record::new("Island".into(), "minecraft", "paper", "26.3");
        r.owner.player = Some("Steve".into());
        let (mut ranks, home) = (Ranks::default(), at(Who::Unknown, "Steve"));
        assert!(r.orders(&ranks, std::slice::from_ref(&home), false, Some(&names(&["Steve"]))).is_empty());
        // The one bonfire gave to whoever plays on this PC, yes.
        let given = r.orders(&ranks, &[at(Who::Owner, "Steve")], false, Some(&[]));
        assert_eq!(given, BTreeMap::from([("Steve".to_string(), true)]));
        ranks.ask("Steve", true);
        let taken = r.orders(&ranks, &[home], false, Some(&names(&["Steve"])));
        assert_eq!(taken, BTreeMap::from([("Steve".to_string(), false)]));
    }

    /// More time passes than the game takes to do something.
    fn later(ranks: &mut Ranks) {
        ranks.asked.values_mut().for_each(|a| a.at = a.at.checked_sub(2 * LAG).unwrap_or(a.at));
    }

    #[test]
    fn does_not_ask_for_the_same_thing_endlessly() {
        let mut r = Record::new("Island".into(), "minecraft", "paper", "26.3");
        r.owner.player = Some("Nobody".into());
        let mut ranks = Ranks::default();
        let mut asked = 0;
        for _ in 0..20 {
            for (player, grant) in r.orders(&ranks, &[], true, Some(&[])) {
                ranks.ask(&player, grant);
                asked += 1;
            }
            // Time passed and the game did not do it.
            later(&mut ranks);
        }
        assert_eq!(asked, TRIES);
        assert!(!r.owner.granted);
    }

    /// Everything that can happen, in any order and with the game handling commands when it can: in
    /// the end whoever should be in charge is, and nobody else.
    #[test]
    fn whatever_happens_the_right_people_are_in_charge() {
        let mut seed = 7u64;
        let mut dice = move |sides: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % sides
        };
        for round in 0..4000 {
            let checked = round % 2 == 0;
            let mut r = Record::new("Island".into(), "minecraft", "paper", "26.3");
            for friend in ["Luis", "Ana"] {
                r.friends.insert(friend.into(), Access::default());
            }
            let (mut ranks, mut file) = (Ranks::default(), Vec::<String>::new());
            let mut queue = VecDeque::<(String, bool)>::new();
            let mut players: Vec<Player> = vec![];
            // What was chosen in the window: nothing else can change it.
            let mut chosen = HashMap::from([("Luis".to_string(), false), ("Ana".to_string(), false)]);
            let mut owner = true;
            let mut story = vec![];
            for step in 0..40 {
                let who = [Who::Owner, Who::Friend("Luis".into()), Who::Friend("Ana".into()), Who::Unknown][dice(4)].clone();
                let name = ["Steve", "Luis_1", "Ana_1", "Eva"][dice(4)];
                let act = dice(8);
                story.push(format!("{act} {who:?} {name}"));
                match act {
                    0 | 1 => {
                        let player = at(who, name);
                        players.retain(|p| p.name != name);
                        players.push(player.clone());
                        if !checked && r.poses(&player) {
                            r.demote.push(name.into());
                        } else {
                            let known = checked && ranks.asked(name).unwrap_or_else(|| has(&file, name));
                            r.meet(&player, known);
                        }
                    }
                    2 => players.retain(|p| p.who != who),
                    3 => {
                        if let Some(access) = r.access_mut(&who) {
                            access.operator = !access.operator;
                            let gone = access.player.clone().filter(|_| !access.operator);
                            r.demote.extend(gone);
                        }
                        match &who {
                            Who::Owner => owner = !owner,
                            Who::Friend(friend) => _ = chosen.entry(friend.clone()).and_modify(|on| *on = !*on),
                            Who::Unknown => {}
                        }
                    }
                    4 => {
                        if let Some(access) = r.access_mut(&who).filter(|a| a.pending.is_some()) {
                            let old = std::mem::replace(&mut access.player, access.pending.take());
                            access.granted = false;
                            r.demote.extend(old);
                        }
                    }
                    5 => {
                        if let Who::Friend(friend) = &who {
                            players.retain(|p| p.who != who);
                            let gone = r.friends.insert(friend.clone(), Access::default());
                            r.demote.extend(gone.and_then(|a| a.player));
                            chosen.insert(friend.clone(), false);
                        }
                    }
                    // Time passes, and the game has done everything it was asked.
                    6 => {
                        for (player, grant) in queue.drain(..) {
                            file.retain(|name| *name != player);
                            file.extend(grant.then_some(player));
                        }
                        later(&mut ranks);
                    }
                    // It closes abruptly, with commands on their way, and is turned on again.
                    _ => {
                        (ranks, queue, players) = (Ranks::default(), Default::default(), vec![]);
                        if checked {
                            r.recall(&file);
                        } else {
                            file.retain(|name| !r.accesses().any(|a| a.player.as_ref() == Some(name)) && !has(&r.demote, name));
                            r.demote.clear();
                            r.accesses_mut().for_each(|a| a.granted = false);
                        }
                    }
                }
                let same = r.owner.operator == owner && r.friends.iter().all(|(name, a)| a.operator == chosen[name]);
                assert!(same, "ronda {round}: {story:#?} {r:?}");
                // Someone may join before the permissions are handed out.
                if step < 36 && act != 7 && dice(4) == 0 {
                    continue;
                }
                // In the last steps the game is already up to date.
                let served = if step > 36 { queue.len() } else { dice(3) };
                for (player, grant) in r.orders(&ranks, &players, checked, Some(&file)) {
                    ranks.ask(&player, grant);
                    queue.push_back((player, grant));
                }
                for (player, grant) in queue.drain(..served.min(queue.len())) {
                    file.retain(|name| *name != player);
                    file.extend(grant.then_some(player));
                }
            }
            for (player, grant) in queue.drain(..) {
                file.retain(|name| *name != player);
                file.extend(grant.then_some(player));
            }
            let mut wanted: Vec<String> = match checked {
                true => r.accesses().filter(|a| a.operator).filter_map(|a| a.player.clone()).collect(),
                false => players.iter().filter(|p| r.rules(p)).map(|p| p.name.clone()).collect(),
            };
            wanted.sort();
            wanted.dedup();
            file.sort();
            assert_eq!(file, wanted, "ronda {round}: {story:#?}");
            // And there is nothing left to request.
            later(&mut ranks);
            assert!(r.orders(&ranks, &players, checked, Some(&file)).is_empty(), "ronda {round}");
            assert!(!checked || r.accesses().all(|a| a.player.is_none() || a.operator == a.granted), "ronda {round}: {r:?}");
        }
    }

    #[test]
    fn shows_if_they_were_already_operator() {
        let mut r = Record::new("Island".into(), "minecraft", "paper", "26.3");
        r.friends.insert("Luis".into(), Access::default());
        r.meet(&at(Who::Friend("Luis".into()), "Luis_1"), true);
        assert!(r.friends["Luis"].operator && r.friends["Luis"].granted);
    }

    #[test]
    fn sharing_a_name_with_someone_in_charge_gives_no_permission() {
        let mut r = Record::new("Island".into(), "minecraft", "paper", "26.3");
        r.owner.player = Some("Steve".into());
        for (friend, operator) in [("Luis", false), ("Ana", true)] {
            r.friends.insert(friend.into(), Access { operator, ..Access::default() });
        }
        let from = |friend: &str, name: &str| at(Who::Friend(friend.into()), name);
        assert!(r.poses(&from("Luis", "Steve")) && r.poses(&from("Luis", "steve")));
        assert!(!r.poses(&from("Luis", "Luis_1")));
        assert!(!r.poses(&from("Ana", "Steve")), "Ana can already do the same");
        assert!(!r.poses(&at(Who::Owner, "Steve")));
        r.owner.operator = false;
        assert!(!r.poses(&from("Luis", "Steve")), "there is nothing to gain");
    }
}
