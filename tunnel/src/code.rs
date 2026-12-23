//! The code the host passes to their friend.

use anyhow::{Context, Result, bail};
use data_encoding::BASE32_NOPAD;
use i18n::t;
use iroh::EndpointId;
use std::fmt;
use std::str::FromStr;

pub(crate) type Token = [u8; 16];

const PREFIX: &str = "juego-";
const VERSION: u8 = 1;
const BODY: usize = 1 + 32 + 16;
/// What it takes up after the prefix, at 5 bits per letter.
const LETTERS: usize = ((BODY + 2) * 8).div_ceil(5);

#[derive(Clone, PartialEq, Debug)]
pub struct InviteCode {
    pub(crate) host: EndpointId,
    pub(crate) token: Token,
}

/// Fletcher-16. It detects badly copied codes; it is not a security measure.
fn checksum(data: &[u8]) -> [u8; 2] {
    let (mut a, mut b) = (0u16, 0u16);
    for byte in data {
        a = (a + u16::from(*byte)) % 255;
        b = (b + a) % 255;
    }
    [a as u8, b as u8]
}

impl fmt::Display for InviteCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut raw = vec![VERSION];
        raw.extend_from_slice(self.host.as_bytes());
        raw.extend_from_slice(&self.token);
        let sum = checksum(&raw);
        raw.extend_from_slice(&sum);
        write!(f, "{PREFIX}{}", BASE32_NOPAD.encode(&raw).to_lowercase())
    }
}

impl FromStr for InviteCode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        // Chats sometimes split the code into several lines.
        let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        let clean = clean.to_lowercase();
        // Pasting the whole message works: the code is searched for inside.
        let mut wrong = None;
        for (at, _) in clean.match_indices(PREFIX) {
            let body: String = clean[at + PREFIX.len()..].chars().take(LETTERS).collect();
            match decode(&body) {
                Ok(code) => return Ok(code),
                Err(e) => wrong = Some(e),
            }
        }
        wrong.map_or_else(|| decode(&clean), Err)
    }
}

fn decode(body: &str) -> Result<InviteCode> {
    let raw = BASE32_NOPAD
        .decode(body.to_uppercase().as_bytes())
        .ok()
        .context(t!("That code is not valid. Copy all of it, from “juego-” on."))?;
    if raw.len() != BODY + 2 || checksum(&raw[..BODY]) != raw[BODY..] {
        bail!(t!("The code is missing something, or it changed when it was copied. Ask for it again."));
    }
    if raw[0] != VERSION {
        bail!(t!("The code is from another version of the program. You both need the same one."));
    }
    let host: [u8; 32] = raw[1..33].try_into().expect("longitud comprobada");
    Ok(InviteCode {
        host: EndpointId::from_bytes(&host).ok().context(t!("That code is not valid."))?,
        token: raw[33..BODY].try_into().expect("longitud comprobada"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    fn sample() -> InviteCode {
        InviteCode { host: SecretKey::generate().public(), token: [7; 16] }
    }

    #[test]
    fn round_trip() {
        let code = sample();
        let text = code.to_string();
        assert_eq!(text.parse::<InviteCode>().unwrap(), code);
        let messy = format!("  {}\n{} ", text[..40].to_uppercase(), &text[40..]);
        assert_eq!(messy.parse::<InviteCode>().unwrap(), code);
    }

    #[test]
    fn the_whole_message_can_be_pasted() {
        let code = sample();
        let message = format!("Come to “Juego-of Ana”.\n2. Paste this:\n\n{code}\n\nThe server uses version 26.3.");
        assert_eq!(message.parse::<InviteCode>().unwrap(), code);
        let bare = code.to_string().replace(PREFIX, "");
        assert_eq!(bare.parse::<InviteCode>().unwrap(), code);
        let cut = message.replace(&code.to_string(), &code.to_string()[..60]);
        assert!(cut.parse::<InviteCode>().is_err());
    }

    #[test]
    fn detects_copying_errors() {
        let text = sample().to_string();
        assert!(text[..text.len() - 3].parse::<InviteCode>().is_err());
        assert!("hello".parse::<InviteCode>().is_err());
        assert!("".parse::<InviteCode>().is_err());
        let i = 30;
        let other = if &text[i..=i] == "a" { "b" } else { "a" };
        let typo = format!("{}{other}{}", &text[..i], &text[i + 1..]);
        assert!(typo.parse::<InviteCode>().is_err());
    }
}
