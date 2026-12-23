//! El formato NBT, en el que Minecraft guarda los mundos y a los jugadores.

use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use std::io::{Read, Write};

const COMPOUND: u8 = 10;
/// Lo que admite el propio Minecraft.
const DEEPEST: usize = 512;

/// Un valor suelto, de las clases que interesan aquí.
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

/// Recorre un archivo ya sin comprimir y da cada valor con los nombres que llevan
/// a él. En una lista, el nombre de cada pieza es su número.
pub(crate) fn leaves(data: &[u8], on: &mut dyn FnMut(&[String], Leaf)) -> Result<()> {
    Nbt::open(data)?.walk(COMPOUND, &mut vec![], on)
}

/// Un archivo como `then`, salvo lo que lleva esos nombres, que queda como en
/// `now`.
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

/// Cómo empieza el archivo y cada cosa que cuelga de él, con su nombre.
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

/// Lo justo del formato NBT para leer unos pocos datos y saltarse el resto.
struct Nbt<'a> {
    data: &'a [u8],
}

impl<'a> Nbt<'a> {
    /// Deja listo para leer lo que hay dentro.
    fn open(data: &'a [u8]) -> Result<Nbt<'a>> {
        let mut nbt = Nbt { data };
        ensure!(nbt.byte()? == COMPOUND, "Ese archivo no es de Minecraft");
        nbt.text()?;
        Ok(nbt)
    }

    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let (head, rest) = self.data.split_at_checked(n).context("El archivo está cortado")?;
        self.data = rest;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn length(&mut self) -> Result<usize> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into()?).max(0) as usize)
    }

    /// Pasa de largo una lista de números, de `size` bytes cada uno.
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
        ensure!(path.len() < DEEPEST, "El archivo está dañado");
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
                // Cada pieza ocupa algo; si no, unos pocos bytes darían mil vueltas.
                ensure!(inner != 0 || many == 0, "El archivo está dañado");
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
            _ => bail!("El archivo está dañado"),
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

    /// Un grupo de valores, con su nombre y el cero que lo cierra.
    pub fn group(name: &str, inside: &[Vec<u8>]) -> Vec<u8> {
        named(COMPOUND, name, &[inside.concat(), vec![0]].concat())
    }

    #[test]
    fn un_archivo_roto_da_error_y_no_un_cuelgue() {
        let list = [vec![8], 2i32.to_be_bytes().to_vec(), text("vanilla"), text("forge")].concat();
        let root = group(
            "",
            &[named(9, "marcas", &list), named(3, "nivel", &7i32.to_be_bytes()), group("dentro", &[named(1, "x", &[1])])],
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
        assert_eq!(all, ["marcas/0=vanilla", "marcas/1=forge", "nivel=7", "dentro/x=1"]);
        let read = |data: &[u8]| leaves(data, &mut |_, _| {});
        for cut in 0..root.len() {
            assert!(read(&root[..cut]).is_err(), "cortado en {cut}");
        }
        // Una lista de dos mil millones de nadas ocupa cinco bytes.
        let endless = group("", &[named(9, "x", &[0, 0x7f, 0xff, 0xff, 0xff])]);
        assert!(read(&endless).unwrap_err().to_string().contains("dañado"));
        assert!(read(b"esto no es nada").is_err() && unpack(b"ni esto").is_err());
    }

    #[test]
    fn mezcla_dos_archivos_sin_tocar_el_resto() {
        let int = |name: &str, n: i32| named(3, name, &n.to_be_bytes());
        let then = group("", &[int("nivel", 31), int("sitio", 1), group("mods", &[int("magia", 7)])]);
        let now = group("", &[int("sitio", 2), int("cama", 3), int("nivel", 0)]);
        let mixed = keeping(&then, &now, &["sitio", "cama", "caballo"]).unwrap();
        assert_eq!(mixed, group("", &[int("nivel", 31), group("mods", &[int("magia", 7)]), int("sitio", 2), int("cama", 3)]));
        assert_eq!(keeping(&then, &mixed, &["sitio", "cama", "caballo"]).unwrap(), mixed, "repetirlo no cambia nada");
        // Lo que ahora no hay, tampoco lo trae la copia.
        assert_eq!(keeping(&then, &group("", &[]), &["sitio", "mods"]).unwrap(), group("", &[int("nivel", 31)]));
        for cut in 1..then.len() {
            assert!(keeping(&then[..cut], &now, &[]).is_err(), "cortado en {cut}");
        }
    }
}
