//! Lee y cambia archivos `.properties` de Java sin tocar lo que no conoce.

use crate::server::usual_world;
use std::collections::BTreeMap;

/// La clave que dice en qué carpeta está el mundo.
pub(crate) const WORLD: &str = "level-name";

/// En qué carpeta está el mundo. Si no lo dice, en la de siempre. Da el nombre como
/// está escrito cuando se sale de la del servidor.
pub(crate) fn world(lines: &[(String, String)]) -> Result<String, String> {
    told(lines, WORLD).map_or_else(|| Ok(usual_world()), folder)
}

/// La carpeta de un mundo, escrita siempre igual: `./mundos//isla/` es `mundos/isla`.
pub(crate) fn folder(name: &str) -> Result<String, String> {
    let name = name.trim();
    let parts: Vec<&str> = name.split(['/', '\\']).filter(|part| !matches!(*part, "" | ".")).collect();
    let plain = parts.join("/");
    let out = name.starts_with(['/', '\\']) || crate::files::inside(&plain).is_none();
    if out { Err(name.into()) } else { Ok(plain) }
}

/// Lo que vale una clave. Repetida, Java hace caso a la última.
pub(crate) fn told<'a>(lines: &'a [(String, String)], key: &str) -> Option<&'a str> {
    lines.iter().rev().find(|(k, _)| k == key).map(|(_, value)| value.as_str())
}

/// Hasta la 1.15, Spigot y Paper dejaban poner los mundos en otra carpeta. Después
/// esa línea no hace nada, aunque siga escrita.
pub(crate) const BUKKIT: &str = "bukkit.yml";
pub(crate) const BUKKIT_UNTIL: &str = "1.15.2";
const CONTAINER: &str = "world-container:";

/// La carpeta de los mundos, según ese archivo. `None` si es la del servidor.
pub(crate) fn container(yml: &str) -> Option<&str> {
    let told = yml.lines().find_map(|line| line.trim_start().strip_prefix(CONTAINER))?;
    let told = told.split(" #").next()?.trim().trim_matches(['"', '\'']).trim_end_matches(['/', '\\']);
    Some(told).filter(|told| !matches!(*told, "" | "."))
}

/// El mismo archivo, con los mundos en la carpeta del servidor.
pub(crate) fn contained(yml: &str) -> String {
    let line = |line: &str| match line.find(CONTAINER) {
        Some(at) if line[..at].trim().is_empty() => format!("{}{CONTAINER} .\n", &line[..at]),
        _ => format!("{line}\n"),
    };
    yml.lines().map(line).collect()
}

/// Cambia o añade las claves de `changes` y deja el resto igual, comentarios
/// incluidos. De una repetida solo queda una: valdría la última.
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
            // Los nombres con eñe se entienden igual en cualquier versión.
            Some(_) => lines.iter().for_each(|line| out.push_str(&format!("{}\n", plain(line)))),
            None => lines.iter().for_each(|line| out.push_str(&format!("{line}\n"))),
        }
    }
    pending.iter().for_each(|(key, value)| out.push_str(&line(key, value)));
    out
}

/// Las claves del archivo con su valor, en el orden en que están.
pub fn read(text: &str) -> Vec<(String, String)> {
    entries(text).into_iter().filter_map(|entry| entry.pair).collect()
}

/// Un trozo del archivo como lo entiende Java. Los comentarios no tienen clave.
struct Entry<'a> {
    lines: Vec<&'a str>,
    pair: Option<(String, String)>,
}

/// Lo que Java cuenta como espacio.
const BLANK: [char; 3] = [' ', '\t', '\u{c}'];

