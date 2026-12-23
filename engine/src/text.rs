//! Mod pages come in Markdown or HTML, sometimes mixed. Only the text is taken from them: nothing
//! from outside is rendered as it arrives.

use std::collections::HashSet;

/// A piece of a page, already cleaned.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Title(String),
    Text(String),
    Item(String),
}

impl Block {
    fn text(&self) -> &str {
        let (Block::Title(t) | Block::Text(t) | Block::Item(t)) = self;
        t
    }
}

/// More than this is no longer a summary: the page is there for the rest.
const LETTERS: usize = 2600;

pub fn blocks(raw: &str) -> Vec<Block> {
    let raw: String = raw.chars().take(60_000).filter(|c| *c != '\r').collect();
    let mut out: Vec<Block> = vec![];
    let mut paragraph = String::new();
    let mut fenced = false;
    let flat = flatten(&raw);
    for line in flat.lines().chain([""]) {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let heading = line.trim_start_matches('#');
        let level = line.len() - heading.len();
        // A title can also be written by underlining the line above.
        let underline = line.len() >= 3 && line.chars().all(|c| c == '=' || c == '-');
        if underline && !paragraph.is_empty() {
            push(&mut out, Block::Title, &std::mem::take(&mut paragraph));
        } else if (1..=6).contains(&level) && (heading.starts_with(' ') || heading.is_empty()) {
            push(&mut out, Block::Text, &std::mem::take(&mut paragraph));
            push(&mut out, Block::Title, heading.trim_end_matches('#'));
        } else if let Some(item) = item(line) {
            push(&mut out, Block::Text, &std::mem::take(&mut paragraph));
            push(&mut out, Block::Item, item);
        } else if line.is_empty() || underline || line.starts_with('|') || line.chars().all(|c| "*_ ".contains(c)) {
            push(&mut out, Block::Text, &std::mem::take(&mut paragraph));
        } else {
            paragraph.push(' ');
            paragraph.push_str(line.trim_start_matches(['>', ' ']));
        }
    }
    // A title with nothing under it is not needed.
    let empty = |i: usize| matches!(out[i], Block::Title(_)) && matches!(out.get(i + 1), None | Some(Block::Title(_)));
    let keep: Vec<bool> = (0..out.len()).map(|i| !empty(i)).collect();
    let mut letters = 0;
    let kept = out.into_iter().zip(keep).filter(|(_, keep)| *keep).map(|(b, _)| b);
    kept.take_while(|b| {
        let fits = letters < LETTERS;
        letters += b.text().len();
        fits
    })
    .collect()
}

fn item(line: &str) -> Option<&str> {
    let bullet = ["- ", "* ", "+ ", "• "].iter().find_map(|b| line.strip_prefix(b));
    bullet.or_else(|| {
        let (number, rest) = line.split_once(['.', ')'])?;
        (number.len() <= 2 && number.parse::<u8>().is_ok() && rest.starts_with(' ')).then_some(rest)
    })
}

fn push(out: &mut Vec<Block>, make: fn(String) -> Block, text: &str) {
    let text = inline(text);
    // A line without letters is decoration or what is left of an image.
    if text.chars().any(char::is_alphanumeric) {
        out.push(make(text));
    }
}

/// How deep to look into links inside other links. A page opening thousands of brackets would
/// exhaust the stack, and the program would close with it.
const NESTED: usize = 8;
/// A bracket not closed by then is not a link.
const LABEL: usize = 2000;

/// Removes the marks inside a line: bold, links, images…
fn inline(line: &str) -> String {
    unmark(line, NESTED)
}

