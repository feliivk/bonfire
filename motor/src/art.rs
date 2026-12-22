//! El dibujo de la fogata, en píxeles. Se genera aquí para que la ventana, el
//! icono del servidor dentro del juego y el del programa sean el mismo fuego.

use crate::drawings::DRAWINGS;
use anyhow::{Context, Result};
use image::{DynamicImage, ImageFormat, ImageReader, Limits, Rgba, RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::io::Cursor;

/// El color del fuego de cada servidor.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flame {
    #[default]
    Brasa,
    Sol,
    Musgo,
    Alma,
    Lavanda,
    Cereza,
}

impl Flame {
    pub const ALL: [Flame; 6] = [Flame::Brasa, Flame::Sol, Flame::Musgo, Flame::Alma, Flame::Lavanda, Flame::Cereza];

    pub fn id(self) -> &'static str {
        match self {
            Flame::Brasa => "brasa",
            Flame::Sol => "sol",
            Flame::Musgo => "musgo",
            Flame::Alma => "alma",
            Flame::Lavanda => "lavanda",
            Flame::Cereza => "cereza",
        }
    }

    pub fn from_id(id: &str) -> Option<Flame> {
        Flame::ALL.into_iter().find(|f| f.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Flame::Brasa => "Brasa",
            Flame::Sol => "Sol",
            Flame::Musgo => "Musgo",
            Flame::Alma => "Alma",
            Flame::Lavanda => "Lavanda",
            Flame::Cereza => "Cereza",
        }
    }

    /// De fuera hacia dentro: borde, cuerpo, corazón y punta de luz.
    pub(crate) fn tones(self) -> [Rgb; 4] {
        match self {
            Flame::Brasa => [0xb8331f, 0xf0692a, 0xffb347, 0xfff0c2],
            Flame::Sol => [0xb5661a, 0xf0a51f, 0xffd75a, 0xfff7d0],
            Flame::Musgo => [0x1f7a45, 0x43b562, 0x9fe07a, 0xeefbd0],
            Flame::Alma => [0x146a86, 0x23a7c4, 0x7de3ea, 0xe6fdf8],
            Flame::Lavanda => [0x5b3fa6, 0x8f6be0, 0xc7a8fb, 0xf5ebff],
            Flame::Cereza => [0x9c1f4a, 0xe0456f, 0xff93a5, 0xffe6e2],
        }
        .map(rgb)
    }
}

/// Lo que distingue a un servidor en la lista y dentro del juego.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    /// Su propio fuego.
    #[default]
    Fire,
    /// Uno de los dibujos de [`DRAWINGS`], con los colores de su fuego.
    Drawing(String),
    /// Una imagen del usuario, guardada en `icono.png`. El número cambia con
    /// cada imagen, para que la ventana no enseñe la anterior.
    Picture(u64),
}

impl Icon {
    /// El nombre de un dibujo puede venir en un archivo de cualquiera.
    pub fn exists(&self) -> bool {
        match self {
            Icon::Drawing(id) => DRAWINGS.iter().any(|d| d.id == id),
            Icon::Fire | Icon::Picture(_) => true,
        }
    }
}

pub(crate) type Rgb = [u8; 3];

pub(crate) const fn rgb(hex: u32) -> Rgb {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

pub(crate) fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8)
}

pub(crate) fn put(img: &mut RgbaImage, x: i32, y: i32, c: Rgb) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, Rgba([c[0], c[1], c[2], 255]));
    }
}

/// Azar fijo: el mismo sitio da siempre el mismo número entre 0 y 1.
pub(crate) fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) & 0xffff) as f32 / 65535.0
}

/// Ruido suave que se repite cada `period` hacia arriba, para que la
/// animación vuelva al principio sin que se note.
pub(crate) fn noise(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (ease(x - x0), ease(y - y0));
    let at = |dx: i32, dy: i32| hash(x0 as i32 + dx, (y0 as i32 + dy).rem_euclid(period), seed);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * tx;
    let low = at(0, 1) + (at(1, 1) - at(0, 1)) * tx;
    top + (low - top) * ty
}

pub const FLAME_FRAMES: u32 = 12;
/// La llama de la escena.
pub const FLAME: (u32, u32) = (26, 38);
/// La que va junto al nombre en las listas.
pub const SPARK: (u32, u32) = (12, 15);

