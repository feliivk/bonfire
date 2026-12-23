//! Checks that every language says everything that the code says in English.
//!
//! `UPDATE=1 cargo test -p i18n` writes the files again, in the order of the code: what is
//! new comes in with an empty translation, and what nobody uses any more goes away.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{Language, catalog};

/// Where the English texts are, and the files that have each one.
struct Source {
    text: String,
    files: Vec<String>,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn found_in(folder: &str, ending: &str) -> Vec<(String, String)> {
    let mut all = vec![];
    let mut folders = vec![folder.to_string()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(root().join(&folder)).unwrap().flatten() {
            let path = format!("{folder}/{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                folders.push(path);
            } else if path.ends_with(ending) {
                all.push((path, fs::read_to_string(entry.path()).unwrap()));
            }
        }
    }
    all.sort();
    all
}

/// What is inside every `t!` and `mark!` of a file.
fn in_code(code: &str) -> Vec<String> {
    let mut found = vec![];
    for start in ["t!(", "mark!("] {
        for (at, _) in code.match_indices(start) {
            let before = code[..at].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let Some(quoted) = code[at + start.len()..].trim_start().strip_prefix('"') else { continue };
            let (mut end, mut escaped) = (0, false);
            for (i, c) in quoted.char_indices() {
                match c {
                    '"' if !escaped => {
                        end = i;
                        break;
                    }
                    _ => escaped = c == '\\' && !escaped,
                }
            }
            found.push((at, catalog::unescaped(&quoted[..end])));
        }
    }
    found.sort();
    found.into_iter().map(|(_, text)| text).collect()
}

/// The keys of a profile whose text is read by people. They are the ones that `profile.rs`
/// keeps as `Text`.
const READ: [&str; 8] = ["label", "help", "title", "summary", "one", "text", "unit", "why"];

fn in_profile(value: &toml::Value, inside: &str, found: &mut Vec<String>) {
    fn say(text: &toml::Value, found: &mut Vec<String>) {
        found.extend(text.as_str().filter(|t| !t.is_empty()).map(String::from));
    }
    match value {
        toml::Value::Array(all) if inside == "join_steps" => all.iter().for_each(|step| say(step, found)),
        toml::Value::Array(all) if inside == "options" => all.iter().for_each(|option| say(&option[1], found)),
        toml::Value::Array(all) => all.iter().for_each(|one| in_profile(one, inside, found)),
        toml::Value::Table(table) => {
            // The name of the game itself is the same in every language.
            let named = matches!(inside, "side_ports" | "kinds" | "groups" | "templates");
            let written = inside == "settings" && table.get("type").and_then(|t| t.as_str()) == Some("text");
            for (key, value) in table {
                match key.as_str() {
                    "name" if named => say(value, found),
                    "default" if written => say(value, found),
                    key if READ.contains(&key) && value.is_str() => say(value, found),
                    key => in_profile(value, key, found),
                }
            }
        }
        _ => {}
    }
}

fn sources() -> Vec<Source> {
    let mut all: Vec<Source> = vec![];
    let mut known: HashMap<String, usize> = HashMap::new();
    let mut add = |text: String, file: &str| {
        let at = *known.entry(text.clone()).or_insert_with(|| {
            all.push(Source { text, files: vec![] });
            all.len() - 1
        });
        if !all[at].files.iter().any(|f| f == file) {
            all[at].files.push(file.into());
        }
    };
    for folder in ["app/src", "engine/src", "tunnel/src"] {
        for (file, code) in found_in(folder, ".rs") {
            in_code(&code).into_iter().for_each(|text| add(text, &file));
        }
    }
    for (file, text) in found_in("engine/profiles", ".toml") {
        let mut found = vec![];
        in_profile(&toml::Value::Table(text.parse().unwrap()), "", &mut found);
        found.into_iter().for_each(|text| add(text, &file));
    }
    all
}

fn holes(text: &str) -> BTreeSet<&str> {
    text.split('{').skip(1).filter_map(|rest| rest.split_once('}')).map(|(name, _)| name).collect()
}

/// What is wrong with a translation, if anything.
fn wrong(source: &str, text: &str) -> Option<&'static str> {
    let ends = |s: &str| (s.len() - s.trim_start().len(), s.len() - s.trim_end().len());
    match () {
        () if holes(source) != holes(text) => Some("it does not have the same {holes}"),
        () if ends(source) != ends(text) => Some("it does not start or end with the same spaces"),
        () if text.contains("Bonfire") => Some("bonfire goes in lowercase, always"),
        () => None,
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t")
}

/// The file of a language with only what is used, and the notes it starts with.
fn written(file: &str, sources: &[Source], language: Language) -> String {
    let said = catalog::read(file);
    let mut out = file.split_once("\n\n").map_or(file.trim_end(), |(header, _)| header).to_string() + "\n";
    for Source { text, files } in sources {
        let translated = said.get(text.as_str()).copied().unwrap_or_default();
        // The Spanish of Spain only has what it says in its own way.
        if language == Language::Spanish && translated.is_empty() {
            continue;
        }
        let places: String = files.iter().map(|f| format!(" {f}")).collect();
        write!(out, "\n#:{places}\nmsgid \"{}\"\nmsgstr \"{}\"\n", escape(text), escape(translated)).unwrap();
    }
    out
}

#[test]
fn every_language_says_everything() {
    let sources = sources();
    assert!(sources.len() > 1000, "the texts of the code are not found");
    let mut troubles = vec![];
    for language in Language::ALL.into_iter().filter(|l| *l != Language::English) {
        let path = root().join("i18n/locales").join(format!("{}.po", language.code()));
        let mut file = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        if std::env::var_os("UPDATE").is_some() {
            file = written(&file, &sources, language);
            fs::write(&path, &file).unwrap();
        }
        let said = catalog::read(&file);
        let used: BTreeSet<&str> = sources.iter().map(|s| s.text.as_str()).collect();
        let mut tell = |text: &str, what: &str| troubles.push(format!("{}: {what}: {text:?}", language.code()));
        for Source { text, .. } in &sources {
            match said.get(text.as_str()) {
                Some(translated) => _ = wrong(text, translated).map(|what| tell(text, what)),
                None if language == Language::Spanish => {}
                None => tell(text, "it is missing"),
            }
        }
        said.keys().filter(|text| !used.contains(*text)).for_each(|text| tell(text, "nobody uses it"));
        if file != written(&file, &sources, language) {
            tell("", "it is not in the order of the code");
        }
    }
    let first: Vec<_> = troubles.iter().take(20).map(String::as_str).collect();
    assert!(
        troubles.is_empty(),
        "{} to fix. `UPDATE=1 cargo test -p i18n` puts the files in order.\n{}",
        troubles.len(),
        first.join("\n")
    );
}
