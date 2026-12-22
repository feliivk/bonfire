//! Los servidores encendidos se anuncian al juego que esté abierto en este PC,
//! como si fueran de la misma casa: salen solos en su lista, sin añadirlos.

use crate::engine::Engine;
use crate::files;
use crate::profile::{Announce, Shouts};
use crate::server::Phase;
use anyhow::Result;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::Path;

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

/// Pone un valor en su línea y deja el resto igual. `None` si esa línea no está.
fn set(text: &str, key: &str, value: &str) -> Option<String> {
    let mut found = false;
    let line = |line: &str| match line.split_once('=') {
        Some((name, _)) if name.trim() == key => {
            found = true;
            format!("{name}= {value}\n")
        }
        _ => format!("{line}\n"),
    };
    let text: String = text.lines().map(line).collect();
    found.then_some(text)
}

impl Shouts {
    /// Que solo se anuncie a la casa si desde ella se puede entrar. Si no, en la
    /// lista del juego sale antes que el bueno uno que no contesta.
    pub(crate) fn keep_to(&self, root: &Path, world: &str, lan: bool) -> Result<()> {
        let (value, mut told) = (lan.to_string(), false);
        let paths: Vec<_> = self.files.iter().map(|f| root.join(f.replace("{world}", world))).collect();
        for path in &paths {
            let Some(raw) = files::read(path)? else { continue };
            let before = String::from_utf8_lossy(&raw);
            let Some(after) = set(&before, &self.key, &value) else { continue };
            told = true;
            if before.lines().ne(after.lines()) {
                files::save(path, after.as_bytes())?;
            }
        }
        match (paths.last(), &self.new) {
            (Some(path), Some(new)) if !told && !path.exists() => files::save(path, new.replace("{value}", &value).as_bytes()),
            _ => Ok(()),
        }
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

    #[test]
    fn forge_solo_se_anuncia_en_casa_si_se_puede_entrar() {
        let root = std::env::temp_dir().join(format!("bonfire-anuncio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = crate::profile::builtin().unwrap().remove(0);
        let rules = game.kind("forge").unwrap().shouts.as_ref().unwrap();
        let read = |file: &str| std::fs::read_to_string(root.join(file)).ok();
        // Todavía no hay mundo: queda dicho para cuando lo haya.
        rules.keep_to(&root, "world", false).unwrap();
        assert_eq!(read("defaultconfigs/forge-server.toml").unwrap(), "[server]\n\tadvertiseDedicatedServerToLan = false\n");
        // Con uno, se cambia esa línea y nada más.
        let mine = "[server]\r\n\t#Anunciarlo = sí\r\n\tadvertiseDedicatedServerToLan = true\r\n\totra = 1.5\r\n";
        files::save(&root.join("mapa/serverconfig/forge-server.toml"), mine.as_bytes()).unwrap();
        rules.keep_to(&root, "mapa", true).unwrap();
        assert_eq!(read("mapa/serverconfig/forge-server.toml").unwrap(), mine, "ya decía eso");
        rules.keep_to(&root, "mapa", false).unwrap();
        let now = read("mapa/serverconfig/forge-server.toml").unwrap();
        assert_eq!(now, "[server]\n\t#Anunciarlo = sí\n\tadvertiseDedicatedServerToLan = false\n\totra = 1.5\n");
        // Lo que ya traía un modpack sin esa línea no se toca.
        files::save(&root.join("defaultconfigs/forge-server.toml"), b"[server]\n").unwrap();
        rules.keep_to(&root, "otro", false).unwrap();
        assert_eq!(read("defaultconfigs/forge-server.toml").unwrap(), "[server]\n");
        let _ = std::fs::remove_dir_all(&root);
    }
}
