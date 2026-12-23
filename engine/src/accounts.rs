//! Quién es quién: por dónde llega cada jugador, qué cuenta usa y a cuál se le da
//! el permiso de operador.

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

/// Lo que puede tardar el juego en escribir en su archivo lo que se le pidió.
const LAG: Duration = Duration::from_secs(30);
/// Las veces que se pide lo mismo, por si no encontró la cuenta.
const TRIES: u32 = 3;

/// Cuánto se vigila después de que alguien entre con el nombre de quien manda, y
/// cada cuánto se mira.
const WATCH: Duration = Duration::from_secs(5);
const LOOK: Duration = Duration::from_millis(100);

/// La dirección que enseña la consola: `127.0.0.1`, `[::1]`, `[fe80::1%5]`…
fn address(text: &str) -> Option<IpAddr> {
    let text = text.trim_matches(['[', ']']);
    let ip: IpAddr = text.split('%').next()?.parse().ok()?;
    Some(ip.to_canonical())
}

/// Por dónde llegó alguien: el dueño, desde este PC; cada amigo, por el túnel y con
/// su propia dirección.
///
/// Con `port` se mira que de verdad haya alguien conectado desde ahí. La consola
/// repite cosas que escriben los jugadores, y una podría parecer una entrada.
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

/// Si se le puede nombrar en una orden. Sin comprobar las cuentas alguien puede
/// llamarse `@a`, y sería una orden para todos.
fn nameable(player: &str) -> bool {
    !player.is_empty() && !player.starts_with('@') && player.bytes().all(|b| b.is_ascii_graphic())
}

/// Si el juego comprueba de quién es cada cuenta. Si no, cualquiera puede ponerse el
/// nombre que quiera.
fn checks(game: &Profile, launched: Option<&Launched>) -> bool {
    let key = game.properties.as_ref().and_then(|p| p.accounts.as_ref());
    let told = key.zip(launched).and_then(|(key, launched)| launched.properties.get(key));
    told.is_none_or(|text| text.eq_ignore_ascii_case("true"))
}

/// El permiso va con el número de la cuenta, y una misma persona tiene uno si se
/// comprueban y otro si no. Las de consola no son de ninguno de los dos tipos.
pub(crate) fn suits(one: &Json, checked: bool) -> bool {
    let kind = one["uuid"].as_str().and_then(|id| id.split('-').nth(2)?.chars().next());
    kind != Some(if checked { '3' } else { '4' })
}

/// Los operadores que dice el archivo del juego y valen ahora.
fn listed(raw: &[u8], checked: bool) -> Result<Vec<String>> {
    let list: Vec<Json> = serde_json::from_slice(raw)?;
    Ok(list.iter().filter(|one| suits(one, checked)).filter_map(|one| one["name"].as_str().map(String::from)).collect())
}

/// Lo que se sabe de los operadores desde que se encendió el servidor.
#[derive(Default)]
pub(crate) struct Ranks {
    /// Lo último que se pidió para cada uno.
    asked: HashMap<String, Asked>,
    /// Quiénes lo eran la última vez que se miró, y la anterior.
    seen: [Vec<String>; 2],
    /// Hasta cuándo se vigila que nadie más lo sea.
    watch: Option<Instant>,
}

struct Asked {
    grant: bool,
    at: Instant,
    times: u32,
    /// Lo contrario se había pedido hace poco, y también puede ir de camino.
    crossed: bool,
}

impl Ranks {
    /// Lo que se pidió, mientras el archivo del juego pueda ir por detrás.
    fn asked(&self, player: &str) -> Option<bool> {
        self.asked.get(player).filter(|a| a.at.elapsed() < LAG || a.times >= TRIES).map(|a| a.grant)
    }

    fn ask(&mut self, player: &str, grant: bool) {
        let last = self.asked.get(player);
        let times = last.filter(|a| a.grant == grant).map_or(0, |a| a.times) + 1;
        let crossed = last.is_some_and(|a| a.at.elapsed() < LAG && (a.grant != grant || a.crossed));
        self.asked.insert(player.into(), Asked { grant, at: Instant::now(), times, crossed });
    }

    /// Lo que dice el archivo del juego puede ser de antes de la última orden.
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