fn entries(text: &str) -> Vec<Entry<'_>> {
    let mut all = vec![];
    // Para Java, un `\r` suelto también termina la línea.
    let mut rest = text.lines().flat_map(|line| line.split('\r'));
    while let Some(first) = rest.next() {
        let (mut lines, mut whole) = (vec![first], first.trim_start_matches(BLANK).to_string());
        if matches!(whole.as_str(), "" | "\\") || whole.starts_with(['#', '!']) {
            all.push(Entry { lines, pair: None });
            continue;
        }
        // Con un `\` suelto al final, sigue en la de abajo.
        while whole.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1 {
            whole.pop();
            let Some(next) = rest.next() else {
                // Si no hay más, sobra: uniría esta línea con lo que se añada después.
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

/// La clave termina en el primer `=`, `:` o espacio que no lleve `\` delante.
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
    // En UTF-16, porque un emoji llega como dos códigos seguidos.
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

/// Minecraft antiguo lee Latin-1 y el nuevo UTF-8; `\uXXXX` vale en los dos.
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
    fn cambia_lo_suyo_y_respeta_el_resto() {
        let before = "#Minecraft server properties\npvp=true\nlevel-seed=\nmi-plugin:cosa = 3\n#pvp=viejo\n";
        let changes = BTreeMap::from([("pvp".into(), "false".into()), ("motd".into(), "Año \\ nuevo ⛺".into())]);
        assert_eq!(
            edit(before, &changes),
            "#Minecraft server properties\npvp=false\nlevel-seed=\nmi-plugin:cosa = 3\n#pvp=viejo\n\
             motd=A\\u00F1o \\\\ nuevo \\u26FA\n"
        );
        // Repetirlo no cambia nada más.
        let once = edit(before, &changes);
        assert_eq!(edit(&once, &changes), once);
    }

    #[test]
    fn lee_lo_que_escribe() {
        let text =
            "#comentario\nmotd=A\\u00F1o \\\\ nuevo \\u26FA\nlevel-type=minecraft\\:normal\nvacia=\n  pvp : true\nrota=\\uZZ";
        let pairs =
            [("motd", "Año \\ nuevo ⛺"), ("level-type", "minecraft:normal"), ("vacia", ""), ("pvp", "true"), ("rota", "")];
        assert_eq!(read(text), pairs.map(|(k, v)| (k.to_string(), v.to_string())));
        for hard in [" con espacio", "🔥 fuego", "a=b:c", "dos\nlineas", "C:\\ruta"] {
            for key in ["x", "con espacio", "a:b=c", "ñu", "C:\\x"] {
                let saved = edit("", &BTreeMap::from([(key.into(), hard.into())]));
                assert_eq!(read(&saved), [(key.to_string(), hard.to_string())], "{saved}");
            }
        }
    }

    /// Java admite más formas de escribirlo que las de siempre, y cualquiera que no
    /// se entendiera aquí le ganaría a lo que bonfire escribe.
    #[test]
    fn nadie_le_gana_a_lo_que_se_escribe() {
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
            ("# nota\rserver-ip=0.0.0.0\n", "# nota\nserver-ip=127.0.0.1\n"),
            // Un `\` al final del archivo se tragaría lo que va después.
            ("motd=a\\", "motd=a\nserver-ip=127.0.0.1\n"),
            ("motd=a\\\\\\\n", "motd=a\\\\\nserver-ip=127.0.0.1\n"),
            ("\\\n#server-ip=0\n", "\\\n#server-ip=0\nserver-ip=127.0.0.1\n"),
        ] {
            assert_eq!(edit(sly, &ours), clean, "{sly:?}");
            assert_eq!(told(&read(clean), "server-ip"), Some("127.0.0.1"));
            assert_eq!(edit(clean, &ours), clean, "otra vez no cambia nada");
        }
    }

    #[test]
    fn los_mundos_de_un_bukkit_viejo_pasan_a_la_carpeta_del_servidor() {
        let yml = "# world-container: no\nsettings:\n  allow-end: true\n  world-container: \"../mundos/\" # aparte\n  x: 1\n";
        assert_eq!(container(yml), Some("../mundos"));
        let ours = "# world-container: no\nsettings:\n  allow-end: true\n  world-container: .\n  x: 1\n";
        assert_eq!((contained(yml).as_str(), container(ours)), (ours, None));
        assert_eq!(container("settings:\n  allow-end: true\n"), None);
    }

    #[test]
    fn sabe_donde_esta_el_mundo() {
        let world = |text: &str| world(&read(text));
        assert_eq!(world("motd=Hola"), Ok("world".into()));
        for (told, plain) in
            [("isla perdida ", "isla perdida"), ("./mundos//isla/", "mundos/isla"), ("mundos\\\\isla", "mundos/isla")]
        {
            assert_eq!(world(&format!("level-name={told}\n")), Ok(plain.into()), "{told}");
        }
        for out in ["../fuera", "C:/otro", "/raiz", "a/../../b", ""] {
            assert_eq!(world(&format!("level-name={out}")), Err(out.into()));
        }
        // Uno que Minecraft guardó en Latin-1 no pierde sus letras.
        let old = crate::files::text(b"level-name=\xcd\xf1igo\nmotd=x\n");
        assert_eq!(world(&old), Ok("Íñigo".into()));
        assert_eq!(edit(&old, &BTreeMap::new()), "level-name=\\u00CD\\u00F1igo\nmotd=x\n");
    }
}
