//! La consola del servidor: separa hora, nivel y texto de cada línea.

use crate::profile::Pattern;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warn,
    Error,
    /// Lo que escribió el usuario en bonfire.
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

/// Una línea ya entendida, sin la hora ni el nivel delante.
pub struct Heard {
    pub level: Level,
    pub text: String,
    /// Sigue a la anterior: un error de Java ocupa muchas líneas.
    pub more: bool,
}

pub fn parse(rule: &Pattern, raw: &str) -> Heard {
    let raw = plain(raw);
    let Some(found) = rule.0.captures(&raw) else {
        // Las trazas de Java llegan sin prefijo.
        let broken = raw.starts_with("\tat ") || raw.starts_with("Caused by:") || raw.contains("Exception");
        return Heard { level: if broken { Level::Error } else { Level::Info }, text: raw, more: true };
    };
    let level = match found.name("level").map(|m| m.as_str()) {
        Some("WARN") => Level::Warn,
        Some("ERROR" | "FATAL") => Level::Error,
        _ => Level::Info,
    };
    Heard { level, text: found.name("text").map_or("", |m| m.as_str()).to_string(), more: false }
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
            let Heard { level: found, text, more } = parse(&game.log.line, raw);
            assert_eq!((found, more), (level, false), "{raw}");
            assert!(game.log.ready.0.is_match(&text), "{text}");
        }
        let trace = parse(&game.log.line, "\tat java.lang.Thread.run(Thread.java)");
        assert!(trace.level == Level::Error && trace.more);
    }

    #[test]
    fn sabe_a_quien_deja_fuera_la_lista_blanca() {
        let game = builtin().unwrap().remove(0);
        let rules = game.allowlist.as_ref().unwrap();
        let refused = |raw: &str| {
            let text = parse(&game.log.line, raw).text;
            assert!(!game.log.left.0.is_match(&text), "no llegó a entrar: {text}");
            let found = rules.refused.0.captures(&text)?;
            Some((found["player"].to_string(), found.name("ip").map(|ip| ip.as_str().to_string())))
        };
        let steve = |ip: Option<&str>| Some(("Steve_1".to_string(), ip.map(String::from)));
        for (raw, ip) in [
            (
                "[21:46:05 INFO]: Disconnecting Steve_1 (/127.77.0.3:50112): You are not whitelisted on this server!",
                Some("127.77.0.3"),
            ),
            (
                "[21:46:05] [Server thread/INFO]: Disconnecting Steve_1 (/[::1]:50112): You are not white-listed on this server!",
                Some("[::1]"),
            ),
            (
                "[21:46:05] [Server thread/INFO]: Disconnecting Steve_1 (IP hidden): You are not white-listed on this server!",
                None,
            ),
            (
                "[22Dec2026 04:20:11.123] [Server thread/INFO] [net.minecraft.server.network.ServerLoginPacketListenerImpl/]: Disconnecting \
                 com.mojang.authlib.GameProfile@5c7bfdc1[id=0a-1b,name=Steve_1,properties={textures=[com.mojang.authlib.properties.Property@1a2b]},\
                 legacy=false] (/127.77.0.3:50112): You are not white-listed on this server!",
                Some("127.77.0.3"),
            ),
        ] {
            assert_eq!(refused(raw), steve(ip), "{raw}");
        }
        for otra in [
            "[21:46:05 INFO]: <Ana> Disconnecting Steve_1 (/127.77.0.3:50112): You are not whitelisted on this server!",
            "[21:46:05 INFO]: Disconnecting Steve_1 (/127.77.0.3:50112): Server is full",
            "[21:46:05 INFO]: Disconnecting @a (/127.77.0.3:50112): You are not whitelisted on this server!",
        ] {
            assert_eq!(refused(otra), None, "{otra}");
        }
    }

    #[test]
    fn el_chat_no_puede_fingir_una_entrada() {
        let game = builtin().unwrap().remove(0);
        let joined = |raw: &str| {
            let text = parse(&game.log.line, raw).text;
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
