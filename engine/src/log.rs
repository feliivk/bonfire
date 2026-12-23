//! The server console: separates time, level and text in each line.

use crate::profile::Pattern;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warn,
    Error,
    /// What the user typed in bonfire.
    Typed,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub number: u64,
    pub time: String,
    pub level: Level,
    pub text: String,
}

/// Removes the terminal colors some servers let through.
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

/// A line already understood, without the time or level in front.
pub struct Heard {
    pub level: Level,
    pub text: String,
    /// Continues the previous one: a Java error takes up many lines.
    pub more: bool,
}

impl Heard {
    /// The game reports something it did. A warning does not count: it may start with the name
    /// someone gave their horse, which is whatever they like.
    pub fn told(&self) -> bool {
        !self.more && self.level == Level::Info
    }
}

pub fn parse(rule: &Pattern, raw: &str) -> Heard {
    let raw = plain(raw);
    let found = rule.0.captures(&raw);
    let text = found.as_ref().map_or(raw.as_str(), |f| f.name("text").map_or("", |m| m.as_str())).to_string();
    let Some(found) = found.filter(|f| f.name("trace").is_none()) else {
        // Java stack traces arrive without a prefix.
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

/// Some mod writes without ending the line, and the next one sticks to it. Returns where they
/// separate.
pub fn seam(rule: &Pattern, raw: &str) -> Option<usize> {
    if rule.0.is_match(raw) || !raw.contains("] [") {
        return None;
    }
    raw.match_indices('[').map(|(at, _)| at).find(|at| *at > 0 && rule.0.is_match(&raw[*at..]))
}

/// What an error says, without what Java puts around it. `None` if it is only a line of where the
/// program was.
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
    fn understands_the_three_formats() {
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
    fn a_name_does_not_pass_as_a_line() {
        let rule = &builtin().unwrap().remove(0).log.line;
        for name in ["[00:00:00 A]:", "[00:00:00] [/Z]:", "[00:00:00 INF]:"] {
            let heard = parse(rule, &format!("{name} Stopping server"));
            assert!(!heard.told(), "{name}");
        }
        assert!(parse(rule, "[00:00:00 INFO]: Stopping server").told());
    }

    #[test]
    fn splits_two_lines_that_arrive_together() {
        // This is how it really went: the mod table does not end with a line break.
        let rule = &builtin().unwrap().remove(0).log.line;
        let table = "\t\tinteraction-v0-0.6.2.jar |0.6.2 |Manifest: NOSIGNATURE";
        let line = "[05:28:24] [main/ERROR] [minecraft/Main]: Failed";
        assert_eq!(seam(rule, &format!("{table}{line}")), Some(table.len()));
        assert_eq!(seam(rule, line), None);
        assert_eq!(seam(rule, table), None);
    }

    #[test]
    fn keeps_what_an_error_says() {
        let why = "java.lang.module.FindException: Module org.lwjgl not found";
        assert_eq!(gist(&format!("Exception in thread \"main\" {why}")), Some(why));
        assert_eq!(gist(&format!("Caused by: {why}")), Some(why));
        assert_eq!(gist("Failed to start the minecraft server"), Some("Failed to start the minecraft server"));
        for line in ["\tat cpw.mods.X.main(X.java:141)", "\t... 43 more", "Exception in thread \"main\" "] {
            assert_eq!(gist(line), None, "{line}");
        }
    }

    #[test]
    fn understands_what_an_order_answers() {
        let game = builtin().unwrap().remove(0);
        let (saved, unknown) = (&game.backup.saved, &game.allowlist.as_ref().unwrap().unknown);
        let says = |rule: &Pattern, raw: &str| {
            let heard = parse(&game.log.line, raw);
            heard.told() && rule.0.is_match(&heard.text)
        };
        // As it was up to 26.2, and as it is since 26.3.
        for who in ["", "System chat: "] {
            assert!(says(saved, &format!("[21:46:05] [Server thread/INFO]: {who}Saved the game")), "{who}");
            assert!(says(unknown, &format!("[21:46:05 INFO]: {who}That player does not exist")), "{who}");
        }
        for chat in ["<Ana> ", "<Ana> System chat: ", "[Not Secure] <Ana> ", "* Ana ", "System chat: [Ana] ", "System chat: Ana "]
        {
            assert!(!says(saved, &format!("[21:46:05 INFO]: {chat}Saved the game")), "{chat}");
        }
    }

    #[test]
    fn knows_whom_the_allowlist_leaves_out() {
        let game = builtin().unwrap().remove(0);
        let rules = game.allowlist.as_ref().unwrap();
        let refused = |raw: &str| {
            let text = parse(&game.log.line, raw).text;
            assert!(!game.log.left.0.is_match(&text), "never got to join: {text}");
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
        for other in [
            "[21:46:05 INFO]: <Ana> Disconnecting Steve_1 (/127.77.0.3:50112): You are not whitelisted on this server!",
            "[21:46:05 INFO]: Disconnecting Steve_1 (/127.77.0.3:50112): Server is full",
            "[21:46:05 INFO]: Disconnecting @a (/127.77.0.3:50112): You are not whitelisted on this server!",
        ] {
            assert_eq!(refused(other), None, "{other}");
        }
    }

    #[test]
    fn chat_cannot_fake_a_join() {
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
            // This is how Java wrote them up to 13.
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
        // With addresses off it is known who joined, but not from where.
        for hidden in ["IP hidden", "<ip address withheld>", "local"] {
            let raw = format!("[21:46:05 INFO]: Steve_1[{hidden}] logged in with entity id 7 at ([world]0.5, 64.0, 0.5)");
            assert_eq!(joined(&raw), Some(("Steve_1".into(), None, None)), "{raw}");
        }
        for falso in [
            // A named horse: when it moves oddly, the warning starts with it.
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