    /// Alguien manda y juega con ese nombre.
    fn commands(&self, player: &str) -> bool {
        self.accesses().any(|a| a.operator && a.player.as_deref().is_some_and(|own| own.eq_ignore_ascii_case(player)))
    }

    /// Entró por el sitio de alguien que manda, y con el nombre de alguien que manda.
    fn rules(&self, player: &Player) -> bool {
        self.access(&player.who).is_some_and(|a| a.operator) && self.commands(&player.name)
    }

    /// Alguien con invitación usa el nombre de quien manda, sin tener ese permiso.
    fn poses(&self, player: &Player) -> bool {
        matches!(player.who, Who::Friend(_)) && self.commands(&player.name) && !self.rules(player)
    }

    /// Apunta con qué cuenta entró alguien. El permiso de operador es de una cuenta:
    /// si después llega otra por el mismo sitio, espera a que se diga que es suya.
    /// `operator`: el juego ya se lo había dado.
    fn meet(&mut self, player: &Player, operator: bool) {
        let name = Some(player.name.clone());
        let taken = self.accesses().any(|a| a.player == name);
        let owner = player.who == Who::Owner;
        let operator = operator && !has(&self.demote, &player.name);
        match self.access_mut(&player.who) {
            Some(access) if access.player == name => access.pending = None,
            // Es la de otra persona, que vino a jugar aquí. O la del dueño, que entró
            // antes desde otro PC con una invitación: no se sabe, y se pregunta.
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

    /// Lo que se cambió desde dentro del juego, con `/op` y `/deop`.
    fn recall(&mut self, now: &[String]) {
        let mut known: Vec<String> = self.accesses().filter(|a| a.operator).filter_map(|a| a.player.clone()).collect();
        known.extend(self.demote.clone());
        for access in self.accesses_mut().filter(|a| a.operator == a.granted) {
            let Some(player) = &access.player else { continue };
            // Lo tiene por otra invitación, o se cerró antes de que el juego se lo quitara.
            if !access.operator && has(&known, player) {
                continue;
            }
            access.granted = has(now, player);
            access.operator = access.granted;
        }
    }

    /// Las órdenes que faltan para que mande quien tiene que mandar, con si es para
    /// darle el permiso.
    ///
    /// Comprobando las cuentas, es de una cuenta y lo tiene siempre. Sin comprobarlas,
    /// de quien entra por su sitio y solo mientras juega; ahí se quita únicamente el
    /// que dio bonfire.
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
            // Se da por hecho cuando lo dice el archivo, un rato después de pedirlo.
            still || ranks.asked(player).is_some()
        });
        self.demote = demote;

