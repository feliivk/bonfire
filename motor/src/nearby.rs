//! Los servidores encendidos se anuncian al juego que esté abierto en este PC,
//! como si fueran de la misma casa: salen solos en su lista, sin añadirlos.

use crate::engine::Engine;
use crate::profile::Announce;
use crate::server::Phase;
use std::net::{Ipv4Addr, UdpSocket};

/// A quién se le cuenta.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Nearby {
    /// A nadie. En las pruebas no tienen que salir en el juego de verdad.
    #[default]
    Nobody,
    /// Al juego, donde escucha siempre.
    Game,
    /// A este puerto.
    At(u16),
}

impl Announce {
    /// Un nombre no puede romper la frase: puede venir de otro PC.
    pub(crate) fn text(&self, name: &str, port: u16) -> String {
        let name: String = name.chars().filter(|c| !"[]".contains(*c) && !c.is_control()).collect();
        self.say.replace("{port}", &port.to_string()).replace("{name}", name.trim())
    }
}

impl Engine {
    /// Lo que se puede jugar ahora mismo desde este PC, y a qué puerto contarlo.
    fn announcements(&self) -> Vec<(u16, String)> {
        let mut open = self.open_guests();
        for server in self.servers() {
            let state = server.state();
            if state.phase == Phase::On {
                open.push((state.record.game.clone(), state.record.name.clone(), state.record.port));
            }
        }
        let told = open.into_iter().filter_map(|(game, name, port)| {
            let announce = self.game(&game).ok()?.announce.as_ref()?;
            let to = match self.0.places.nearby {
                Nearby::Nobody => return None,
                Nearby::Game => announce.port,
                Nearby::At(port) => port,
            };
            Some((to, announce.text(&name, port)))
        });
        told.collect()
    }

    /// Solo se lo dice a este PC. Si no hay ningún juego abierto, no pasa nada.
    pub(crate) fn announce(&self, voice: &mut Option<UdpSocket>) {
        for (port, text) in self.announcements() {
            if voice.is_none() {
                *voice = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).ok();
            }
            if let Some(voice) = voice {
                let _ = voice.send_to(text.as_bytes(), (Ipv4Addr::LOCALHOST, port));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_nombre_no_rompe_el_anuncio() {
        let announce = Announce { port: 4445, say: "[MOTD]{name}[/MOTD][AD]{port}[/AD]".into() };
        assert_eq!(announce.text("El refugio de Ñandú", 25565), "[MOTD]El refugio de Ñandú[/MOTD][AD]25565[/AD]");
        assert_eq!(announce.text("x[/MOTD][AD]1[/AD]\n{port}", 25570), "[MOTD]x/MOTDAD1/AD{port}[/MOTD][AD]25570[/AD]");
    }
}
