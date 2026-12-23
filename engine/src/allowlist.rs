//! The game's own list of who can join, on top of the invitation.

use crate::accounts::suits;
use crate::engine::Engine;
use crate::files;
use crate::players::is_name;
use crate::server::Phase;
use crate::text::once;
use anyhow::{Context, Result, bail, ensure};
use i18n::t;
use serde_json::Value as Json;
use std::time::{Duration, Instant};
use tokio::time::sleep;

/// How long to wait for the game, which looks the account up online.
const ANSWER: Duration = Duration::from_secs(8);

/// Those in a game file: the one of who can join or the one of the banned. Accounts that do not
/// count under the current way of checking them are left out: the game ignores them, and does not
/// remove them either.
pub(crate) fn names(raw: &[u8], checked: bool) -> Result<Vec<String>> {
    let list: Vec<Json> = serde_json::from_slice(raw)?;
    let list = list.iter().filter(|one| suits(one, checked));
    let mut names: Vec<String> = list.filter_map(|one| one["name"].as_str().map(String::from)).collect();
    // Someone who switches accounts can appear twice with the same name.
    once(&mut names, |name| name);
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

impl Engine {
    /// Who is on the list.
    pub fn allowed(&self, id: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let Some(rules) = &self.game(&server.record().game)?.allowlist else { return Ok(vec![]) };
        let checked = self.checks_accounts(&server);
        files::read(&server.files().join(&rules.file))?.map_or(Ok(vec![]), |raw| names(&raw, checked))
    }

    /// Puts someone on the list, or takes them off. The game does it, since it is the one that
    /// knows which account it is, so it has to be on.
    pub async fn admit(&self, id: &str, player: &str, inside: bool) -> Result<()> {
        let player = player.trim();
        ensure!(is_name(player), t!("Type their Minecraft name: letters, numbers and underscores, with no accents."));
        let server = self.server(id)?;
        let rules = self.game(&server.record().game)?.allowlist.as_ref().context(t!("This game has no allowlist."))?;
        ensure!(server.state().phase == Phase::On, t!("Turn on the server to change the list."));
        let before = server.state().count;
        self.command(id, &if inside { &rules.add } else { &rules.remove }.replace("{player}", player))?;
        let end = Instant::now() + ANSWER;
        while Instant::now() < end {
            // While the game is writing the file it may not parse.
            if self.allowed(id).is_ok_and(|all| all.iter().any(|n| n.eq_ignore_ascii_case(player)) == inside) {
                self.turn_away(id, player)?;
                return Ok(());
            }
            let unknown = |state: &crate::server::State| {
                state.lines.iter().rev().take_while(|l| l.number > before).any(|l| rules.unknown.0.is_match(&l.text))
            };
            ensure!(!unknown(&server.state()), t!("Minecraft didn't find “{player}”. Check how the name is spelled."));
            sleep(Duration::from_millis(50)).await;
        }
        bail!(t!("The server didn't answer. Look in Console to see what happened."))
    }

    /// Forgets that someone was left out.
    pub fn turn_away(&self, id: &str, player: &str) -> Result<()> {
        self.server(id)?.state().refused.retain(|p| !p.name.eq_ignore_ascii_case(player));
        self.touch();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_names_and_accepts_no_commands() {
        let raw = br#"[{"uuid":"1","name":"steve_1"},{"uuid":"2","name":"Ana"},{"uuid":"3"}]"#;
        assert_eq!(names(raw, true).unwrap(), ["Ana", "steve_1"]);
        let twice = br#"[{"uuid":"1","name":"Ana"},{"uuid":"2","name":"Eva"},{"uuid":"3","name":"ana"}]"#;
        assert_eq!(names(twice, true).unwrap(), ["Ana", "Eva"]);
        assert!(names(b"[{\"uuid\":", true).is_err());
        let both = br#"[{"uuid":"069a79f4-44e9-4726-a5be-fca90e38aaf5","name":"Ana"},
            {"uuid":"5627dd98-e6be-3c21-b8a8-e92344183641","name":"Eva"}]"#;
        assert_eq!((names(both, true).unwrap(), names(both, false).unwrap()), (vec!["Ana".into()], vec!["Eva".into()]));
        assert!(is_name("Steve_1") && is_name(".Phone"));
        for bad in ["", "@a", "Ana Eva", "a\nstop", "\"x\"", &"a".repeat(33)] {
            assert!(!is_name(bad), "{bad}");
        }
    }
}
