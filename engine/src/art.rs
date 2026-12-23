//! The campfire drawing, in pixels. It is generated here so that the window's, the server icon
//! inside the game and the program's are the same fire.

use crate::drawings::DRAWINGS;
use anyhow::{Context, Result};
use i18n::t;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, Rgba, RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::io::Cursor;

/// The color of each server's fire. What gets saved keeps the names of the first versions.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Flame {
    #[default]
    #[serde(rename = "brasa")]
    Ember,
    #[serde(rename = "sol")]
    Sun,
    #[serde(rename = "musgo")]
    Moss,
    #[serde(rename = "alma")]
    Soul,
    #[serde(rename = "lavanda")]
    Lavender,
    #[serde(rename = "cereza")]
    Cherry,
}

impl Flame {
    pub const ALL: [Flame; 6] = [Flame::Ember, Flame::Sun, Flame::Moss, Flame::Soul, Flame::Lavender, Flame::Cherry];

    pub fn id(self) -> &'static str {
        match self {
            Flame::Ember => "brasa",
            Flame::Sun => "sol",
            Flame::Moss => "musgo",
            Flame::Soul => "alma",
            Flame::Lavender => "lavanda",
            Flame::Cherry => "cereza",
        }
    }

    pub fn from_id(id: &str) -> Option<Flame> {
        Flame::ALL.into_iter().find(|f| f.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Flame::Ember => t!("Ember"),
            Flame::Sun => t!("Sun"),
            Flame::Moss => t!("Moss"),
            Flame::Soul => t!("Soul"),
            Flame::Lavender => t!("Lavender"),
            Flame::Cherry => t!("Cherry"),
        }
    }

    /// From outside in: edge, body, heart and tip of light.
    pub(crate) fn tones(self) -> [Rgb; 4] {
        match self {
            Flame::Ember => [0xb8331f, 0xf0692a, 0xffb347, 0xfff0c2],
            Flame::Sun => [0xb5661a, 0xf0a51f, 0xffd75a, 0xfff7d0],
            Flame::Moss => [0x1f7a45, 0x43b562, 0x9fe07a, 0xeefbd0],
            Flame::Soul => [0x146a86, 0x23a7c4, 0x7de3ea, 0xe6fdf8],
            Flame::Lavender => [0x5b3fa6, 0x8f6be0, 0xc7a8fb, 0xf5ebff],
            Flame::Cherry => [0x9c1f4a, 0xe0456f, 0xff93a5, 0xffe6e2],
        }
        .map(rgb)
    }
}

/// What tells a server apart in the list and inside the game.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    /// Its own fire.
    #[default]
    Fire,
    /// One of the drawings in [`DRAWINGS`], with the colors of its fire.
    Drawing(String),
    /// An image of the user's, saved in `icono.png`. The number changes with each image, so the
    /// window does not show the previous one.
    Picture(u64),
}

impl Icon {
    /// A drawing's name may come in anyone's file.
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

/// Fixed randomness: the same spot always gives the same number between 0 and 1.
pub(crate) fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) & 0xffff) as f32 / 65535.0
}

/// Soft noise that repeats every `period` upward, so the animation gets back to the start without
/// it showing.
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
/// The scene's flame.
pub const FLAME: (u32, u32) = (26, 38);
/// The one next to the name in lists.
pub const SPARK: (u32, u32) = (12, 15);

