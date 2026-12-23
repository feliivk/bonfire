//! Reads and changes Java `.properties` files without touching what it does not know.

use crate::server::usual_world;
use std::collections::BTreeMap;

/// The key that says which folder the world is in.
pub(crate) const WORLD: &str = "level-name";

/// Which folder the world is in. If it does not say, the usual one. Gives the name as written when
/// it leaves the server's folder.
pub(crate) fn world(lines: &[(String, String)]) -> Result<String, String> {
    told(lines, WORLD).map_or_else(|| Ok(usual_world()), folder)
}

/// A world's folder, always written the same way: `./worlds//island/` is `worlds/island`.
pub(crate) fn folder(name: &str) -> Result<String, String> {
    let name = name.trim();
    let parts: Vec<&str> = name.split(['/', '\\']).filter(|part| !matches!(*part, "" | ".")).collect();
    let plain = parts.join("/");
    let out = name.starts_with(['/', '\\']) || crate::files::inside(&plain).is_none();
    if out { Err(name.into()) } else { Ok(plain) }
}

/// What a key is worth. Repeated, Java goes by the last one.
pub(crate) fn told<'a>(lines: &'a [(String, String)], key: &str) -> Option<&'a str> {
    lines.iter().rev().find(|(k, _)| k == key).map(|(_, value)| value.as_str())
}

/// Up to 1.15, Spigot and Paper allowed putting the worlds in another folder. After that the line
/// does nothing, even if still written.
pub(crate) const BUKKIT: &str = "bukkit.yml";
pub(crate) const BUKKIT_UNTIL: &str = "1.15.2";
const CONTAINER: &str = "world-container:";

/// The worlds folder, according to that file. `None` if it is the server's.
pub(crate) fn container(yml: &str) -> Option<&str> {
    let told = yml.lines().find_map(|line| line.trim_start().strip_prefix(CONTAINER))?;
    let told = told.split(" #").next()?.trim().trim_matches(['"', '\'']).trim_end_matches(['/', '\\']);
    Some(told).filter(|told| !matches!(*told, "" | "."))
}

/// The same file, with the worlds in the server folder.
pub(crate) fn contained(yml: &str) -> String {
    let line = |line: &str| match line.find(CONTAINER) {
        Some(at) if line[..at].trim().is_empty() => format!("{}{CONTAINER} .\n", &line[..at]),
        _ => format!("{line}\n"),
    };
    yml.lines().map(line).collect()
}

/// Changes or adds the keys in `changes` and leaves the rest the same, comments included. Of a
/// repeated one only one remains: the last would count.
pub fn edit(text: &str, changes: &BTreeMap<String, String>) -> String {
    let mut pending = changes.clone();
    let mut out = String::new();
    for Entry { lines, pair } in entries(text) {
        match pair {
            Some((key, _)) if changes.contains_key(&key) => {
                if let Some(value) = pending.remove(&key) {
                    out.push_str(&line(&key, &value));
                }
            }
            // Names with an eñe are understood the same in any version.
            Some(_) => lines.iter().for_each(|line| out.push_str(&format!("{}\n", plain(line)))),
            None => lines.iter().for_each(|line| out.push_str(&format!("{line}\n"))),
        }
    }
    pending.iter().for_each(|(key, value)| out.push_str(&line(key, value)));
    out
}

/// The file's keys with their values, in the order they are in.
pub fn read(text: &str) -> Vec<(String, String)> {
    entries(text).into_iter().filter_map(|entry| entry.pair).collect()
}

/// A piece of the file as Java understands it. Comments have no key.
struct Entry<'a> {
    lines: Vec<&'a str>,
    pair: Option<(String, String)>,
}

/// What Java counts as a space.
const BLANK: [char; 3] = [' ', '\t', '\u{c}'];