fn unmark(line: &str, deep: usize) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(['[', '!', '`', '*', '_', '~', '\\', 'h']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let image = rest.strip_prefix("![").and_then(link);
        if let Some((_, after)) = image {
            rest = after;
        } else if let Some((label, after)) = rest.strip_prefix('[').and_then(link) {
            match deep {
                0 => out.push_str(label),
                _ => out.push_str(&unmark(label, deep - 1)),
            }
            rest = after;
        } else if rest.starts_with("http://") || rest.starts_with("https://") {
            rest = &rest[rest.find(char::is_whitespace).unwrap_or(rest.len())..];
        } else if let Some(after) = rest.strip_prefix('\\') {
            let one = after.chars().next().map_or(0, char::len_utf8);
            out.push_str(&after[..one]);
            rest = &after[one..];
        } else if rest.starts_with('_') && out.ends_with(char::is_alphanumeric) && rest[1..].starts_with(char::is_alphanumeric) {
            // In `nombre_con_guiones` it is not italics.
            out.push('_');
            rest = &rest[1..];
        } else if rest.starts_with(['`', '*', '_']) || rest.starts_with("~~") {
            rest = &rest[1..];
        } else {
            let one = rest.chars().next().map_or(1, char::len_utf8);
            out.push_str(&rest[..one]);
            rest = &rest[one..];
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// From `texto](dirección) resto` it takes the text and the rest.
fn link(after: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    let end = after.char_indices().take(LABEL).find_map(|(i, c)| match c {
        '[' => {
            depth += 1;
            None
        }
        ']' if depth == 0 => Some(i),
        ']' => {
            depth -= 1;
            None
        }
        _ => None,
    })?;
    let (label, rest) = (&after[..end], &after[end + 1..]);
    let close = |open: char, close: char| rest.strip_prefix(open)?.split_once(close).map(|(_, rest)| rest);
    Some((label, close('(', ')').or_else(|| close('[', ']')).unwrap_or(rest)))
}

/// Replaces HTML tags with their Markdown equivalent or with nothing.
fn flatten(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('<') {
        out.push_str(&entities(&rest[..at]));
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.split_once("-->").map_or("", |(_, rest)| rest);
            continue;
        }
        let tag = rest[1..].strip_prefix('/').unwrap_or(&rest[1..]);
        let Some(end) = rest.find('>').filter(|_| tag.starts_with(|c: char| c.is_ascii_alphabetic())) else {
            out.push('<');
            rest = &rest[1..];
            continue;
        };
        let closing = rest.starts_with("</");
        let name: String = tag.chars().take_while(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
        rest = &rest[end + 1..];
        match name.as_str() {
            "script" | "style" | "iframe" | "table" | "pre" | "svg" if !closing => {
                let stop = format!("</{name}");
                let found = rest.to_ascii_lowercase().find(&stop);
                rest = found.map_or("", |i| &rest[i..]);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "summary" => out.push_str(if closing { "\n\n" } else { "\n\n## " }),
            "li" => out.push_str(if closing { "\n" } else { "\n- " }),
            "br" => out.push('\n'),
            "p" | "div" | "center" | "ul" | "ol" | "hr" | "blockquote" | "details" => out.push_str("\n\n"),
            _ => {}
        }
    }
    out.push_str(&entities(rest));
    out
}

fn entities(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(10).position(|b| b == b';');
        let found = end.and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, end))
        });
        match found {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Keeps the first of those with the same name, ignoring case. The window tracks each row of a list
/// by its name, and with two alike it gets lost.
pub(crate) fn once<T>(list: &mut Vec<T>, name: impl Fn(&T) -> &str) {
    let mut seen = HashSet::new();
    list.retain(|one| seen.insert(name(one).to_lowercase()));
}

/// Only ordinary web pages, which open in the browser.
pub fn safe_links(links: impl IntoIterator<Item = (&'static str, Option<String>)>) -> Vec<(&'static str, String)> {
    let safe = |url: &String| url.starts_with("https://") && url.len() < 500 && !url.contains(char::is_whitespace);
    let mut links: Vec<_> = links.into_iter().filter_map(|(name, url)| Some((name, url.filter(safe)?))).collect();
    once(&mut links, |(_, url)| url);
    links
}

#[cfg(test)]
mod tests {
    use super::*;
    use Block::*;

    #[test]
    fn takes_the_text_from_markdown() {
        let page = "\
# Sodium\n\n![logo](https://x.org/a.png) A drawing **engine** that _replaces_\nthe one in [Minecraft](https://minecraft.net).\n\n\
[![badge](https://x.org/b.svg)](https://x.org)\n\n## Install\n* Use `Fabric`\n2. Copy my_odd_file.jar\n\n\
Notes\n-----\n| a | b |\n|---|---|\n```\ncode\n```\nLook https://x.org/help and 2 * 3\n\n## Empty\n\n## Other empty\n";
        assert_eq!(
            blocks(page),
            [
                Title("Sodium".into()),
                Text("A drawing engine that replaces the one in Minecraft.".into()),
                Title("Install".into()),
                Item("Use Fabric".into()),
                Item("Copy my_odd_file.jar".into()),
                Title("Notes".into()),
                Text("Look and 2 3".into()),
            ]
        );
    }

    #[test]
    fn takes_the_text_from_html_and_nothing_else() {
        let page = "<p>Hello&nbsp;to <strong>all</strong> &amp; m&#111;re</p><script>alert(1)</script><h2>Wh&#x61;t it does</h2>\
<ul><li>One</li><li><a href=\"javascript:alert(1)\">Two</a></li></ul><img src=x onerror=alert(1)><!-- nothing --> 3 < 4<br>end <b";
        assert_eq!(
            blocks(page),
            [
                Text("Hello to all & more".into()),
                Title("What it does".into()),
                Item("One".into()),
                Item("Two".into()),
                Text("3 < 4 end <b".into()),
            ]
        );
    }

    #[test]
    fn withstands_broken_and_long_pages() {
        for odd in ["", "[", "![", "[a](", "\\", "&#xD800;", "&", "<", "<script>", "```", "# ", "[[[[]", "**ñ", "é_é"] {
            let _ = blocks(odd);
        }
        let nested = "[".repeat(20_000) + "a" + &"]".repeat(20_000);
        for odd in [nested, "[".repeat(60_000), "![".repeat(30_000), "[a](b".repeat(12_000)] {
            let _ = blocks(&odd);
        }
        let long = "word ".repeat(200) + "\n\n";
        assert!(blocks(&long.repeat(50)).len() <= 3);
        let links = [("a", Some("https://x.org".into())), ("b", Some("javascript:alert(1)".into())), ("c", None)];
        assert_eq!(safe_links(links), [("a", "https://x.org".to_string())]);
        let twice = ["https://x.org/a", "https://x.org/b", "https://x.org/a"].map(|url| ("a", Some(url.to_string())));
        assert_eq!(safe_links(twice).len(), 2);
    }
}
