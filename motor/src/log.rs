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

impl Heard {
    /// El juego cuenta algo que hizo. Un aviso no vale: puede empezar por el nombre
    /// que alguien le puso a su caballo, que es lo que quiera.
    pub fn told(&self) -> bool {
        !self.more && self.level == Level::Info
    }
}

pub fn parse(rule: &Pattern, raw: &str) -> Heard {
    let raw = plain(raw);
    let found = rule.0.captures(&raw);
    let text = found.as_ref().map_or(raw.as_str(), |f| f.name("text").map_or("", |m| m.as_str())).to_string();
    let Some(found) = found.filter(|f| f.name("trace").is_none()) else {
        // Las trazas de Java llegan sin prefijo.
        let broken = text.starts_with("\tat ") || text.starts_with("Caused by:") || text.contains("Exception");
        return Heard { level: if broken { Level::Error } else { Level::Info }, text, more: true };
    };
    let level = match found.name("level").map(|m| m.as_str()) {
        Some("WARN") => Level::Warn,
        Some("ERROR" | "FATAL") => Level::Error,
        _ => Level::Info,
    };
    Heard { level, text, more: false }
}

/// Algún mod escribe sin terminar la línea, y la siguiente se le pega. Devuelve
/// por dónde se separan.
pub fn seam(rule: &Pattern, raw: &str) -> Option<usize> {
    if rule.0.is_match(raw) || !raw.contains("] [") {
        return None;
    }
    raw.match_indices('[').map(|(at, _)| at).find(|at| *at > 0 && rule.0.is_match(&raw[*at..]))
}

/// Lo que cuenta un error, sin lo que Java le pone alrededor. `None` si es solo
/// una línea de por dónde iba el programa.
pub fn gist(text: &str) -> Option<&str> {
    let text = text.trim();
    let text = text.strip_prefix("Exception in thread \"main\"").or(text.strip_prefix("Caused by:")).unwrap_or(text).trim();
    let steps = text.starts_with("at ") || text.starts_with("... ") || text.starts_with("Suppressed:");
    (!text.is_empty() && !steps).then_some(text)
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
    fn un_nombre_no_cabe_como_si_fuera_una_linea() {
        let rule = &builtin().unwrap().remove(0).log.line;
        for name in ["[00:00:00 A]:", "[00:00:00] [/Z]:", "[00:00:00 INF]:"] {
            let heard = parse(rule, &format!("{name} Stopping server"));
            assert!(!heard.told(), "{name}");
        }
        assert!(parse(rule, "[00:00:00 INFO]: Stopping server").told());
    }

    #[test]
    fn separa_dos_lineas_que_llegan_juntas() {
        // Así fue de verdad: la tabla de mods no termina en un salto de línea.
        let rule = &builtin().unwrap().remove(0).log.line;
        let table = "\t\tinteraction-v0-0.6.2.jar |0.6.2 |Manifest: NOSIGNATURE";
        let line = "[05:28:24] [main/ERROR] [minecraft/Main]: Failed";
        assert_eq!(seam(rule, &format!("{table}{line}")), Some(table.len()));
        assert_eq!(seam(rule, line), None);
        assert_eq!(seam(rule, table), None);
    }

    #[test]
    fn se_queda_con_lo_que_cuenta_un_error() {
        let why = "java.lang.module.FindException: Module org.lwjgl not found";
        assert_eq!(gist(&format!("Exception in thread \"main\" {why}")), Some(why));
        assert_eq!(gist(&format!("Caused by: {why}")), Some(why));
        assert_eq!(gist("Failed to start the minecraft server"), Some("Failed to start the minecraft server"));
        for line in ["\tat cpw.mods.X.main(X.java:141)", "\t... 43 more", "Exception in thread \"main\" "] {
            assert_eq!(gist(line), None, "{line}");
        }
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
            let heard = parse(&game.log.line, raw);
            let found = game.log.joined.0.captures(&heard.text).filter(|_| heard.told())?;
            let part = |name: &str| found.name(name).map(|part| part.as_str().to_string());
            Some((found["player"].to_string(), part("ip"), part("port")))
        };
        let steve = |ip: &str| Some(("Steve_1".into(), Some(ip.into()), Some("50112".into())));
        for (raw, ip) in [
            ("[21:46:05 INFO]: Steve_1[/127.77.0.3:50112] logged in with entity id 7 at ([world]0.5, 64.0, 0.5)", "127.77.0.3"),
            (
                "[21:46:05] [Server thread/INFO]: Steve_1[/[0:0:0:0:0:0:0:1]:50112] logged in with entity id 7 at (-8.5, 64.0, 1.0E7)",
                "[0:0:0:0:0:0:0:1]",
            ),
            // Así las escribía Java hasta la 13.
            (
                "[21:46:05] [Server thread/INFO]: Steve_1[/0:0:0:0:0:0:0:1:50112] logged in with entity id 7 at (-8.5, 64.0, 3.0)",
                "0:0:0:0:0:0:0:1",
            ),
            (
                "[21:46:05] [Server thread/INFO]: Steve_1[/[fe80:0:0:0:1:2:3:4%ethernet_32769]:50112] logged in with entity id 7 at (1.0, 2.0, 3.0)",
                "[fe80:0:0:0:1:2:3:4%ethernet_32769]",
            ),
        ] {
            assert_eq!(joined(raw), steve(ip), "{raw}");
        }
        // Con las direcciones apagadas se sabe quién entró, pero no por dónde.
        for hidden in ["IP hidden", "<ip address withheld>", "local"] {
            let raw = format!("[21:46:05 INFO]: Steve_1[{hidden}] logged in with entity id 7 at ([world]0.5, 64.0, 0.5)");
            assert_eq!(joined(&raw), Some(("Steve_1".into(), None, None)), "{raw}");
        }
        for falso in [
            // Un caballo con nombre: al moverse raro, el aviso empieza por él.
            "[21:46:05] [Server thread/WARN]: Ana[/127.0.0.1:1] logged in with entity id 7 at (1 (vehicle of Ana) moved wrongly! 0.31",
            "[21:46:05] [Server thread/INFO]: Ana[/127.0.0.1:1] logged in with entity id (vehicle of Ana) moved wrongly! 0.31",
            "Ana[/127.0.0.1:1] logged in with entity id 7 at (0.5, 64.0, 0.5)",
            "[21:46:05 INFO]: <Ana> Steve[/127.77.0.3:50112] logged in with entity id 7",
            "[21:46:05 INFO]: [Not Secure] <Ana> Steve[/127.77.0.3:1] logged in with entity id 7",
            "[21:46:05 INFO]: * Ana Steve[/127.77.0.3:1] logged in with entity id 7",
            "[21:46:05 INFO]: [Ana] Steve[/127.77.0.3:1] logged in with entity id 7",
        ] {
            assert_eq!(joined(falso), None, "{falso}");
        }
    }
}