fn entries(text: &str) -> Vec<Entry<'_>> {
    let mut all = vec![];
    // To Java, a lone `\r` also ends the line.
    let mut rest = text.lines().flat_map(|line| line.split('\r'));
    while let Some(first) = rest.next() {
        let (mut lines, mut whole) = (vec![first], first.trim_start_matches(BLANK).to_string());
        if matches!(whole.as_str(), "" | "\\") || whole.starts_with(['#', '!']) {
            all.push(Entry { lines, pair: None });
            continue;
        }
        // With a stray `\` at the end, it goes on in the one below.
        while whole.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1 {
            whole.pop();
            let Some(next) = rest.next() else {
                // If there are no more, it is left over: it would join this line with whatever is
                // added later.
                let last = lines.pop().unwrap_or_default();
                lines.push(last.strip_suffix('\\').unwrap_or(last));
                break;
            };
            lines.push(next);
            whole.push_str(next.trim_start_matches(BLANK));
        }
        all.push(Entry { lines, pair: Some(split(&whole)) });
    }
    all
}

/// The key ends at the first `=`, `:` or space without a `\` before it.
fn split(line: &str) -> (String, String) {
    let mut escaped = false;
    let end = line.find(|c: char| {
        let end = !escaped && (matches!(c, '=' | ':') || BLANK.contains(&c));
        escaped = c == '\\' && !escaped;
        end
    });
    let (key, rest) = line.split_at(end.unwrap_or(line.len()));
    let rest = rest.trim_start_matches(BLANK);
    let value = rest.strip_prefix(['=', ':']).unwrap_or(rest).trim_start_matches(BLANK);
    (unescape(key), unescape(value))
}

fn line(key: &str, value: &str) -> String {
    let part = |c: char| if " :=#!".contains(c) { format!("\\{c}") } else { escape(c.encode_utf8(&mut [0; 4])) };
    format!("{}={}\n", key.chars().map(part).collect::<String>(), escape(value))
}

fn unescape(value: &str) -> String {
    // In UTF-16, because an emoji arrives as two codes in a row.
    let mut units = vec![];
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        let c = match c {
            '\\' => match chars.next() {
                Some('u') => {
                    let code: String = chars.by_ref().take(4).collect();
                    units.extend(u16::from_str_radix(&code, 16));
                    continue;
                }
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('f') => '\u{c}',
                Some(c) => c,
                None => break,
            },
            c => c,
        };
        units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    String::from_utf16_lossy(&units)
}

/// Old Minecraft reads Latin-1 and the new one UTF-8; `\uXXXX` works in both.
fn escape(value: &str) -> String {
    let mut out = String::new();
    for (i, c) in value.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            ' ' if i == 0 => out.push_str("\\ "),
            c => out.push_str(&plain(c.encode_utf8(&mut [0; 4]))),
        }
    }
    out
}

fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            c if c.is_ascii() => out.push(c),
            c => c.encode_utf16(&mut [0; 2]).iter().for_each(|unit| out.push_str(&format!("\\u{unit:04X}"))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_its_own_and_respects_the_rest() {
        let before = "#Minecraft server properties\npvp=true\nlevel-seed=\nmy-plugin:thing = 3\n#pvp=old\n";
        let changes = BTreeMap::from([("pvp".into(), "false".into()), ("motd".into(), "Año \\ new ⛺".into())]);
        assert_eq!(
            edit(before, &changes),
            "#Minecraft server properties\npvp=false\nlevel-seed=\nmy-plugin:thing = 3\n#pvp=old\n\
             motd=A\\u00F1o \\\\ new \\u26FA\n"
        );
        // Repeating it changes nothing else.
        let once = edit(before, &changes);
        assert_eq!(edit(&once, &changes), once);
    }

    #[test]
    fn reads_what_it_writes() {
        let text = "#comment\nmotd=A\\u00F1o \\\\ new \\u26FA\nlevel-type=minecraft\\:normal\nempty=\n  pvp : true\nbroken=\\uZZ";
        let pairs =
            [("motd", "Año \\ new ⛺"), ("level-type", "minecraft:normal"), ("empty", ""), ("pvp", "true"), ("broken", "")];
        assert_eq!(read(text), pairs.map(|(k, v)| (k.to_string(), v.to_string())));
        for hard in [" with space", "🔥 fire", "a=b:c", "two\nlines", "C:\\path"] {
            for key in ["x", "with space", "a:b=c", "ñu", "C:\\x"] {
                let saved = edit("", &BTreeMap::from([(key.into(), hard.into())]));
                assert_eq!(read(&saved), [(key.to_string(), hard.to_string())], "{saved}");
            }
        }
    }

    /// Java accepts more ways of writing it than the usual ones, and any not understood here would
    /// win over what bonfire writes.
    #[test]
    fn nothing_wins_over_what_is_written() {
        let ours = BTreeMap::from([("server-ip".to_string(), "127.0.0.1".to_string())]);
        for sly in [
            "server-ip=127.0.0.1\nserver-ip=0.0.0.0\n",
            "server-ip=127.0.0.1\nserver-ip 0.0.0.0\n",
            "server-ip=127.0.0.1\n  server\\-ip : 0.0.0.0\n",
            "server-ip=127.0.0.1\nserver\\u002dip=0.0.0.0\n",
            "server-ip=127.0.0.1\nserver-\\\n   ip=0.0.0.0\n",
            "server-ip=127.0.0.1\rserver-ip=0.0.0.0\n",
            "server-ip=127.0.0.1\r\nserver-\\\rip=0.0.0.0",
        ] {
            assert_eq!(told(&read(sly), "server-ip"), Some("0.0.0.0"), "{sly}");
            assert_eq!(edit(sly, &ours), "server-ip=127.0.0.1\n", "{sly}");
        }
        for (sly, clean) in [
            ("motd=a\\\nserver-ip=0\n", "motd=a\\\nserver-ip=0\nserver-ip=127.0.0.1\n"),
            ("# note\rserver-ip=0.0.0.0\n", "# note\nserver-ip=127.0.0.1\n"),
            // A `\` at the end of the file would swallow what comes after.
            ("motd=a\\", "motd=a\nserver-ip=127.0.0.1\n"),
            ("motd=a\\\\\\\n", "motd=a\\\\\nserver-ip=127.0.0.1\n"),
            ("\\\n#server-ip=0\n", "\\\n#server-ip=0\nserver-ip=127.0.0.1\n"),
        ] {
            assert_eq!(edit(sly, &ours), clean, "{sly:?}");
            assert_eq!(told(&read(clean), "server-ip"), Some("127.0.0.1"));
            assert_eq!(edit(clean, &ours), clean, "once more changes nothing");
        }
    }

    #[test]
    fn old_bukkit_worlds_move_to_the_server_folder() {
        let yml = "# world-container: no\nsettings:\n  allow-end: true\n  world-container: \"../worlds/\" # aside\n  x: 1\n";
        assert_eq!(container(yml), Some("../worlds"));
        let ours = "# world-container: no\nsettings:\n  allow-end: true\n  world-container: .\n  x: 1\n";
        assert_eq!((contained(yml).as_str(), container(ours)), (ours, None));
        assert_eq!(container("settings:\n  allow-end: true\n"), None);
    }

    #[test]
    fn knows_where_the_world_is() {
        let world = |text: &str| world(&read(text));
        assert_eq!(world("motd=Hello"), Ok("world".into()));
        for (told, plain) in
            [("lost island ", "lost island"), ("./worlds//island/", "worlds/island"), ("worlds\\\\island", "worlds/island")]
        {
            assert_eq!(world(&format!("level-name={told}\n")), Ok(plain.into()), "{told}");
        }
        for out in ["../outside", "C:/other", "/raiz", "a/../../b", ""] {
            assert_eq!(world(&format!("level-name={out}")), Err(out.into()));
        }
        // One that Minecraft saved in Latin-1 does not lose its letters.
        let old = crate::files::text(b"level-name=\xcd\xf1igo\nmotd=x\n");
        assert_eq!(world(&old), Ok("Íñigo".into()));
        assert_eq!(edit(&old, &BTreeMap::new()), "level-name=\\u00CD\\u00F1igo\nmotd=x\n");
    }
}
