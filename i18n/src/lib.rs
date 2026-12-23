//! The languages bonfire speaks.
//!
//! Every text people read is written in English in the code, inside `t!`. The other languages are
//! in `locales/`, one PO file each, which Poedit, Weblate and any text editor can open. `cargo test
//! -p i18n` says what is missing.

mod catalog;
#[cfg(test)]
mod check;
mod system;

// `t!` writes `::i18n::tr`, and in the tests below that is this same crate.
#[cfg(test)]
extern crate self as i18n;

use std::sync::atomic::{AtomicU8, Ordering};

pub use i18n_macro::t;

/// A text that cannot be translated where it is written, such as the one of a constant. It only
/// marks it: `tr` translates it later, when it is shown.
#[macro_export]
macro_rules! mark {
    ($text:literal) => {
        $text
    };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Language {
    English,
    /// Spanish as spoken in Latin America, and the one nobody finds strange elsewhere.
    LatinSpanish,
    /// It only has what is said differently in Spain. The rest comes from the other one.
    Spanish,
    Portuguese,
    French,
    German,
    Italian,
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::English as u8);

impl Language {
    pub const ALL: [Language; 7] = [
        Language::English,
        Language::LatinSpanish,
        Language::Spanish,
        Language::Portuguese,
        Language::French,
        Language::German,
        Language::Italian,
    ];

    /// The one in use. In tests it is always English.
    pub fn current() -> Language {
        Self::ALL[CURRENT.load(Ordering::Relaxed) as usize]
    }

    pub fn speak(self) {
        CURRENT.store(self as u8, Ordering::Relaxed);
    }

    /// How it is saved, and what a browser calls it.
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en-US",
            Language::LatinSpanish => "es-419",
            Language::Spanish => "es-ES",
            Language::Portuguese => "pt-BR",
            Language::French => "fr",
            Language::German => "de",
            Language::Italian => "it",
        }
    }

    /// Its own name, for whoever does not understand the one in use.
    pub fn name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::LatinSpanish => "Español (Latinoamérica)",
            Language::Spanish => "Español (España)",
            Language::Portuguese => "Português (Brasil)",
            Language::French => "Français",
            Language::German => "Deutsch",
            Language::Italian => "Italiano",
        }
    }

    /// The closest one to what a system asks for, such as `es-MX` or `pt_PT.UTF-8`.
    pub fn read(code: &str) -> Option<Language> {
        let mut parts = code.split(['-', '_', '.', '@']);
        let (language, region) = (parts.next()?.to_ascii_lowercase(), parts.next().unwrap_or_default());
        Some(match language.as_str() {
            "en" => Language::English,
            "es" if region.eq_ignore_ascii_case("es") => Language::Spanish,
            "es" => Language::LatinSpanish,
            // Whoever has their computer in one of these reads the Spanish of Spain.
            "ca" | "gl" | "eu" | "ast" => Language::Spanish,
            "pt" => Language::Portuguese,
            "fr" => Language::French,
            "de" => Language::German,
            "it" => Language::Italian,
            _ => return None,
        })
    }

    /// The first one of those this computer prefers, or English if there is none.
    pub fn of_this_computer() -> Language {
        system::preferred().iter().find_map(|code| Self::read(code)).unwrap_or(Language::English)
    }

    /// What goes between the whole part of a number and the rest.
    pub fn decimal(self) -> &'static str {
        if self == Language::English { "." } else { "," }
    }
}

/// `source` in the language in use, or as it is if nobody has translated it.
pub fn tr(source: &str) -> &str {
    let now = Language::current();
    let found = catalog::find(now, source);
    // What Spain does not say in its own way.
    let found = if now == Language::Spanish { found.or_else(|| catalog::find(Language::LatinSpanish, source)) } else { found };
    found.unwrap_or(source)
}

/// `source` in the language in use, with each value in its place. `t!` writes this call.
pub fn fill(source: &str, values: &[(&str, String)]) -> String {
    let mut rest = tr(source);
    let mut text = String::with_capacity(rest.len() + 32);
    while let Some((before, after)) = rest.split_once('{') {
        text += before;
        let Some((name, next)) = after.split_once('}') else {
            rest = after;
            break;
        };
        if let Some((_, value)) = values.iter().find(|v| v.0 == name) {
            text += value;
        }
        rest = next;
    }
    text + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_each_value_in_its_place() {
        let name = "Marta";
        assert_eq!(t!("Off"), "Off");
        assert_eq!(t!("{name} came in"), "Marta came in");
        assert_eq!(t!("{name} has {n}, {name}", n = 1 + 1), "Marta has 2, Marta");
        // A name written by someone may have braces: it is not looked into again.
        assert_eq!(t!("{a} and {b}", a = "{b}", b = "{a}"), "{b} and {a}");
    }

    #[test]
    fn understands_what_a_system_calls_each_language() {
        for (code, language) in [
            ("es-ES", Language::Spanish),
            ("es_ES.UTF-8", Language::Spanish),
            ("ca-ES", Language::Spanish),
            ("es-MX", Language::LatinSpanish),
            ("es", Language::LatinSpanish),
            ("en-GB", Language::English),
            ("pt_PT@euro", Language::Portuguese),
            ("DE-at", Language::German),
        ] {
            assert_eq!(Language::read(code), Some(language), "{code}");
        }
        assert_eq!(Language::read("ja-JP"), None);
        assert_eq!(Language::read("C"), None);
        for one in Language::ALL {
            assert_eq!(Language::read(one.code()), Some(one));
        }
    }
}