/// One frame of the flame, without the logs. `strength` goes from 0 (sparks) to 1.
fn flame(img: &mut RgbaImage, color: Flame, frame: u32, strength: f32) {
    let tones = color.tones();
    let (w, h) = (img.width() as f32, img.height() as f32);
    let t = frame as f32 / FLAME_FRAMES as f32;
    for py in 0..img.height() as i32 {
        for px in 0..img.width() as i32 {
            let up = 1.0 - (py as f32 + 0.5) / h; // 0 bottom, 1 top
            let height = up / strength.max(0.05);
            if height > 1.0 {
                continue;
            }
            let sway = (TAU * (t + up * 0.9)).sin() * 1.6 * up;
            let x = px as f32 + 0.5 - w / 2.0 - sway;
            // Drop shape: opens a little as it leaves the logs and ends in a point.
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
    // Sparks that rise and go out.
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

/// Two crossed logs and stones. `glow` tints them if there is fire on top.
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

/// All the frames in a row, to animate them with CSS.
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

/// The player, sitting and facing right. A name always gives the same face; `light` lights up the
/// side toward the fire.
pub fn camper(name: &str, light: Option<Flame>) -> RgbaImage {
    const HAIR: [u32; 6] = [0x2c2024, 0x5a3423, 0x9a5b2c, 0xd9a441, 0xb5472f, 0x7d8a92];
    const SKIN: [u32; 5] = [0xf0c8a0, 0xdca77c, 0xb97f56, 0x8d5a3b, 0x5f3b2a];
    const SHIRT: [u32; 8] = [0xc4553f, 0xd98f3a, 0x5f9a56, 0x3f8f97, 0x4d6fb5, 0x8a63b0, 0xb9577f, 0xb8b19a];
    // H hair, h its shadow, S skin, s its shadow, E eye, T clothes, t their shadow, P and p pants,
    // B boots.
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

/// The 64×64 icon shown next to the server inside the game.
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

/// One of the drawings, at its 16×16 size.
pub fn drawing(id: &str, color: Flame) -> Option<RgbaImage> {
    let found = DRAWINGS.iter().find(|d| d.id == id)?;
    let tones = color.tones();
    let mut img = RgbaImage::new(16, 16);
    for (y, row) in found.rows.iter().enumerate() {
        for (x, mark) in row.chars().enumerate() {
            let tone = match mark {
                // Darker than the edge of the fire, so it stands out well.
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

/// A server's 64×64 icon. `picture` is the user's image.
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

/// An .ico is a list of PNGs with their sizes in front.
pub fn ico(images: &[RgbaImage]) -> Result<Vec<u8>> {
    let pngs = images.iter().map(png).collect::<Result<Vec<_>>>()?;
    let mut out = vec![0, 0, 1, 0];
    out.extend((images.len() as u16).to_le_bytes());
    let mut at = 6 + 16 * images.len() as u32;
    for (image, png) in images.iter().zip(&pngs) {
        // 256 is written as 0.
        let side = image.width() as u8;
        out.extend([side, side, 0, 0, 1, 0, 32, 0]);
        out.extend((png.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        at += png.len() as u32;
    }
    out.extend(pngs.concat());
    Ok(out)
}

/// An image from outside, which may come huge or broken.
fn decode(raw: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(raw)).with_guessed_format()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(8192), Some(8192));
    reader.limits(limits);
    reader.decode().context(t!("That image can't be read. Try a PNG or a JPG."))
}

/// Pixel drawings are enlarged without blurring them.
fn resize(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let grows = w > img.width() || h > img.height();
    imageops::resize(img, w.max(1), h.max(1), if grows { imageops::FilterType::Nearest } else { imageops::FilterType::Lanczos3 })
}

/// The whole image inside a square, as PNG. For the mods' drawings.
pub fn thumbnail(raw: &[u8], side: u32) -> Result<Vec<u8>> {
    let img = decode(raw)?.to_rgba8();
    let most = img.width().max(img.height()).max(1);
    let small = resize(&img, img.width() * side / most, img.height() * side / most);
    let mut out = RgbaImage::new(side, side);
    imageops::overlay(&mut out, &small, i64::from(side - small.width()) / 2, i64::from(side - small.height()) / 2);
    png(&out)
}

/// The center of the image, cropped to a square, as PNG. For a server's icon, which is shown small
/// and must not have empty borders.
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
    fn outside_images_end_up_square() {
        let mut wide = RgbaImage::from_pixel(200, 100, Rgba([10, 20, 30, 255]));
        wide.put_pixel(100, 50, Rgba([200, 0, 0, 255]));
        let raw = png(&wide).unwrap();
        let small = image::load_from_memory(&thumbnail(&raw, 64).unwrap()).unwrap().to_rgba8();
        assert_eq!((small.dimensions(), small.get_pixel(0, 0)[3], small.get_pixel(32, 32)[3]), ((64, 64), 0, 255));
        let cut = image::load_from_memory(&square(&raw, 64).unwrap()).unwrap().to_rgba8();
        assert_eq!((cut.dimensions(), cut.get_pixel(0, 0)[3]), ((64, 64), 255));
        assert!(thumbnail(b"it is not an image", 64).is_err());
    }

    #[test]
    fn a_missing_icon_falls_back_to_the_fire() {
        let fire = server_icon(Flame::Soul);
        for odd in [Icon::Fire, Icon::Drawing("does not exist".into()), Icon::Picture(3)] {
            assert_eq!(icon(&odd, Flame::Soul, Some(b"broken")), fire, "{odd:?}");
        }
        for d in &DRAWINGS {
            assert_ne!(icon(&Icon::Drawing(d.id.into()), Flame::Soul, None), fire, "{}", d.id);
        }
    }
}