        if checked {
            // Lo que ya quedó hecho no se vuelve a mirar: en el juego se puede cambiar.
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
    /// Si el juego comprueba las cuentas ahora o, apagado, cuando se encienda.
    pub(crate) fn checks_accounts(&self, server: &Server) -> bool {
        let state = server.state();
        let Ok(game) = self.game(&state.record.game) else { return true };
        state.launched.as_ref().map_or_else(|| checks(game, Some(&self.launch_facts(&state))), |on| checks(game, Some(on)))
    }

    /// A quién le dio el juego ese permiso, si se puede saber.
    fn listed(&self, server: &Server, rules: &Operator, checked: bool) -> Option<Vec<String>> {
        match files::read(&server.files().join(&rules.file)).ok()? {
            Some(raw) => listed(&raw, checked).ok(),
            None => Some(vec![]),
        }
    }

    /// Entró alguien. Devuelve si se le echa por llamarse como quien manda: sin
    /// comprobar las cuentas, eso basta para jugar como esa persona.
    pub(crate) fn meet(&self, server: &Arc<Server>, game: &Profile, player: &Player) -> bool {
        let checked = checks(game, server.state().launched.as_ref());
        if !checked && server.record().poses(player) {
            if let Some(rules) = game.operator.as_ref().filter(|_| nameable(&player.name)) {
                server.state().send(&rules.taken.replace("{player}", &player.name));
            }
            // Si se lo dieron a mano también se le quita: ese nombre ya no es de fiar.
            server.mark(|r| r.demote.push(player.name.clone()));
            self.watch_operators(server);
            server.event(What::Posed { player: player.name.clone(), friend: player.friend() });
            return true;
        }
        // Desde otro PC de casa no se sabe quién es, y ocupa el lugar de quien manda.
        if !checked && player.who == Who::Unknown && server.ranks.lock().unwrap().gave(&player.name) {
            self.watch_operators(server);
        }
        let known = game.operator.as_ref().and_then(|rules| self.listed(server, rules, checked)).unwrap_or_default();
        let listed = has(&known, &player.name);
        let asked = {
            let mut ranks = server.ranks.lock().unwrap();
            // El juego se guarda el número de cada nombre, y hasta que entró pudo ser
            // el de cuando no se comprobaban las cuentas.
            if checked && ranks.gave(&player.name) && !listed {
                ranks.asked.remove(&player.name);
            }
            ranks.asked(&player.name)
        };
        server.mark(|r| r.meet(player, checked && asked.unwrap_or(listed)));
        false
    }

    /// Antes de encender. Sin comprobar las cuentas nadie empieza siendo operador: lo
    /// sería cualquiera que entrara con ese nombre. Queda de antes si el servidor se
    /// cerró con quien manda dentro. Y al comprobarlas otra vez, esos ya no valen.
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

    /// Lo que se cambió desde dentro del juego. Se mira al abrir, cuando no queda
    /// ninguna orden por el camino.
    pub(crate) fn recall_operators(&self, server: &Server, game: &Profile) {
        let Some(rules) = &game.operator else { return };
        let checked = checks(game, server.state().launched.as_ref());
        let Some(now) = self.listed(server, rules, checked) else { return };
        if checked {
            server.mark(|r| r.recall(&now));
        }
        server.ranks.lock().unwrap().seen = [now.clone(), now];
    }

    /// Da y quita el permiso de operador a quien corresponda. Apagado no hace
    /// nada: queda pendiente hasta que se encienda.
    pub(crate) fn sync_operators(&self, server: &Server) -> Result<()> {
        let game = self.game(&server.record().game)?;
        let Some(rules) = &game.operator else { return Ok(()) };
        // De una en una: salen en el mismo orden en que se deciden.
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

    /// Mira cada poco si el juego ya hizo lo que se le pidió.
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

    /// Quien entra con el nombre de quien manda es operador un instante, hasta que se
    /// le echa, y le basta para dar el permiso a otra cuenta suya. Durante un rato se
    /// le quita a cualquiera que antes no lo tuviera.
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

    /// Da `false` cuando ya no hay que seguir mirando.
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

    /// La otra cuenta con la que entró también es suya, y se queda con el permiso.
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
    fn entiende_las_direcciones_de_la_consola() {
        let read = |text| address(text).map(|ip| ip.to_string());
        assert_eq!(read("127.77.0.3").as_deref(), Some("127.77.0.3"));
        for own in ["127.0.0.1", "[::ffff:127.0.0.1]"] {
            assert_eq!(read(own).as_deref(), Some("127.0.0.1"));
        }
        for own in ["[::1]", "[0:0:0:0:0:0:0:1%0]", "0:0:0:0:0:0:0:1"] {
            assert_eq!(read(own).as_deref(), Some("::1"));
        }
        assert_eq!(read("raro"), None);
    }

    fn at(who: Who, name: &str) -> Player {
        Player { name: name.into(), who }
    }

    #[test]
    fn el_permiso_es_de_una_cuenta_y_no_de_un_pc() {
        let mut r = Record::new("Isla".into(), "minecraft", "paper", "26.3");
        let luis = || Who::Friend("Luis".into());
        r.friends.insert("Luis".into(), Access::default());
        r.meet(&at(Who::Owner, "Steve"), false);
        assert_eq!(r.owner.player.as_deref(), Some("Steve"), "la primera que llega desde este PC");

        // Su hermana juega en el mismo PC, o alguien abrió otra puerta hacia él.
        r.meet(&at(Who::Owner, "Eva"), false);
        assert_eq!((r.owner.player.as_deref(), r.owner.pending.as_deref()), (Some("Steve"), Some("Eva")));
        r.meet(&at(Who::Owner, "Steve"), false);
        assert_eq!(r.owner.pending, None, "volvió la de siempre");

        // Sin permiso que perder, la cuenta cambia sin preguntar.
        r.meet(&at(luis(), "Luis_1"), false);
        r.meet(&at(luis(), "Luis_2"), false);
        assert_eq!(r.friends["Luis"].player.as_deref(), Some("Luis_2"));
        r.friends.get_mut("Luis").unwrap().operator = true;
        r.meet(&at(luis(), "Luis_3"), false);
        assert_eq!(r.friends["Luis"].player.as_deref(), Some("Luis_2"));

        // El dueño, de visita en casa de Luis, no pasa a ser Luis.
        r.meet(&at(luis(), "Steve"), false);
        assert_eq!((r.friends["Luis"].player.as_deref(), r.owner.player.as_deref()), (Some("Luis_2"), Some("Steve")));
        r.meet(&at(Who::Unknown, "Nadie"), true);
        assert!(!r.accesses().any(|a| a.player.as_deref() == Some("Nadie")));
    }

    #[test]
    fn si_el_dueno_ya_entro_con_una_invitacion_se_pregunta() {
        let mut r = Record::new("Isla".into(), "minecraft", "paper", "26.3");
        r.friends.insert("Notebook".into(), Access::default());
        r.meet(&at(Who::Friend("Notebook".into()), "Steve"), false);
        r.meet(&at(Who::Owner, "Steve"), false);
        assert_eq!((r.owner.player.as_deref(), r.owner.pending.as_deref()), (None, Some("Steve")));
        // Era un amigo de visita: después juega quien lleva el servidor.
        r.meet(&at(Who::Owner, "Marta"), false);
        assert_eq!((r.owner.player.as_deref(), r.owner.pending.as_deref()), (Some("Marta"), None));
    }

    fn names(all: &[&str]) -> Vec<String> {
        all.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn el_numero_de_la_cuenta_dice_si_el_permiso_vale() {
        let raw = br#"[{"uuid":"069a79f4-44e9-4726-a5be-fca90e38aaf5","name":"Steve"},
            {"uuid":"5627dd98-e6be-3c21-b8a8-e92344183641","name":"Eva"},
            {"uuid":"00000000-0000-0000-0009-01f1e2d3c4b5","name":".Movil"},{"name":"Raro"}]"#;
        assert_eq!(listed(raw, true).unwrap(), ["Steve", ".Movil", "Raro"]);
        assert_eq!(listed(raw, false).unwrap(), ["Eva", ".Movil", "Raro"]);
        assert!(listed(b"[{", true).is_err());
    }

    #[test]
    fn recuerda_lo_que_se_cambio_dentro_del_juego() {
        let start = |operator, granted| {
            let mut r = Record::new("Isla".into(), "minecraft", "paper", "26.3");
            r.owner = Access { player: Some("Steve".into()), operator: true, granted: true, ..Access::default() };
            r.friends.insert("Luis".into(), Access { player: Some("Luis_1".into()), operator, granted, ..Access::default() });
            // Quien lleva el servidor también entra desde otro PC, sin permiso en esa invitación.
            r.friends.insert("Notebook".into(), Access { player: Some("Steve".into()), ..Access::default() });
            r
        };
        let luis = |r: &Record| (r.friends["Luis"].operator, r.friends["Luis"].granted);
        let mut r = start(false, false);
        r.recall(&names(&["Steve", "Luis_1"]));
        assert_eq!((luis(&r), r.friends["Notebook"].operator), ((true, true), false), "se lo dieron con /op");
        let mut r = start(true, true);
        r.recall(&names(&["Steve"]));
        assert_eq!((luis(&r), r.owner.operator), ((false, false), true), "se lo quitaron con /deop");
        // Se pidió, y el juego se cerró antes de hacerlo: hay que pedirlo otra vez.
        let mut r = start(true, false);
        r.recall(&[]);
        assert_eq!(luis(&r), (true, false));
    }

    #[test]
    fn el_que_se_dio_a_mano_no_lo_quita_bonfire() {
        // Sin comprobar las cuentas, y quien manda juega desde otro PC de casa.
        let mut r = Record::new("Isla".into(), "minecraft", "paper", "26.3");
        r.owner.player = Some("Steve".into());
        let (mut ranks, home) = (Ranks::default(), at(Who::Unknown, "Steve"));
        assert!(r.orders(&ranks, std::slice::from_ref(&home), false, Some(&names(&["Steve"]))).is_empty());
        // El que dio bonfire a quien juega en este PC, sí.
        let given = r.orders(&ranks, &[at(Who::Owner, "Steve")], false, Some(&[]));
        assert_eq!(given, BTreeMap::from([("Steve".to_string(), true)]));
        ranks.ask("Steve", true);
        let taken = r.orders(&ranks, &[home], false, Some(&names(&["Steve"])));
        assert_eq!(taken, BTreeMap::from([("Steve".to_string(), false)]));
    }

    /// Pasa más tiempo del que tarda el juego en hacer algo.
    fn later(ranks: &mut Ranks) {
        ranks.asked.values_mut().for_each(|a| a.at = a.at.checked_sub(2 * LAG).unwrap_or(a.at));
    }

    #[test]
    fn no_pide_lo_mismo_sin_parar() {
        let mut r = Record::new("Isla".into(), "minecraft", "paper", "26.3");
        r.owner.player = Some("Nadie".into());
        let mut ranks = Ranks::default();
        let mut asked = 0;
        for _ in 0..20 {
            for (player, grant) in r.orders(&ranks, &[], true, Some(&[])) {
                ranks.ask(&player, grant);
                asked += 1;
            }
            // Pasó el tiempo y el juego no lo hizo.
            later(&mut ranks);
        }
        assert_eq!(asked, TRIES);
        assert!(!r.owner.granted);
    }

    /// Todo lo que puede pasar, en cualquier orden y con el juego atendiendo las
    /// órdenes cuando puede: al final manda quien tiene que mandar, y nadie más.
    #[test]
    fn pase_lo_que_pase_manda_quien_tiene_que_mandar() {
        let mut seed = 7u64;
        let mut dice = move |sides: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % sides
        };
        for round in 0..4000 {
            let checked = round % 2 == 0;
            let mut r = Record::new("Isla".into(), "minecraft", "paper", "26.3");
            for friend in ["Luis", "Ana"] {
                r.friends.insert(friend.into(), Access::default());
            }
            let (mut ranks, mut file) = (Ranks::default(), Vec::<String>::new());
            let mut queue = VecDeque::<(String, bool)>::new();
            let mut players: Vec<Player> = vec![];
            // Lo que se eligió en la ventana: nada más lo puede cambiar.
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
                    // Pasa el tiempo, y el juego ya hizo todo lo que se le pidió.
                    6 => {
                        for (player, grant) in queue.drain(..) {
                            file.retain(|name| *name != player);
                            file.extend(grant.then_some(player));
                        }
                        later(&mut ranks);
                    }
                    // Se cierra de golpe, con órdenes por el camino, y se enciende otra vez.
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
                // Alguien puede entrar antes de que se repartan los permisos.
                if step < 36 && act != 7 && dice(4) == 0 {
                    continue;
                }
                // En los últimos pasos el juego ya va al día.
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
            // Y ya no queda nada que pedir.
            later(&mut ranks);
            assert!(r.orders(&ranks, &players, checked, Some(&file)).is_empty(), "ronda {round}");
            assert!(!checked || r.accesses().all(|a| a.player.is_none() || a.operator == a.granted), "ronda {round}: {r:?}");
        }
    }

    #[test]
    fn si_ya_era_operador_se_ve() {
        let mut r = Record::new("Isla".into(), "minecraft", "paper", "26.3");
        r.friends.insert("Luis".into(), Access::default());
        r.meet(&at(Who::Friend("Luis".into()), "Luis_1"), true);
        assert!(r.friends["Luis"].operator && r.friends["Luis"].granted);
    }

    #[test]
    fn llamarse_como_quien_manda_no_da_permiso() {
        let mut r = Record::new("Isla".into(), "minecraft", "paper", "26.3");
        r.owner.player = Some("Steve".into());
        for (friend, operator) in [("Luis", false), ("Ana", true)] {
            r.friends.insert(friend.into(), Access { operator, ..Access::default() });
        }
        let from = |friend: &str, name: &str| at(Who::Friend(friend.into()), name);
        assert!(r.poses(&from("Luis", "Steve")) && r.poses(&from("Luis", "steve")));
        assert!(!r.poses(&from("Luis", "Luis_1")));
        assert!(!r.poses(&from("Ana", "Steve")), "Ana ya puede hacer lo mismo");
        assert!(!r.poses(&at(Who::Owner, "Steve")));
        r.owner.operator = false;
        assert!(!r.poses(&from("Luis", "Steve")), "no hay nada que ganar");
    }
}
