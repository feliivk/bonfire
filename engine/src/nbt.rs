//! The NBT format, in which Minecraft saves worlds and players.

use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use i18n::t;
use std::io::{Read, Write};

const COMPOUND: u8 = 10;
/// What Minecraft itself accepts.
const DEEPEST: usize = 512;

/// A single value, of the kinds that matter here.
pub(crate) enum Leaf {
    Byte(u8),
    Int(i32),
    Long(i64),
    Float(f32),
    Text(String),
}

pub(crate) fn unpack(raw: &[u8]) -> Result<Vec<u8>> {
    let mut data = vec![];
    GzDecoder::new(raw).take(64 << 20).read_to_end(&mut data)?;
    Ok(data)
}

pub(crate) fn pack(data: &[u8]) -> Result<Vec<u8>> {
    let mut gz = GzEncoder::new(vec![], Compression::default());
    gz.write_all(data)?;
    Ok(gz.finish()?)
}

/// Walks an already uncompressed file and gives each value with the names leading to it. In a list,
/// each item's name is its number.
pub(crate) fn leaves(data: &[u8], on: &mut dyn FnMut(&[String], Leaf)) -> Result<()> {
    Nbt::open(data)?.walk(COMPOUND, &mut vec![], on)
}

/// A file like `then`, except what has those names, which stays as in `now`.
pub(crate) fn keeping(then: &[u8], now: &[u8], names: &[&str]) -> Result<Vec<u8>> {
    let (head, old) = pieces(then)?;
    let (_, new) = pieces(now)?;
    let mut all = head.to_vec();
    let kept = new.into_iter().filter(|(name, _)| names.contains(&name.as_str()));
    for (_, piece) in old.into_iter().filter(|(name, _)| !names.contains(&name.as_str())).chain(kept) {
        all.extend_from_slice(piece);
    }
    all.push(0);
    Ok(all)
}

/// How the file and each thing hanging from it starts, with its name.
fn pieces(data: &[u8]) -> Result<(&[u8], Vec<(String, &[u8])>)> {
    let mut nbt = Nbt::open(data)?;
    let mut at = data.len() - nbt.data.len();
    let (head, mut all) = (&data[..at], vec![]);
    loop {
        let tag = nbt.byte()?;
        if tag == 0 {
            return Ok((head, all));
        }
        let name = nbt.text()?;
        nbt.walk(tag, &mut vec![], &mut |_, _| {})?;
        let end = data.len() - nbt.data.len();
        all.push((name, &data[at..end]));
        at = end;
    }
}

/// Just enough of the NBT format to read a few pieces of data and skip the rest.
struct Nbt<'a> {
    data: &'a [u8],
}

