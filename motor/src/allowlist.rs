//! La lista del propio juego con quién puede entrar, además de la invitación.

use crate::engine::Engine;
use crate::files;
use crate::server::Phase;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value as Json;
use std::time::{Duration, Instant};
use tokio::time::sleep;

/// Lo que se espera al juego, que busca la cuenta en internet.
const ANSWER: Duration = Duration::from_secs(8);

/// Lo que puede llevar un nombre. El punto es de quien entra desde un móvil o
/// una consola. Va dentro de una orden: nada de espacios, `@` ni comillas.
fn is_name(text: &str) -> bool {
    (1..=32).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.".contains(&b))
}

fn names(raw: &[u8]) -> Result<Vec<String>> {
    let list: Vec<Json> = serde_json::from_slice(raw)?;
    let mut names: Vec<String> = list.iter().filter_map(|one| one["name"].as_str().map(String::from)).collect();
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

impl Engine {
    /// Quién está en la lista.
    pub fn allowed(&self, id: &str) -> Result<Vec<String>> {
        let server = self.server(id)?;
        let Some(rules) = &self.game(&server.record().game)?.allowlist else { return Ok(vec![]) };
        files::read(&server.files().join(&rules.file))?.map_or(Ok(vec![]), |raw| names(&raw))
    }

    /// Mete a alguien en la lista, o lo saca. Lo hace el juego, que es quien
    /// sabe qué cuenta es, así que tiene que estar encendido.
    pub async fn admit(&self, id: &str, player: &str, inside: bool) -> Result<()> {
        let player = player.trim();
        ensure!(is_name(player), "Escribe su nombre de Minecraft: letras sin acento, números y guion bajo.");
        let server = self.server(id)?;
        let rules = self.game(&server.record().game)?.allowlist.as_ref().context("Este juego no tiene lista blanca.")?;
        ensure!(server.state().phase == Phase::On, "Enciende el servidor para cambiar la lista.");
        let before = server.state().count;
        self.command(id, &if inside { &rules.add } else { &rules.remove }.replace("{player}", player))?;
        let end = Instant::now() + ANSWER;
        while Instant::now() < end {
            // Mientras el juego escribe el archivo puede no entenderse.
            if self.allowed(id).is_ok_and(|all| all.iter().any(|n| n.eq_ignore_ascii_case(player)) == inside) {
                self.turn_away(id, player)?;
                return Ok(());
            }
            let unknown = |state: &crate::server::State| {
                state.lines.iter().rev().take_while(|l| l.number > before).any(|l| rules.unknown.0.is_match(&l.text))
            };
            ensure!(!unknown(&server.state()), "Minecraft no encontró a «{player}». Revisa cómo se escribe su nombre.");
            sleep(Duration::from_millis(50)).await;
        }
        bail!("El servidor no contestó. Mira en Consola qué pasó.")
    }

    /// Olvida que alguien se quedó fuera.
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
    fn lee_los_nombres_y_no_acepta_ordenes() {
        let raw = br#"[{"uuid":"1","name":"steve_1"},{"uuid":"2","name":"Ana"},{"uuid":"3"}]"#;
        assert_eq!(names(raw).unwrap(), ["Ana", "steve_1"]);
        assert!(names(b"[{\"uuid\":").is_err());
        assert!(is_name("Steve_1") && is_name(".Movil"));
        for bad in ["", "@a", "Ana Eva", "a\nstop", "\"x\"", &"a".repeat(33)] {
            assert!(!is_name(bad), "{bad}");
        }
    }
}