/// Un fotograma de la llama, sin los leños. `strength` va de 0 (chispas) a 1.
fn flame(img: &mut RgbaImage, color: Flame, frame: u32, strength: f32) {
    let tones = color.tones();
    let (w, h) = (img.width() as f32, img.height() as f32);
    let t = frame as f32 / FLAME_FRAMES as f32;
    for py in 0..img.height() as i32 {
        for px in 0..img.width() as i32 {
            let up = 1.0 - (py as f32 + 0.5) / h; // 0 abajo, 1 arriba
            let height = up / strength.max(0.05);
            if height > 1.0 {
                continue;
            }
            let sway = (TAU * (t + up * 0.9)).sin() * 1.6 * up;
            let x = px as f32 + 0.5 - w / 2.0 - sway;
            // Gota: se abre un poco al salir de los leños y acaba en punta.
            let belly = (1.0 - height).powf(0.72) * (0.74 + 0.5 * (height * 3.2).min(1.0));
            let radius = w * 0.44 * belly * strength.sqrt();
            let n = noise(px as f32 * 0.30 + 7.0, py as f32 * 0.21 + t * 6.0, 6, 11);
            let fine = noise(px as f32 * 0.62 + 31.0, py as f32 * 0.45 + t * 12.0, 12, 23);
            let heat = 1.0 - x.abs() / radius.max(0.4) + (n - 0.5) * (0.35 + 1.25 * height) + (fine - 0.5) * 0.35 - height * 0.42;
            let tone = match heat {
                v if v > 0.66 && height < 0.52 => 3,
                v if v > 0.40 => 2,
                v if v > 0.14 => 1,
                v if v > -0.06 => 0,
                _ => continue,
            };
            put(img, px, py, tones[tone]);
        }
    }
    // Chispas que suben y se apagan.
    for i in 0..5 {
        let life = (t + i as f32 * 0.2).fract();
        let x = w / 2.0 + (hash(i, 3, 5) - 0.5) * w * 0.8 + (TAU * (life + i as f32 * 0.3)).sin() * 1.5;
        let y = h * (0.62 - life * 0.62);
        if hash(i, 9, 2) < 0.4 + strength * 0.5 {
            put(img, x as i32, y as i32, if life < 0.5 { tones[2] } else { tones[1] });
        }
    }
}

const BARK: [Rgb; 3] = [rgb(0x3a2420), rgb(0x5d3a2b), rgb(0x86573a)];
const CUT: Rgb = rgb(0xc9935e);

/// Dos leños cruzados y piedras. `glow` los tiñe si hay fuego encima.
pub(crate) fn logs(img: &mut RgbaImage, cx: i32, base: i32, glow: Option<Flame>) {
    let warm = |c: Rgb, t: f32| glow.map_or(c, |f| mix(c, f.tones()[1], t));
    for i in 0..23 {
        let x = cx - 11 + i;
        for (y, tone) in [(base - i / 6 - 1, 2), (base - i / 6, 1), (base - i / 6 + 1, 0)] {
            put(img, x, y, warm(BARK[tone], if tone == 2 { 0.45 } else { 0.12 }));
        }
        let back = cx + 11 - i;
        for (y, tone) in [(base - i / 6 - 3, 2), (base - i / 6 - 2, 1)] {
            if i > 2 && !(8..14).contains(&i) {
                put(img, back, y, warm(BARK[tone], if tone == 2 { 0.4 } else { 0.1 }));
            }
        }
    }
    for y in base - 1..=base + 1 {
        put(img, cx - 12, y, warm(CUT, 0.15));
    }
    let stone = [rgb(0x2c383d), rgb(0x4a595f), rgb(0x73848a)];
    for (i, dx) in [-15, -10, -4, 2, 7, 12].into_iter().enumerate() {
        let y = base + 2 + [0, 1, 2, 2, 1, 0][i];
        for x in 0..4 {
            put(img, cx + dx + x, y + 2, stone[0]);
            put(img, cx + dx + x, y + 1, warm(stone[1], 0.12));
            if x == 1 || x == 2 {
                put(img, cx + dx + x, y, warm(stone[2], 0.4));
            }
        }
    }
}

/// Todos los fotogramas en fila, para animarlos con CSS.
pub fn flame_sheet(color: Flame, strength: f32, (w, h): (u32, u32)) -> RgbaImage {
    let mut sheet = RgbaImage::new(w * FLAME_FRAMES, h);
    for frame in 0..FLAME_FRAMES {
        let mut one = RgbaImage::new(w, h);
        flame(&mut one, color, frame, strength);
        imageops::replace(&mut sheet, &one, i64::from(frame * w), 0);
    }
    sheet
}

pub const CAMPER: (u32, u32) = (15, 16);

