//! The translations, which travel inside the program as PO files.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::Language;

const FILES: [&str; Language::ALL.len()] = [
    "",
    include_str!("../locales/es-419.po"),
    include_str!("../locales/es-ES.po"),
    include_str!("../locales/pt-BR.po"),
    include_str!("../locales/fr.po"),
    include_str!("../locales/de.po"),
    include_str!("../locales/it.po"),
];

pub type Catalog = HashMap<&'static str, &'static str>;

pub fn find(language: Language, source: &str) -> Option<&'static str> {
    // Each one is read the first time it is needed, and stays until the program closes.
    static READ: [OnceLock<Catalog>; Language::ALL.len()] = [const { OnceLock::new() }; Language::ALL.len()];
    let at = language as usize;
    READ[at].get_or_init(|| read(FILES[at])).get(source).copied()
}

/// The part of a PO file that matters here: pairs of `msgid` and `msgstr`, each with its text in
/// one line or in several.
pub fn read(file: &str) -> Catalog {
    let mut found = Catalog::new();
    let (mut source, mut text, mut on_text) = (String::new(), String::new(), false);
    // The last pair has no `msgid` after it to say that it is finished.
    for line in file.lines().map(str::trim).chain(["msgid \"\""]) {
        let quoted = if let Some(rest) = line.strip_prefix("msgid ") {
            if !source.is_empty() && !text.is_empty() {
                found.insert(source.clone().leak(), text.clone().leak());
            }
            source.clear();
            text.clear();
            on_text = false;
            rest
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            on_text = true;
            rest
        } else {
            line
        };
        if let Some(inside) = quoted.strip_prefix('"').and_then(|q| q.strip_suffix('"')) {
            unescape(inside, if on_text { &mut text } else { &mut source });
        }
    }
    found
}

fn unescape(quoted: &str, into: &mut String) {
    let mut letters = quoted.chars();
    while let Some(c) = letters.next() {
        into.push(match c {
            '\\' => match letters.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some(other) => other,
                None => return,
            },
            _ => c,
        });
    }
}

/// A text as it is written in the code, or in one line of a PO file.
#[cfg(test)]
pub fn unescaped(quoted: &str) -> String {
    let mut text = String::new();
    unescape(quoted, &mut text);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_po_file() {
        let file = "# A note\nmsgid \"\"\nmsgstr \"\"\n\"Language: es\\n\"\n\n#: app/src/home.rs\nmsgid \"Off\"\nmsgstr \"Apagado\"\n\nmsgid \"\"\n\"One \"\n\"\\\"two\\\"\\n\"\nmsgstr \"\"\n\"Uno \"\n\"«dos»\\n\"\n\nmsgid \"Later\"\nmsgstr \"\"\n";
        let found = read(file);
        assert_eq!(found.get("Off"), Some(&"Apagado"));
        assert_eq!(found.get("One \"two\"\n"), Some(&"Uno «dos»\n"));
        // Without a translation yet: the English one is used.
        assert_eq!(found.len(), 2);
    }
}
