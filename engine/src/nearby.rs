//! Servers that are on announce themselves to the game open on this PC, as if they were in the same
//! home: they show up in its list on their own, without adding them.

use crate::engine::Engine;
use crate::files;
use crate::profile::{Announce, Shouts};
use crate::server::Phase;
use anyhow::Result;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::Path;

/// Who gets told.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Nearby {
    /// Nobody. In tests they must not show up in the real game.
    #[default]
    Nobody,
    /// The game, where it always listens.
    Game,
    /// This port.
    At(u16),
}

impl Announce {
    /// A name cannot break the sentence: it may come from another PC.
    pub(crate) fn text(&self, name: &str, port: u16) -> String {
        let name: String = name.chars().filter(|c| !"[]".contains(*c) && !c.is_control()).collect();
        self.say.replace("{port}", &port.to_string()).replace("{name}", name.trim())
    }
}

/// Puts a value on its line and leaves the rest the same. `None` if that line is not there.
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
    /// Only announce to the home network if it can be joined from there. Otherwise, one that does
    /// not answer shows up in the game's list before the good one.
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
    /// What can be played right now from this PC, and on which port to announce it.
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

    /// Only tells this PC. If no game is open, nothing happens.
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
    fn a_name_does_not_break_the_announcement() {
        let announce = Announce { port: 4445, say: "[MOTD]{name}[/MOTD][AD]{port}[/AD]".into() };
        assert_eq!(announce.text("The shelter of Ñandú", 25565), "[MOTD]The shelter of Ñandú[/MOTD][AD]25565[/AD]");
        assert_eq!(announce.text("x[/MOTD][AD]1[/AD]\n{port}", 25570), "[MOTD]x/MOTDAD1/AD{port}[/MOTD][AD]25570[/AD]");
    }

    #[test]
    fn forge_is_only_announced_at_home_if_it_can_be_joined() {
        let root = std::env::temp_dir().join(format!("bonfire-announce-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = crate::profile::builtin().unwrap().remove(0);
        let rules = game.kind("forge").unwrap().shouts.as_ref().unwrap();
        let read = |file: &str| std::fs::read_to_string(root.join(file)).ok();
        // There is no world yet: it is set for when there is one.
        rules.keep_to(&root, "world", false).unwrap();
        assert_eq!(read("defaultconfigs/forge-server.toml").unwrap(), "[server]\n\tadvertiseDedicatedServerToLan = false\n");
        // With one, that line is changed and nothing else.
        let mine = "[server]\r\n\t#Announce it = yes\r\n\tadvertiseDedicatedServerToLan = true\r\n\tother = 1.5\r\n";
        files::save(&root.join("map/serverconfig/forge-server.toml"), mine.as_bytes()).unwrap();
        rules.keep_to(&root, "map", true).unwrap();
        assert_eq!(read("map/serverconfig/forge-server.toml").unwrap(), mine, "it already said that");
        rules.keep_to(&root, "map", false).unwrap();
        let now = read("map/serverconfig/forge-server.toml").unwrap();
        assert_eq!(now, "[server]\n\t#Announce it = yes\n\tadvertiseDedicatedServerToLan = false\n\tother = 1.5\n");
        // What a modpack already brought without that line is not touched.
        files::save(&root.join("defaultconfigs/forge-server.toml"), b"[server]\n").unwrap();
        rules.keep_to(&root, "other", false).unwrap();
        assert_eq!(read("defaultconfigs/forge-server.toml").unwrap(), "[server]\n");
        let _ = std::fs::remove_dir_all(&root);
    }
}