impl<'a> Nbt<'a> {
    /// Leaves it ready to read what is inside.
    fn open(data: &'a [u8]) -> Result<Nbt<'a>> {
        let mut nbt = Nbt { data };
        ensure!(nbt.byte()? == COMPOUND, t!("That file is not from Minecraft"));
        nbt.text()?;
        Ok(nbt)
    }

    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let (head, rest) = self.data.split_at_checked(n).context(t!("The file is cut short"))?;
        self.data = rest;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn length(&mut self) -> Result<usize> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into()?).max(0) as usize)
    }

    /// Skips over a list of numbers, of `size` bytes each.
    fn skip(&mut self, size: usize) -> Result<()> {
        let many = self.length()?;
        self.take(many * size)?;
        Ok(())
    }

    fn text(&mut self) -> Result<String> {
        let size = u16::from_be_bytes(self.take(2)?.try_into()?);
        Ok(String::from_utf8_lossy(self.take(size.into())?).into_owned())
    }

    fn walk(&mut self, tag: u8, path: &mut Vec<String>, on: &mut dyn FnMut(&[String], Leaf)) -> Result<()> {
        ensure!(path.len() < DEEPEST, t!("The file is damaged"));
        match tag {
            1 => on(path, Leaf::Byte(self.byte()?)),
            2 => _ = self.take(2)?,
            3 => on(path, Leaf::Int(i32::from_be_bytes(self.take(4)?.try_into()?))),
            4 => on(path, Leaf::Long(i64::from_be_bytes(self.take(8)?.try_into()?))),
            5 => on(path, Leaf::Float(f32::from_be_bytes(self.take(4)?.try_into()?))),
            6 => _ = self.take(8)?,
            7 => self.skip(1)?,
            8 => on(path, Leaf::Text(self.text()?)),
            9 => {
                let (inner, many) = (self.byte()?, self.length()?);
                // Each item takes up something; otherwise, a few bytes would cause endless loops.
                ensure!(inner != 0 || many == 0, t!("The file is damaged"));
                for at in 0..many {
                    path.push(at.to_string());
                    self.walk(inner, path, on)?;
                    path.pop();
                }
            }
            COMPOUND => loop {
                let inner = self.byte()?;
                if inner == 0 {
                    break;
                }
                let name = self.text()?;
                path.push(name);
                self.walk(inner, path, on)?;
                path.pop();
            },
            11 => self.skip(4)?,
            12 => self.skip(8)?,
            0 => {}
            _ => bail!(t!("The file is damaged")),
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn named(tag: u8, name: &str, body: &[u8]) -> Vec<u8> {
        [&[tag], &(name.len() as u16).to_be_bytes()[..], name.as_bytes(), body].concat()
    }

    pub fn text(value: &str) -> Vec<u8> {
        [&(value.len() as u16).to_be_bytes()[..], value.as_bytes()].concat()
    }

    pub fn pack(root: &[u8]) -> Vec<u8> {
        super::pack(root).unwrap()
    }

    /// A group of values, with its name and the zero that closes it.
    pub fn group(name: &str, inside: &[Vec<u8>]) -> Vec<u8> {
        named(COMPOUND, name, &[inside.concat(), vec![0]].concat())
    }

    #[test]
    fn a_broken_file_gives_an_error_and_not_a_hang() {
        let list = [vec![8], 2i32.to_be_bytes().to_vec(), text("vanilla"), text("forge")].concat();
        let root = group(
            "",
            &[named(9, "marks", &list), named(3, "level", &7i32.to_be_bytes()), group("inside", &[named(1, "x", &[1])])],
        );
        let mut all = vec![];
        leaves(&unpack(&pack(&root)).unwrap(), &mut |path, leaf| {
            let value = match leaf {
                Leaf::Byte(n) => n.to_string(),
                Leaf::Int(n) => n.to_string(),
                Leaf::Long(n) => n.to_string(),
                Leaf::Float(n) => n.to_string(),
                Leaf::Text(text) => text,
            };
            all.push(format!("{}={value}", path.join("/")));
        })
        .unwrap();
        assert_eq!(all, ["marks/0=vanilla", "marks/1=forge", "level=7", "inside/x=1"]);
        let read = |data: &[u8]| leaves(data, &mut |_, _| {});
        for cut in 0..root.len() {
            assert!(read(&root[..cut]).is_err(), "cortado en {cut}");
        }
        // A list of two billion nothings takes five bytes.
        let endless = group("", &[named(9, "x", &[0, 0x7f, 0xff, 0xff, 0xff])]);
        assert!(read(&endless).unwrap_err().to_string().contains("damaged"));
        assert!(read(b"this is nothing").is_err() && unpack(b"nor is this").is_err());
    }

    #[test]
    fn merges_two_files_without_touching_the_rest() {
        let int = |name: &str, n: i32| named(3, name, &n.to_be_bytes());
        let then = group("", &[int("level", 31), int("place", 1), group("mods", &[int("magic", 7)])]);
        let now = group("", &[int("place", 2), int("bed", 3), int("level", 0)]);
        let mixed = keeping(&then, &now, &["place", "bed", "horse"]).unwrap();
        assert_eq!(mixed, group("", &[int("level", 31), group("mods", &[int("magic", 7)]), int("place", 2), int("bed", 3)]));
        assert_eq!(keeping(&then, &mixed, &["place", "bed", "horse"]).unwrap(), mixed, "repeating it changes nothing");
        // What is not there now, the backup does not bring either.
        assert_eq!(keeping(&then, &group("", &[]), &["place", "mods"]).unwrap(), group("", &[int("level", 31)]));
        for cut in 1..then.len() {
            assert!(keeping(&then[..cut], &now, &[]).is_err(), "cortado en {cut}");
        }
    }
}
