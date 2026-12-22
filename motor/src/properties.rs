//! Lee y cambia archivos `.properties` de Java sin tocar lo que no conoce.

use crate::server::usual_world;
use std::collections::BTreeMap;

/// La clave que dice en qué carpeta está el mundo.
pub(crate) const WORLD: &str = "level-name";

/// En qué carpeta está el mundo. Si no lo dice, en la de siempre; y si se sale de
/// la del servidor, no se le hace caso.
pub(crate) fn world(lines: &[(String, String)]) -> Option<String> {
    let Some((_, name)) = lines.iter().find(|(key, _)| key == WORLD) else { return Some(usual_world()) };
    crate::files::inside(name.trim()).map(|_| name.trim().to_string())
}

/// Cambia o añade las claves de `changes` y deja el resto igual, comentarios
/// incluidos.
pub fn edit(text: &str, changes: &BTreeMap<String, String>) -> String {
    let mut pending = changes.clone();
    let mut out = String::new();
    for line in text.lines() {
        match key_of(line).and_then(|k| pending.remove_entry(k)) {
            Some((key, value)) => out.push_str(&format!("{key}={}", escape(&value))),
            None => out.push_str(line),
        }
        out.push('\n');
    }
    for (key, value) in pending {
        out.push_str(&format!("{key}={}\n", escape(&value)));
    }
    out
}

fn key_of(line: &str) -> Option<&str> {
    let line = line.trim_start();
    if line.starts_with(['#', '!']) {
        return None;
    }
    let end = line.find(['=', ':'])?;
    Some(line[..end].trim_end())
}

/// Las claves del archivo con su valor, en el orden en que están.
pub fn read(text: &str) -> Vec<(String, String)> {
    let line = |line: &str| {
        let key = key_of(line)?;
        let line = line.trim_start();
        let value = line[line.find(['=', ':'])? + 1..].trim_start();
        Some((key.to_string(), unescape(value)))
    };
    text.lines().filter_map(line).collect()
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
            c if c.is_ascii() => out.push(c),
            c => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{unit:04X}"));
                }
            }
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
            let saved = edit("", &BTreeMap::from([("x".into(), hard.into())]));
            assert_eq!(read(&saved), [("x".to_string(), hard.to_string())], "{saved}");
        }
    }
}
