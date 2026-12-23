//! The `t!` macro. It lives in its own crate because Rust asks for it.

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

/// A text people read, in the language they chose. It is written in English:
///
/// ```ignore
/// t!("Off")                                     // &'static str
/// t!("Saved in “{file}”")                       // String, with the variable `file`
/// t!("{n} mods are missing", n = missing.len()) // String
/// ```
///
/// Whoever translates sees those same braces, so what goes inside is always a name.
#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    say(input).unwrap_or_else(|(why, at)| {
        let text = group(Delimiter::Brace, [tree(Literal::string(&why))]);
        [tree(Ident::new("compile_error", at)), tree(Punct::new('!', Spacing::Alone)), text].into_iter().collect()
    })
}

type Mistake = (String, Span);

fn say(input: TokenStream) -> Result<TokenStream, Mistake> {
    let mut tokens = input.into_iter().peekable();
    let first = tokens.next().ok_or_else(|| ("The text is missing.".to_string(), Span::call_site()))?;
    let text = unwrapped(first);
    let at = text.span();
    let names = holes(&text.to_string()).map_err(|why| (why, at))?;

    // After the text, `name = value` separated by commas.
    let mut given: Vec<(String, TokenStream)> = Vec::new();
    while let Some(token) = tokens.next() {
        if !is(&token, ',') {
            return Err(("A comma goes here.".into(), token.span()));
        }
        let Some(name) = tokens.next() else { break };
        if !matches!(&name, TokenTree::Ident(_)) || !tokens.next().is_some_and(|t| is(&t, '=')) {
            return Err(("Every value has a name: `n = mods.len()`.".into(), name.span()));
        }
        let name = name.to_string();
        if !names.contains(&name) {
            return Err((format!("The text never uses {{{name}}}."), at));
        }
        given.push((name, std::iter::from_fn(|| tokens.next_if(|t| !is(t, ','))).collect()));
    }

    if names.is_empty() {
        return Ok(call(&["i18n", "tr"], [text]));
    }
    let values = names.into_iter().flat_map(|name| {
        let value = given.iter().find(|g| g.0 == name).map_or_else(|| tree(Ident::new(&name, at)).into(), |g| g.1.clone());
        let value = group(Delimiter::Parenthesis, value);
        let told = call(&["std", "string", "ToString", "to_string"], [tree(Punct::new('&', Spacing::Alone)), value]);
        let pair = [tree(Literal::string(&name)), comma()].into_iter().chain(told);
        [group(Delimiter::Parenthesis, pair), comma()]
    });
    let list = [tree(Punct::new('&', Spacing::Alone)), group(Delimiter::Bracket, values)];
    Ok(call(&["i18n", "fill"], [text, comma()].into_iter().chain(list)))
}

/// The names between braces, once each.
fn holes(source: &str) -> Result<Vec<String>, String> {
    if !source.starts_with('"') {
        return Err("The text goes here between quotes: that is how it is found to be translated.".into());
    }
    let mut found: Vec<String> = Vec::new();
    let mut letters = source.chars();
    while let Some(c) = letters.next() {
        match c {
            // `\u{2026}` has braces too.
            '\\' if letters.next() == Some('u') => _ = letters.by_ref().find(|c| *c == '}'),
            '{' => {
                let name: String = letters.by_ref().take_while(|c| *c != '}').collect();
                let first = name.starts_with(|c: char| c.is_ascii_lowercase());
                if !first || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return Err(format!("“{{{name}}}” is not a name. Write one, and `name = value` after the text."));
                }
                if !found.contains(&name) {
                    found.push(name);
                }
            }
            _ => {}
        }
    }
    Ok(found)
}

/// A text that comes through another macro arrives inside a group that cannot be seen.
fn unwrapped(token: TokenTree) -> TokenTree {
    match &token {
        TokenTree::Group(g) if g.delimiter() == Delimiter::None => g.stream().into_iter().next().map_or(token.clone(), unwrapped),
        _ => token,
    }
}

fn is(token: &TokenTree, sign: char) -> bool {
    matches!(token, TokenTree::Punct(p) if p.as_char() == sign)
}

/// `::one::two(args)`.
fn call(path: &[&str], args: impl IntoIterator<Item = TokenTree>) -> TokenStream {
    let colons = || [tree(Punct::new(':', Spacing::Joint)), tree(Punct::new(':', Spacing::Alone))];
    let path = path.iter().flat_map(|name| colons().into_iter().chain([tree(Ident::new(name, Span::call_site()))]));
    path.chain([group(Delimiter::Parenthesis, args)]).collect()
}

fn group(sides: Delimiter, inside: impl IntoIterator<Item = TokenTree>) -> TokenTree {
    tree(Group::new(sides, inside.into_iter().collect()))
}

fn comma() -> TokenTree {
    tree(Punct::new(',', Spacing::Alone))
}

fn tree(token: impl Into<TokenTree>) -> TokenTree {
    token.into()
}