/// Quien juega, sentado mirando a la derecha. Un nombre da siempre la misma
/// cara; `light` le ilumina el lado del fuego.
pub fn camper(name: &str, light: Option<Flame>) -> RgbaImage {
    const HAIR: [u32; 6] = [0x2c2024, 0x5a3423, 0x9a5b2c, 0xd9a441, 0xb5472f, 0x7d8a92];
    const SKIN: [u32; 5] = [0xf0c8a0, 0xdca77c, 0xb97f56, 0x8d5a3b, 0x5f3b2a];
    const SHIRT: [u32; 8] = [0xc4553f, 0xd98f3a, 0x5f9a56, 0x3f8f97, 0x4d6fb5, 0x8a63b0, 0xb9577f, 0xb8b19a];
    // H pelo, h su sombra, S piel, s su sombra, E ojo, T ropa, t su sombra, P y p pantalón, B botas.
    const SHORT: [&str; 6] = ["..HHHHH", ".HHHHHHH", ".HHHSSSS", ".hHSSSES", "..sSSSSS", "...sSSS"];
    const LONG: [&str; 6] = ["..HHHHH", ".HHHHHHH", ".HHHSSSS", ".HHSSSES", ".HHsSSSS", ".hHHsSS"];
    const CAP: [&str; 6] = ["..TTTTT", ".TTTTTTT", ".tttttttTT", ".hHSSSES", "..sSSSSS", "...sSSS"];
    const HOOD: [&str; 6] = ["..TTTTT", ".TTTTTTT", ".TtsSSSS", ".TtSSSES", ".TtsSSSS", ".tTtsSS"];
    const BODY: [&str; 10] = [
        "..TTTTT",
        ".tTTTTTT",
        ".tTTTTTT",
        ".tTTtTTTTS",
        ".tTTTtttSS",
        ".tTTTTTT",
        ".ppPPPPPPP",
        ".pPPPPPPPPP",
        "..pppp..PPP",
        "........BBBB",
    ];
    let pick = |salt: i32, n: usize| {
        let seed = name.bytes().fold(7u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        (hash(salt, salt * 3 + 1, seed) * n as f32) as usize % n
    };
    let (hair, skin, shirt) = (rgb(HAIR[pick(1, 6)]), rgb(SKIN[pick(2, 5)]), rgb(SHIRT[pick(3, 8)]));
    let pants = [rgb(0x3b4a63), rgb(0x5a4a3c), rgb(0x3f4f47)][pick(4, 3)];
    let black = rgb(0x12181c);
    let mut img = RgbaImage::new(CAMPER.0, CAMPER.1);
    let head = [SHORT, LONG, CAP, HOOD][pick(5, 4)];
    for (y, row) in head.iter().chain(&BODY).enumerate() {
        let lit = row.trim_end_matches('.').len();
        for (x, tone) in row.chars().enumerate() {
            let base = match tone {
                'H' => hair,
                'h' => mix(hair, black, 0.35),
                'S' => skin,
                's' => mix(skin, black, 0.3),
                'E' => black,
                'T' => shirt,
                't' => mix(shirt, black, 0.35),
                'P' => pants,
                'p' => mix(pants, black, 0.35),
                'B' => rgb(0x2b211d),
                _ => continue,
            };
            let night = mix(base, rgb(0x142a31), 0.22);
            let edge = lit - x;
            let color = match light {
                Some(l) if edge == 1 && tone != 'E' => mix(night, l.tones()[2], 0.55),
                Some(l) if edge <= 4 && tone != 'E' => mix(base, l.tones()[1], 0.22),
                Some(_) => night,
                None => mix(night, rgb(0x142a31), 0.2),
            };
            put(&mut img, x as i32 + 1, y as i32, color);
        }
    }
    img
}

/// El icono de 64×64 que se ve junto al servidor dentro del juego.
pub fn server_icon(color: Flame) -> RgbaImage {
    let mut small = RgbaImage::new(32, 32);
    let mut fire = RgbaImage::new(24, 29);
    flame(&mut fire, color, 1, 0.92);
    logs(&mut small, 16, 25, Some(color));
    imageops::overlay(&mut small, &fire, 4, -3);
    scale(&small, 2)
}

pub fn scale(img: &RgbaImage, times: u32) -> RgbaImage {
    imageops::resize(img, img.width() * times, img.height() * times, imageops::FilterType::Nearest)
}

/// Uno de los dibujos, a su tamaño de 16×16.
pub fn drawing(id: &str, color: Flame) -> Option<RgbaImage> {
    let found = DRAWINGS.iter().find(|d| d.id == id)?;
    let tones = color.tones();
    let mut img = RgbaImage::new(16, 16);
    for (y, row) in found.rows.iter().enumerate() {
        for (x, mark) in row.chars().enumerate() {
            let tone = match mark {
                // Más oscuro que el borde del fuego, para que se recorte bien.
                '#' => mix(tones[0], rgb(0x12181c), 0.45),
                'o' => tones[1],
                '+' => tones[2],
                '*' => tones[3],
                _ => continue,
            };
            put(&mut img, x as i32, y as i32, tone);
        }
    }
    Some(img)
}

/// El icono de 64×64 de un servidor. `picture` es la imagen del usuario.
pub fn icon(icon: &Icon, color: Flame, picture: Option<&[u8]>) -> RgbaImage {
    match icon {
        Icon::Fire => None,
        Icon::Drawing(id) => drawing(id, color).map(|d| scale(&d, 4)),
        Icon::Picture(_) => picture.and_then(|raw| Some(image::load_from_memory(raw).ok()?.to_rgba8())),
    }
    .filter(|img| img.dimensions() == (64, 64))
    .unwrap_or_else(|| server_icon(color))
}

pub fn png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(vec![]);
    image.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// Un .ico es una lista de PNG con sus tamaños delante.
pub fn ico(images: &[RgbaImage]) -> Result<Vec<u8>> {
    let pngs = images.iter().map(png).collect::<Result<Vec<_>>>()?;
    let mut out = vec![0, 0, 1, 0];
    out.extend((images.len() as u16).to_le_bytes());
    let mut at = 6 + 16 * images.len() as u32;
    for (image, png) in images.iter().zip(&pngs) {
        // 256 se escribe como 0.
        let side = image.width() as u8;
        out.extend([side, side, 0, 0, 1, 0, 32, 0]);
        out.extend((png.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        at += png.len() as u32;
    }
    out.extend(pngs.concat());
    Ok(out)
}

/// Una imagen de fuera, que puede venir enorme o rota.
fn decode(raw: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(raw)).with_guessed_format()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(8192), Some(8192));
    reader.limits(limits);
    reader.decode().context("Esa imagen no se puede leer. Prueba con un PNG o un JPG.")
}

/// Los dibujos en píxeles se agrandan sin emborronarlos.
fn resize(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let grows = w > img.width() || h > img.height();
    imageops::resize(img, w.max(1), h.max(1), if grows { imageops::FilterType::Nearest } else { imageops::FilterType::Lanczos3 })
}

/// La imagen entera dentro de un cuadrado, en PNG. Para los dibujos de los mods.
pub fn thumbnail(raw: &[u8], side: u32) -> Result<Vec<u8>> {
    let img = decode(raw)?.to_rgba8();
    let most = img.width().max(img.height()).max(1);
    let small = resize(&img, img.width() * side / most, img.height() * side / most);
    let mut out = RgbaImage::new(side, side);
    imageops::overlay(&mut out, &small, i64::from(side - small.width()) / 2, i64::from(side - small.height()) / 2);
    png(&out)
}

/// El centro de la imagen, recortado en un cuadrado, en PNG. Para el icono de un
/// servidor, que se ve pequeño y no debe llevar bordes vacíos.
pub fn square(raw: &[u8], side: u32) -> Result<Vec<u8>> {
    let img = decode(raw)?.to_rgba8();
    let least = img.width().min(img.height());
    let (x, y) = ((img.width() - least) / 2, (img.height() - least) / 2);
    png(&resize(&imageops::crop_imm(&img, x, y, least, least).to_image(), side, side))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn las_imagenes_de_fuera_acaban_cuadradas() {
        let mut wide = RgbaImage::from_pixel(200, 100, Rgba([10, 20, 30, 255]));
        wide.put_pixel(100, 50, Rgba([200, 0, 0, 255]));
        let raw = png(&wide).unwrap();
        let small = image::load_from_memory(&thumbnail(&raw, 64).unwrap()).unwrap().to_rgba8();
        assert_eq!((small.dimensions(), small.get_pixel(0, 0)[3], small.get_pixel(32, 32)[3]), ((64, 64), 0, 255));
        let cut = image::load_from_memory(&square(&raw, 64).unwrap()).unwrap().to_rgba8();
        assert_eq!((cut.dimensions(), cut.get_pixel(0, 0)[3]), ((64, 64), 255));
        assert!(thumbnail(b"no es una imagen", 64).is_err());
    }

    #[test]
    fn un_icono_que_falta_cae_en_el_fuego() {
        let fire = server_icon(Flame::Alma);
        for odd in [Icon::Fire, Icon::Drawing("no existe".into()), Icon::Picture(3)] {
            assert_eq!(icon(&odd, Flame::Alma, Some(b"rota")), fire, "{odd:?}");
        }
        for d in &DRAWINGS {
            assert_ne!(icon(&Icon::Drawing(d.id.into()), Flame::Alma, None), fire, "{}", d.id);
        }
    }
}
