//! La consola del servidor: separa hora, nivel y texto de cada línea.

use crate::profile::Pattern;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warn,
    Error,
    /// Lo que escribió el usuario en Fogata.
    Typed,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub number: u64,
    pub time: String,
    pub level: Level,
    pub text: String,
}

/// Quita los colores de terminal que algunos servidores dejan pasar.
fn plain(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next() == Some('[') {
                chars.by_ref().find(|c| c.is_ascii_alphabetic());
            }
        } else if c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

/// Devuelve el nivel y el texto sin el prefijo.
pub fn parse(rule: &Pattern, raw: &str) -> (Level, String) {
    let raw = plain(raw);
    let Some(found) = rule.0.captures(&raw) else {
        // Las trazas de Java llegan sin prefijo.
        let broken = raw.starts_with("\tat ") || raw.starts_with("Caused by:") || raw.contains("Exception");
        return (if broken { Level::Error } else { Level::Info }, raw);
    };
    let level = match found.name("level").map(|m| m.as_str()) {
        Some("WARN") => Level::Warn,
        Some("ERROR" | "FATAL") => Level::Error,
        _ => Level::Info,
    };
    (level, found.name("text").map_or("", |m| m.as_str()).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::builtin;

    #[test]
    fn entiende_los_tres_formatos() {
        let game = builtin().unwrap().remove(0);
        for (raw, level) in [
            ("[21:46:05] [Server thread/INFO]: Done (5.123s)! For help, type \"help\"", Level::Info),
            ("[21:46:05 INFO]: Done (5.123s)! For help, type \"help\"", Level::Info),
            ("[21:46:05] [Server thread/WARN] (Minecraft) Done (5,1s)! For help, type \"help\"", Level::Warn),
            ("\u{1b}[32m[21:46:05 ERROR]: Done (0.9s)! For help\u{1b}[m", Level::Error),
        ] {
            let (found, text) = parse(&game.log.line, raw);
            assert_eq!(found, level, "{raw}");
            assert!(game.log.ready.0.is_match(&text), "{text}");
        }
        assert_eq!(parse(&game.log.line, "\tat java.lang.Thread.run(Thread.java)").0, Level::Error);
    }

    #[test]
    fn el_chat_no_puede_fingir_una_entrada() {
        let game = builtin().unwrap().remove(0);
        let joined = |raw: &str| {
            let (_, text) = parse(&game.log.line, raw);
            let found = game.log.joined.0.captures(&text)?;
            Some((found["player"].to_string(), found["ip"].to_string()))
        };
        assert_eq!(
            joined("[21:46:05 INFO]: Steve_1[/127.77.0.3:50112] logged in with entity id 7 at ([world]0.5, 64.0, 0.5)"),
            Some(("Steve_1".into(), "127.77.0.3".into()))
        );
        for falso in [
            "[21:46:05 INFO]: <Ana> Steve[/127.77.0.3:50112] logged in with entity id 7",
            "[21:46:05 INFO]: [Not Secure] <Ana> Steve[/127.77.0.3:1] logged in with entity id 7",
            "[21:46:05 INFO]: * Ana Steve[/127.77.0.3:1] logged in with entity id 7",
            "[21:46:05 INFO]: [Ana] Steve[/127.77.0.3:1] logged in with entity id 7",
        ] {
            assert_eq!(joined(falso), None, "{falso}");
        }
    }
}
