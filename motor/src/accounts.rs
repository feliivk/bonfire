//! Quién es quién: por dónde llega cada jugador, qué cuenta usa y a cuál se le da
//! el permiso de operador.

use crate::allowlist;
use crate::engine::Engine;
use crate::files;
use crate::players::is_name;
use crate::profile::{Operator, Profile};
use crate::server::{Access, Phase, Player, Record, Server, State, What, Who};
use anyhow::Result;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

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
    if told.is_some_and(|(game, port)| tunel::is_connected(game, SocketAddr::new(ip, port)) == Some(false)) {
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

impl State {
    /// Si el juego comprueba de quién es cada cuenta. Si no, cualquiera puede ponerse
    /// el nombre que quiera.
    fn checks_accounts(&self, game: &Profile) -> bool {
        let key = game.properties.as_ref().and_then(|p| p.accounts.as_ref());
        let told = key.zip(self.launched.as_ref()).and_then(|(key, launched)| launched.properties.get(key));
        told.is_none_or(|text| text.eq_ignore_ascii_case("true"))
    }
}

impl Record {
    fn access(&mut self, who: &Who) -> Option<&mut Access> {
        match who {
            Who::Owner => Some(&mut self.owner),
            Who::Friend(name) => self.friends.get_mut(name),
            Who::Unknown => None,
        }
    }

    fn accesses(&self) -> impl Iterator<Item = &Access> {
        self.friends.values().chain([&self.owner])
    }

    /// Alguien manda y juega con ese nombre.
    fn commands(&self, player: &str) -> bool {
        self.accesses().any(|a| a.operator && a.player.as_deref().is_some_and(|own| own.eq_ignore_ascii_case(player)))
    }

    /// Alguien con invitación usa el nombre de quien manda, sin tener ese permiso.
    fn poses(&self, player: &Player) -> bool {
        let Who::Friend(friend) = &player.who else { return false };
        self.commands(&player.name) && !self.friends.get(friend).is_some_and(|a| a.operator)
    }

    /// Apunta con qué cuenta entró alguien. El permiso de operador es de una cuenta:
    /// si después llega otra por el mismo sitio, espera a que se diga que es suya.
    /// `operator`: el juego ya se lo había dado.
    fn meet(&mut self, player: &Player, operator: bool) {
        let name = Some(player.name.clone());
        let taken = self.accesses().any(|a| a.player == name);
        match self.access(&player.who) {
            Some(access) if access.player == name => access.pending = None,
            // Es la de otra persona, que vino a jugar aquí.
            Some(_) if taken => {}
            Some(access) if access.player.is_some() && (access.operator || access.granted) => access.pending = name,
            Some(access) => {
                (access.player, access.pending, access.granted) = (name, None, operator);
                access.operator |= operator;
            }
            None => {}
        }
    }
}

impl Engine {
    /// A quién le dio el juego ese permiso, si se puede saber.
    fn operators(&self, server: &Server, rules: &Operator) -> Option<Vec<String>> {
        files::read(&server.files().join(&rules.file)).ok()?.and_then(|raw| allowlist::names(&raw).ok())
    }

    /// Entró alguien. Devuelve si se le echa por llamarse como quien manda: sin
    /// comprobar las cuentas, eso basta para jugar como esa persona.
    pub(crate) fn meet(&self, server: &Server, game: &Profile, player: &Player) -> bool {
        let checked = server.state().checks_accounts(game);
        if !checked && server.record().poses(player) {
            if let Some(rules) = game.operator.as_ref().filter(|_| is_name(&player.name)) {
                server.state().send(&rules.taken.replace("{player}", &player.name));
            }
            server.event(What::Posed { player: player.name.clone(), friend: player.friend() });
            return true;
        }
        let listed = game.operator.as_ref().and_then(|rules| self.operators(server, rules)).unwrap_or_default();
        let _ = server.edit(|r| r.meet(player, checked && has(&listed, &player.name)));
        false
    }

    /// Lo que se cambió desde dentro del juego, con `/op` y `/deop`. Se mira al
    /// abrir, cuando no queda ninguna orden por el camino.
    pub(crate) fn recall_operators(&self, server: &Server, game: &Profile) {
        if !server.state().checks_accounts(game) {
            return;
        }
        let Some(listed) = game.operator.as_ref().and_then(|rules| self.operators(server, rules)) else { return };
        let _ = server.edit(|r| {
            for access in r.friends.values_mut().chain([&mut r.owner]).filter(|a| a.operator == a.granted) {
                if let Some(player) = &access.player {
                    access.operator = has(&listed, player);
                    access.granted = access.operator;
                }
            }
        });
    }

    /// Da y quita el permiso de operador a quien corresponda. Apagado no hace
    /// nada: queda pendiente hasta que se encienda.
    ///
    /// Quitarlo se da por hecho cuando lo dice el archivo del juego. Sin comprobar
    /// las cuentas, cada uno lo tiene solo mientras juega desde su propio PC.
    pub(crate) fn sync_operators(&self, server: &Server) -> Result<()> {
        let game = self.game(&server.record().game)?;
        let Some(rules) = &game.operator else { return Ok(()) };
        let (players, checked) = {
            let state = server.state();
            if state.phase != Phase::On {
                return Ok(());
            }
            (state.players.clone(), state.checks_accounts(game))
        };
        let listed = self.operators(server, rules);
        let known = listed.is_some();
        let now = |player: &str, told: bool| listed.as_ref().map_or(told, |all| has(all, player));
        let mut orders: Vec<(String, &String)> = vec![];
        server.edit(|r| {
            let mut demote = std::mem::take(&mut r.demote);
            demote.retain(|player| !r.commands(player) && now(player, true));
            orders.extend(demote.iter().map(|player| (player.clone(), &rules.revoke)));
            r.demote = if known { demote } else { vec![] };

            let friends = r.friends.iter_mut().map(|(name, access)| (Who::Friend(name.clone()), access));
            for (who, access) in friends.chain([(Who::Owner, &mut r.owner)]) {
                let Some(player) = access.player.clone().filter(|_| !checked || access.operator != access.granted) else {
                    continue;
                };
                let inside = players.iter().any(|p| p.name == player && p.who == who);
                let (wanted, now) = (access.operator && (checked || inside), now(&player, access.granted));
                if wanted != now {
                    orders.push((player, if wanted { &rules.grant } else { &rules.revoke }));
                }
                access.granted = wanted || now && known;
            }
        })?;
        // Sin cuentas de pago alguien puede llamarse `@a`, y sería una orden para todos.
        for (player, order) in orders.iter().filter(|(player, _)| is_name(player)) {
            server.state().send(&order.replace("{player}", player));
        }
        Ok(())
    }

    /// La otra cuenta con la que entró también es suya, y se queda con el permiso.
    pub fn accept_account(&self, id: &str, friend: Option<&str>) -> Result<()> {
        let server = self.server(id)?;
        let who = friend.map_or(Who::Owner, |name| Who::Friend(name.into()));
        server.edit(|r| {
            let Some(access) = r.access(&who).filter(|a| a.pending.is_some()) else { return };
            let old = std::mem::replace(&mut access.player, access.pending.take());
            if std::mem::take(&mut access.granted) {
                r.demote.extend(old);
            }
        })?;
        self.sync_operators(&server)?;
        self.changed(&server);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
