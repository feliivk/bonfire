//! The landscapes where each server camps, in pixels. The camp is always the same, at night and
//! with the fire in the same spot: what surrounds it changes.

use crate::art::{FLAME, Flame, Rgb, flame_sheet, hash, logs, mix, noise, put, rgb};
use i18n::t;
use image::{RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

/// Where each server camps.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Land {
    #[default]
    Forest,
    Snow,
    Desert,
    Coast,
    Blossom,
    Cave,
}

impl Land {
    pub const ALL: [Land; 6] = [Land::Forest, Land::Snow, Land::Desert, Land::Coast, Land::Blossom, Land::Cave];

    pub fn id(self) -> &'static str {
        match self {
            Land::Forest => "bosque",
            Land::Snow => "nieve",
            Land::Desert => "desierto",
            Land::Coast => "costa",
            Land::Blossom => "cerezos",
            Land::Cave => "cueva",
        }
    }

    pub fn from_id(id: &str) -> Option<Land> {
        Land::ALL.into_iter().find(|l| l.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Land::Forest => t!("Forest"),
            Land::Snow => t!("Snow"),
            Land::Desert => t!("Desert"),
            Land::Coast => t!("Coast"),
            Land::Blossom => t!("Cherry trees"),
            Land::Cave => t!("Cave"),
        }
    }
}

/// One that is not known is from a newer bonfire: it camps in the forest.
impl From<String> for Land {
    fn from(id: String) -> Land {
        Land::from_id(&id).unwrap_or_default()
    }
}

impl From<Land> for String {
    fn from(land: Land) -> String {
        land.id().into()
    }
}

pub const SCENE: (u32, u32) = (960, 84);
const W: i32 = SCENE.0 as i32;
const H: i32 = SCENE.1 as i32;
/// Where the logs rest in the scene.
pub const HEARTH: (i32, i32) = (480, 67);
/// What is in the center is placed counting from here. The sides, which only show in a wide window,
/// stretch without moving it.
const EDGE: i32 = 240;
/// The width of each stretch where what falls at random is spread.
const STRETCH: i32 = 480;
/// The window background. At the very bottom, the ground always ends in it.
const PAGE: Rgb = rgb(0x0f2023);
const MOON: [Rgb; 2] = [rgb(0xf2edcf), rgb(0xc9cfae)];

/// The place, at night. `light` is the fire that lights it, if it is on.
pub fn scene(land: Land, light: Option<Flame>) -> RgbaImage {
    let mut img = RgbaImage::new(SCENE.0, SCENE.1);
    match land {
        Land::Forest => forest(&mut img),
        Land::Snow => snow(&mut img),
        Land::Desert => desert(&mut img),
        Land::Coast => coast(&mut img),
        Land::Blossom => cherries(&mut img),
        Land::Cave => cave(&mut img),
    }
    if let Some(light) = light {
        glow(&mut img, light);
    }
    logs(&mut img, HEARTH.0, HEARTH.1, light);
    img
}

/// What falls in front of everything, if anything does: a transparent sheet that repeats in all
/// four directions.
pub fn air(land: Land) -> Option<RgbaImage> {
    let mut img = RgbaImage::new(SCENE.0, SCENE.1);
    let (each, near, far, dim) = match land {
        Land::Snow => (95, rgb(0xc4dade), rgb(0x6d8f9d), rgb(0x2b4553)),
        Land::Blossom => (34, rgb(0xc58ba2), rgb(0x9a6680), rgb(0x4a3a4e)),
        _ => return None,
    };
    for (i, start, salt) in scattered(each) {
        let x = (EDGE + start + (hash(i, 8, 83 + salt) * STRETCH as f32) as i32).rem_euclid(W);
        let y = (hash(i, 9, 83 + salt) * H as f32) as i32;
        // In front of the server name, they are barely visible.
        let tone = if x < HEARTH.0 - 25 {
            dim
        } else if hash(i, 10, 83 + salt) > 0.7 {
            near
        } else {
            far
        };
        put(&mut img, x, y, tone);
        if land == Land::Blossom {
            put(&mut img, (x + 1) % W, (y + i % 2) % H, tone);
        }
    }
    Some(img)
}

/// A landscape in small, for choosing it. It starts at the fire and carries on toward the moon,
/// which is where each one is recognized even if cut off on the right.
pub fn postcard(land: Land, light: Flame) -> RgbaImage {
    const BEFORE: i32 = 18;
    let mut img = scene(land, Some(light));
    let sheet = flame_sheet(light, 0.9, FLAME);
    let one = imageops::crop_imm(&sheet, FLAME.0 * 3, 0, FLAME.0, FLAME.1);
    imageops::overlay(&mut img, &*one, i64::from(HEARTH.0 - 13), i64::from(HEARTH.1 - 37));
    imageops::crop_imm(&img, (HEARTH.0 - BEFORE) as u32, 0, 240, SCENE.1).to_image()
}

// ── Common pieces ───────────────────────────────────────────────

/// Spreads `each` things over every stretch: which one it is, where its stretch starts and what to
/// add randomly so they do not all come out the same.
fn scattered(each: i32) -> impl Iterator<Item = (i32, i32, u32)> {
    [(0, 0), (-STRETCH, 500), (STRETCH, 900)].into_iter().flat_map(move |(start, salt)| (0..each).map(move |i| (i, start, salt)))
}

/// Turns a level with decimals into a whole one with a dot pattern.
fn dither(level: f32, x: i32, y: i32) -> usize {
    const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let limit = (f32::from(BAYER[y.rem_euclid(4) as usize][x.rem_euclid(4) as usize]) + 0.5) / 16.0;
    level.floor() as usize + usize::from(level.fract() > limit)
}

/// The tone for that height on a scale, with its pattern.
fn shade(tones: &[Rgb], level: f32, x: i32, y: i32) -> Rgb {
    tones[dither(level.max(0.0), x, y).min(tones.len() - 1)]
}

/// Tints what is already at a point.
fn tint(img: &mut RgbaImage, x: i32, y: i32, tone: Rgb, amount: f32) {
    if (0..W).contains(&x) && (0..H).contains(&y) {
        let [r, g, b, _] = img.get_pixel(x as u32, y as u32).0;
        put(img, x, y, mix([r, g, b], tone, amount));
    }
}

/// Everything below a line. `paint` also receives its height.
fn fill(img: &mut RgbaImage, top: impl Fn(i32) -> i32, paint: impl Fn(i32, i32, i32) -> Rgb) {
    for x in 0..W {
        let top = top(x);
        (top.max(0)..H).for_each(|y| put(img, x, y, paint(x, y, top)));
    }
}

fn sky(img: &mut RgbaImage, tones: &[Rgb; 5]) {
    for y in 0..H {
        for x in 0..W {
            put(img, x, y, shade(tones, y as f32 / 46.0 * 4.0, x, y));
        }
    }
}

/// `tones`: the barely visible one, the shining one and the usual one.
fn stars(img: &mut RgbaImage, each: i32, tones: [Rgb; 3]) {
    for (i, start, salt) in scattered(each) {
        let (x, y) =
            (EDGE + start + (hash(i, 1, 41 + salt) * STRETCH as f32) as i32, (hash(i, 2, 41 + salt).powf(1.3) * 40.0) as i32);
        // The server name goes on the left: there, they are barely visible.
        let tone = if x < HEARTH.0 - 25 && y < 30 {
            tones[0]
        } else if hash(i, 3, 41 + salt) > 0.75 {
            tones[1]
        } else {
            tones[2]
        };
        put(img, x, y, tone);
    }
}

/// A crescent moon to the right of the fire.
fn crescent(img: &mut RgbaImage) {
    for y in -6..=6i32 {
        for x in -6..=6i32 {
            let (full, bite) = (x * x + y * y, (x + 3) * (x + 3) + (y + 1) * (y + 1));
            if full <= 38 && bite > 34 {
                put(img, HEARTH.0 + 51 + x, 12 + y, MOON[usize::from(full > 26)]);
            }
        }
    }
}

/// Where the ground starts in each column.
fn shore(x: i32) -> i32 {
    60 - (noise((x - EDGE) as f32 * 0.05, 0.5, 9, 71) * 4.0) as i32
}

/// The ground, from the nearest tone to the farthest.
fn ground(img: &mut RgbaImage, tones: &[Rgb]) {
    let reach = tones.len() as f32 - 1.3;
    fill(img, shore, |x, y, edge| {
        let far = 1.0 - (y - edge) as f32 / (H - edge) as f32;
        let level = far * reach + noise((x - EDGE) as f32 * 0.09, y as f32 * 0.3, 90, 72) * 0.7 - 0.2;
        shade(tones, level, x, y)
    });
}

/// What lies loose on the ground.
fn litter(img: &mut RgbaImage, each: i32, mut lay: impl FnMut(&mut RgbaImage, i32, i32, i32)) {
    for (i, start, salt) in scattered(each) {
        let x = EDGE + start + (hash(i, 6, 73 + salt) * STRETCH as f32) as i32;
        lay(img, x, 62 + (hash(i, 7, 73 + salt) * 22.0) as i32, i);
    }
}

/// One dot out of every `step`, moved randomly, if it leaves the clearing free.
fn planted(step: i32, gap: i32, seed: u32) -> impl Iterator<Item = (i32, i32, i32)> {
    (-EDGE / step - 1..=(W - EDGE) / step).filter_map(move |i| {
        let x = EDGE + i * step + (hash(i, 4, seed) * step as f32) as i32;
        let away = (x - HEARTH.0).abs();
        (away >= gap).then_some((i, x, away))
    })
}

fn tent(img: &mut RgbaImage, x: i32, foot: i32) {
    let (canvas, shade, dark, pole) = (rgb(0x5f6a4f), rgb(0x434e40), rgb(0x141d1d), rgb(0x8a7350));
    for i in 0..18 {
        let y = foot - 17 + i;
        for dx in -i..=i / 3 {
            put(img, x + dx, y, canvas);
        }
        for dx in i / 3..=i / 3 + 13 - i / 5 {
            put(img, x + dx, y, shade);
        }
        // The entrance faces the fire.
        for dx in -(i * 2 / 3)..=-(i / 4) {
            if i > 5 {
                put(img, x + dx, y, dark);
            }
        }
    }
    put(img, x, foot - 18, pole);
    put(img, x + 13, foot - 18, pole);
}

/// The server name goes on the left: there the drawing dims a bit.
fn hush(img: &mut RgbaImage) {
    for x in 0..HEARTH.0 - 60 {
        let amount = ((HEARTH.0 - 60 - x) as f32 / 50.0).min(1.0) * 0.42;
        for y in 0..64 {
            tint(img, x, y, rgb(0x0d1a22), amount * (1.0 - (y - 48).max(0) as f32 / 16.0));
        }
    }
}

/// Lights up what is already drawn, more the closer to the fire.
fn glow(img: &mut RgbaImage, light: Flame) {
    let [_, body, heart, _] = light.tones();
    for (px, py, pixel) in img.enumerate_pixels_mut() {
        let (x, y) = (px as i32, py as i32);
        let dx = (x - HEARTH.0) as f32;
        let floor = y >= 60;
        let far =
            if floor { (dx / 92.0).hypot((y - HEARTH.1 - 2) as f32 / 17.0) } else { (dx / 120.0).hypot((y - 52) as f32 / 44.0) };
        // Flat rings with a dotted edge: with a full pattern, the ground shimmers.
        let level = ((1.0 - far) * if floor { 4.0 } else { 2.2 }).max(0.0);
        let level = dither(level.floor() + ((level.fract() - 0.32) / 0.36).clamp(0.0, 1.0), x, y);
        let [r, g, b, _] = pixel.0;
        let (tone, amount) = if floor {
            (if level > 2 { heart } else { body }, [0.0, 0.10, 0.20, 0.30, 0.42][level.min(4)])
        } else {
            (body, [0.0, 0.05, 0.11, 0.17, 0.17][level.min(4)])
        };
        let [r, g, b] = mix([r, g, b], tone, amount);
        pixel.0 = [r, g, b, 255];
    }
}

// ── Forest ──────────────────────────────────────────────────────

fn forest(img: &mut RgbaImage) {
    sky(img, &[0x0d1821, 0x101f29, 0x142831, 0x193339, 0x1f3f42].map(rgb));
    stars(img, 110, [0x263d46, 0xdfe9d8, 0x56737a].map(rgb));
    crescent(img);
    // From far to near: each row is taller, darker and leaves more room.
    let rows = [
        (rgb(0x1a3437), 5, 7.0, 6.0, 47, 0, 61),
        (rgb(0x142a2e), 8, 14.0, 9.0, 54, 26, 62),
        (rgb(0x0f2024), 13, 25.0, 11.0, 61, 62, 63),
        (rgb(0x0a171a), 21, 41.0, 14.0, 70, 108, 64),
    ];
    for (tone, step, tall, extra, foot, gap, seed) in rows {
        if gap == 0 {
            fill(img, |x| foot - (noise((x - EDGE) as f32 * 0.03, 0.5, 9, seed) * 9.0) as i32, |_, _, _| tone);
        }
        for (i, x, away) in planted(step, gap, seed) {
            pine(img, x, foot + 2, grown(tall + hash(i, 5, seed) * extra, away - gap), tone, None);
        }
    }
    ground(img, &[PAGE, rgb(0x142a2b), rgb(0x193331)]);
    litter(img, 260, |img, x, y, _| {
        put(img, x, y, rgb(0x22423b));
        put(img, x, y - 1, rgb(0x1c3835));
    });
    tent(img, HEARTH.0 + 118, 67);
}

/// Those at the edge of the clearing are shorter, so it can breathe.
fn grown(tall: f32, away: i32) -> i32 {
    (tall * ((away as f32 / 60.0).min(1.0) * 0.4 + 0.6)) as i32
}

/// `white` is the snow that stays on the branches, in shade and in moonlight.
fn pine(img: &mut RgbaImage, x: i32, foot: i32, tall: i32, tone: Rgb, white: Option<[Rgb; 2]>) {
    let mut above = -1;
    for i in 0..tall {
        // The branches spread out and draw in by tiers.
        let half = if i < 2 { 0 } else { (i as f32 * 0.24 + ((i % 5) as f32 - 2.0) * 0.55).max(1.0) as i32 };
        for dx in -half..=half {
            let bare = dx.abs() > above;
            let tone = white.filter(|_| bare).map_or(tone, |w| w[usize::from(dx >= 0)]);
            put(img, x + dx, foot - tall + i, tone);
        }
        above = half;
    }
}

// ── Snow ────────────────────────────────────────────────────────

fn snow(img: &mut RgbaImage) {
    sky(img, &[0x0b1722, 0x0e1f2d, 0x122939, 0x183547, 0x1f4254].map(rgb));
    stars(img, 100, [0x233b4a, 0xe2eef0, 0x5c7c8b].map(rgb));
    aurora(img);
    crescent(img);
    peaks(img, 74, 30.0, 52, 81, [0x1a2f3e, 0x21394a, 0x34505f, 0x4a6a7a].map(rgb));
    let rows = [
        (rgb(0x1c3543), 9, 12.0, 8.0, 54, 20, 62, [rgb(0x31505f), rgb(0x47697a)]),
        (rgb(0x132732), 14, 23.0, 11.0, 61, 60, 63, [rgb(0x3a5a6a), rgb(0x5b7f90)]),
        (rgb(0x0c1a22), 23, 38.0, 14.0, 70, 106, 64, [rgb(0x32505f), rgb(0x54788a)]),
    ];
    for (tone, step, tall, extra, foot, gap, seed, white) in rows {
        for (i, x, away) in planted(step, gap, seed) {
            pine(img, x, foot + 2, grown(tall + hash(i, 5, seed) * extra, away - gap), tone, Some(white));
        }
    }
    ground(img, &[PAGE, rgb(0x1a3540), rgb(0x284956), rgb(0x395e6c), rgb(0x4b7382)]);
    litter(img, 90, |img, x, y, i| {
        let wide = 2 + i % 4;
        (0..wide).for_each(|dx| tint(img, x + dx, y, rgb(0x9fc3cc), 0.22));
    });
    tent(img, HEARTH.0 + 118, 67);
    for i in 0..15 {
        put(img, HEARTH.0 + 118 - i, 50 + i, rgb(if i % 4 == 3 { 0x7fa0ac } else { 0xa9c6cd }));
    }
    (0..14).for_each(|dx| put(img, HEARTH.0 + 118 + dx, 49, rgb(0xa9c6cd)));
    hush(img);
}

/// Curtains of light behind the mountains.
fn aurora(img: &mut RgbaImage) {
    for x in 0..W {
        let along = x as f32;
        // Over the server name, barely a glimmer.
        let side = ((x - HEARTH.0 + 90) as f32 / 90.0).clamp(0.25, 1.0);
        for k in 0..2 {
            let turn = k as f32;
            let foot = 27.0 + turn * 7.0 + (along * 0.017 + turn * 2.4).sin() * 6.0 + noise(along * 0.04, turn, 9, 91) * 5.0;
            let tall = 13.0 + noise(along * 0.13, turn, 9, 92) * 13.0;
            let ray = 0.4 + 0.6 * noise(along * 0.33, turn + 3.0, 9, 93);
            for y in (foot - tall) as i32..foot as i32 {
                let up = (foot - y as f32) / tall;
                let tone = mix(rgb(0x3fae8c), rgb(0x5a62b8), (up * 1.3).min(1.0));
                let level = dither((1.0 - up).powf(1.2) * ray * side * 3.6, x, y);
                tint(img, x, y, tone, [0.0, 0.14, 0.27, 0.4, 0.4][level.min(4)]);
            }
        }
    }
}

/// A mountain range. `tones`: the rock and the snow, in shade and in moonlight.
fn peaks(img: &mut RgbaImage, step: i32, tall: f32, foot: i32, seed: u32, tones: [Rgb; 4]) {
    let tops: Vec<(i32, f32)> = (-1..=W / step + 1)
        .map(|i| (i * step + (hash(i, 1, seed) * step as f32 * 0.7) as i32, tall * (0.55 + 0.45 * hash(i, 2, seed))))
        .collect();
    for x in 0..W {
        let rough = noise(x as f32 * 0.3, 0.5, 9, seed) * 3.0;
        let over = |&(at, tall): &(i32, f32)| tall - (x - at).abs() as f32 * 0.78 - rough;
        let Some(&(at, tall)) = tops.iter().max_by(|a, b| over(a).total_cmp(&over(b))) else { return };
        let top = foot - over(&(at, tall)).max(2.0) as i32;
        for y in top..H {
            let lit = usize::from(x - at > (y - top) / 3 - 1);
            let line = tall * (0.34 + noise(x as f32 * 0.4, y as f32 * 0.25, 90, seed + 1) * 0.34);
            put(img, x, y, tones[lit + if ((y - foot) as f32 + tall) < line { 2 } else { 0 }]);
        }
    }
}

// ── Desert ──────────────────────────────────────────────────────

fn desert(img: &mut RgbaImage) {
    sky(img, &[0x0e1822, 0x161d2e, 0x212539, 0x302e43, 0x44394a].map(rgb));
    stars(img, 150, [0x2c3447, 0xf0e8d8, 0x6d7084].map(rgb));
    // The Milky Way crosses above the fire.
    for i in 0..620 {
        let along = hash(i, 1, 55);
        let off = (hash(i, 2, 55) + hash(i, 3, 55) + hash(i, 4, 55) - 1.5) * 15.0;
        let (x, y) = (HEARTH.0 - 46 + (along * 330.0) as i32, (36.0 - along * 46.0 + off) as i32);
        if y < 38 {
            tint(img, x, y, rgb(if i % 9 == 0 { 0xe6dfd8 } else { 0x8a86a0 }), if i % 9 == 0 { 0.7 } else { 0.32 });
        }
    }
    crescent(img);
    let far = [rgb(0x35324a), rgb(0x423b50)];
    let near = [rgb(0x2b2a3c), rgb(0x3b3444)];
    for (dx, half, tall, foot, tones) in [
        (-300, 26, 15, 52, far),
        (-196, 17, 19, 52, far),
        (-70, 13, 15, 52, far),
        (-38, 5, 10, 52, far),
        (92, 21, 17, 52, far),
        (240, 14, 20, 52, far),
        (330, 30, 13, 52, far),
        (-248, 24, 21, 56, near),
        (-118, 15, 20, 56, near),
        (176, 25, 23, 56, near),
        (398, 20, 22, 56, near),
        (-410, 22, 24, 56, near),
    ] {
        mesa(img, HEARTH.0 + dx, half, tall, foot, tones);
    }
    dunes(img, 122, 9.0, 56, 0.35, [rgb(0x2f2c33), rgb(0x40383a)]);
    dunes(img, 164, 10.0, 62, 0.8, [rgb(0x2a2a2d), rgb(0x3d3734)]);
    ground(img, &[PAGE, rgb(0x1c2627), rgb(0x2c2d2a), rgb(0x3d362f), rgb(0x4e4337)]);
    litter(img, 120, |img, x, y, i| {
        // The ripples the wind leaves.
        (0..4 + i % 6).for_each(|dx| tint(img, x + dx, y + dx / 4, rgb(0xb39a78), 0.16));
    });
    for (dx, foot, tall) in [
        (-64, 62, 21),
        (71, 61, 14),
        (-148, 66, 31),
        (166, 65, 27),
        (-232, 70, 38),
        (226, 71, 37),
        (-330, 66, 28),
        (322, 66, 30),
        (-420, 71, 39),
        (412, 70, 36),
    ] {
        cactus(img, HEARTH.0 + dx, foot, tall);
    }
    tent(img, HEARTH.0 + 118, 67);
    hush(img);
}

/// A butte with straight walls and a flat top. `tones`: in shade and in moonlight.
fn mesa(img: &mut RgbaImage, x: i32, half: i32, tall: i32, foot: i32, tones: [Rgb; 2]) {
    for i in 0..tall + 10 {
        let y = foot - tall + i;
        // The walls drop sheer to mid height and the rubble slope starts there.
        let slope = (i - tall * 11 / 20).max(0);
        let bite = |side: i32| if i < 2 { 1 } else { (hash(y / 3, side, 57 + x as u32) * 2.0) as i32 };
        let (from, to) = (x - half - slope * 3 / 2 + bite(1), x + half + slope * 3 / 2 - bite(2));
        let corner = x + half / 3 + bite(3) + slope / 2;
        for px in from..=to {
            let tone = tones[usize::from(px > corner)];
            let layer = i % 7 == 5 && hash(px / 4, y, 58) > 0.45;
            put(img, px, y, if layer { mix(tone, PAGE, 0.2) } else { tone });
        }
    }
}

/// Dunes: they rise slowly and drop sharply on the moon's side.
fn dunes(img: &mut RgbaImage, wide: i32, tall: f32, foot: i32, phase: f32, tones: [Rgb; 2]) {
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let wave = |x: i32| {
        let bent = x as f32 + noise(x as f32 * 0.011, 0.5, 9, 59) * 60.0;
        (bent / wide as f32 + phase).rem_euclid(1.0)
    };
    let height = |x: i32| {
        let s = wave(x);
        tall * if s < 0.68 { ease(s / 0.68) } else { ease((1.0 - s) / 0.32) }
    };
    for x in 0..W {
        let top = foot - height(x) as i32;
        for y in top..H {
            // The crest runs to the left as it descends.
            let lit = wave(x) > 0.68 - (y - top) as f32 * 0.012;
            let edge = y == top && lit;
            put(img, x, y, if edge { mix(tones[1], rgb(0xb39a78), 0.25) } else { tones[usize::from(lit)] });
        }
    }
}

fn cactus(img: &mut RgbaImage, x: i32, foot: i32, tall: i32) {
    let (skin, rib, edge) = (rgb(0x1f3b34), rgb(0x152a27), rgb(0x3d6554));
    let mut post = |x: i32, from: i32, to: i32, wide: i32| {
        for y in to..=from {
            for dx in 0..wide {
                let round = y == to && (dx == 0 || dx == wide - 1) && wide > 2;
                if !round {
                    put(
                        img,
                        x + dx,
                        y,
                        if dx == wide - 1 {
                            edge
                        } else if dx == 1 && wide > 3 {
                            rib
                        } else {
                            skin
                        },
                    );
                }
            }
        }
    };
    let wide = if tall > 24 { 5 } else { 4 };
    post(x, foot, foot - tall, wide);
    let (low, high) = (foot - tall * 2 / 5, foot - tall * 11 / 20);
    // One arm on each side, at different heights.
    post(x + wide, low, low - 1, 3);
    post(x + wide + 2, low - 2, low - tall / 3, 3);
    if tall > 17 {
        post(x - 3, high, high - 1, 3);
        post(x - 5, high - 1, high - tall / 4, 3);
    }
}

// ── Coast ───────────────────────────────────────────────────────

/// How far down the sky goes.
const SEA: i32 = 43;

fn coast(img: &mut RgbaImage) {
    sky(img, &[0x0c1822, 0x0f222f, 0x142d3d, 0x1b3b4d, 0x264d5e].map(rgb));
    stars(img, 105, [0x243d4a, 0xe6eee0, 0x5a7a86].map(rgb));
    let moon = (HEARTH.0 + 58, 18);
    for y in -8..=8i32 {
        for x in -8..=8i32 {
            let far = x * x + y * y;
            let mark = [(-3, -2, 5), (2, 3, 4), (3, -4, 2)].iter().any(|(a, b, r)| (x - a).pow(2) + (y - b).pow(2) < *r);
            if far <= 68 {
                put(img, moon.0 + x, moon.1 + y, MOON[usize::from(far > 52 || mark)]);
            } else if far <= 130 && dither(1.0 - far as f32 / 140.0 + 0.2, moon.0 + x, moon.1 + y) > 0 {
                tint(img, moon.0 + x, moon.1 + y, MOON[1], 0.12);
            }
        }
    }
    islands(img);
    for y in SEA..H {
        for x in 0..W {
            let near = (y - SEA) as f32 / 18.0;
            let swell = noise(x as f32 * 0.05, y as f32 * 0.5, 90, 95) * 0.9;
            put(img, x, y, shade(&[0x11303f, 0x153a49, 0x1a4554].map(rgb), near * 1.6 + swell - 0.4, x, y));
        }
    }
    for (i, start, salt) in scattered(120) {
        let y = SEA + 1 + (hash(i, 12, 96 + salt).powf(1.4) * 17.0) as i32;
        let x = EDGE + start + (hash(i, 11, 96 + salt) * STRETCH as f32) as i32;
        (0..1 + (y - SEA) / 3 + i % 3).for_each(|dx| tint(img, x + dx, y, rgb(0x6fa0a8), 0.28));
    }
    // The moon's path on the water.
    for y in SEA..62 {
        let half = 3 + (y - SEA) / 2;
        for dx in -half..=half {
            let chance = 0.78 - dx.abs() as f32 / half as f32 * 0.62;
            if hash((moon.0 + dx) / 2, y, 97) < chance && y % 2 == 1 {
                put(img, moon.0 + dx, y, if dx.abs() < half / 2 { MOON[1] } else { rgb(0x7f9f9a) });
            }
        }
    }
    ground(img, &[PAGE, rgb(0x1b2a2a), rgb(0x2b312d), rgb(0x3d3c33), rgb(0x504a3b)]);
    for x in 0..W {
        // The foam, as far as each wave reaches.
        let edge = shore(x);
        let foam = noise(x as f32 * 0.16, 0.5, 9, 98);
        if foam > 0.3 {
            tint(img, x, edge, rgb(0xb8d0cc), 0.62);
        }
        if foam > 0.62 {
            tint(img, x, edge + 1, rgb(0xb8d0cc), 0.32);
        }
        tint(img, x, edge + 2, PAGE, 0.3);
    }
    litter(img, 110, |img, x, y, i| tint(img, x, y, rgb(if i % 3 == 0 { 0xd8c9a4 } else { 0x0c1719 }), 0.35));
    for (dx, foot, tall, lean) in [
        (-74, 63, 37, 9),
        (-92, 65, 28, -12),
        (164, 66, 40, 13),
        (184, 68, 30, -9),
        (-206, 69, 47, 14),
        (-318, 67, 38, -13),
        (270, 70, 48, -15),
        (366, 67, 37, 12),
        (-430, 70, 46, 12),
        (440, 70, 45, -12),
    ] {
        palm(img, HEARTH.0 + dx, foot, tall, lean);
    }
    tent(img, HEARTH.0 + 118, 67);
    hush(img);
}

/// Land in the distance, with a lighthouse on.
fn islands(img: &mut RgbaImage) {
    let land = rgb(0x19343f);
    for (dx, half, tall) in [(-252, 74, 9.0), (-30, 40, 4.0), (222, 52, 10.0), (420, 80, 10.0)] {
        for x in -half..=half {
            let rise = (1.0 - (x as f32 / half as f32).powi(2)).max(0.0).sqrt();
            let top = SEA - (rise * tall * (0.65 + noise((dx + x) as f32 * 0.12, 0.5, 9, 99) * 0.5)) as i32;
            (top..SEA).for_each(|y| put(img, HEARTH.0 + dx + x, y, land));
        }
    }
    let (x, foot) = (HEARTH.0 + 209, SEA - 5);
    for (y, half) in (foot - 12..foot + 3).zip([1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2]) {
        for dx in -half..=half {
            let band = (y - foot + 12) / 3 % 2 == 0;
            let tone = rgb(if band { 0x8da3a4 } else { 0x7c4a45 });
            put(img, x + dx, y, if dx == half { tone } else { mix(tone, rgb(0x0f222f), 0.35) });
        }
    }
    let lamp = foot - 14;
    // A halo, and the beam that sweeps the sea.
    for dy in -7..=7i32 {
        for dx in -34..=7i32 {
            let near = 1.0 - (dx as f32).hypot(dy as f32) / 8.0;
            let beam = if dx < 0 && dy.abs() <= 1 - dx / 9 { 0.8 * (1.0 + dx as f32 / 35.0) } else { 0.0 };
            let level = dither(near.max(beam).max(0.0) * 1.9, x + dx, lamp + dy);
            tint(img, x + dx, lamp + dy, rgb(0xffe9b0), [0.0, 0.13, 0.26][level.min(2)]);
        }
    }
    (-2..=2).for_each(|dx| put(img, x + dx, lamp + 2, rgb(0x2a4650)));
    (-1..=1).for_each(|dx| put(img, x + dx, lamp + 1, rgb(0xffe9b0)));
    (-1..=1).for_each(|dx| put(img, x + dx, lamp, rgb(0xffe9b0)));
    (-1..=1).for_each(|dx| put(img, x + dx, lamp - 1, rgb(0x2a4650)));
    put(img, x, lamp - 2, rgb(0x2a4650));
}

fn palm(img: &mut RgbaImage, x: i32, foot: i32, tall: i32, lean: i32) {
    let (bark, ring, leaf, vein) = (rgb(0x33312a), rgb(0x232621), rgb(0x16342f), rgb(0x2c5a4a));
    let at = |up: f32| x + (lean as f32 * up.powf(1.7)) as i32;
    for i in 0..tall {
        let px = at(i as f32 / tall as f32);
        let tone = if i % 4 == 0 { ring } else { bark };
        put(img, px, foot - i, tone);
        put(img, px + 1, foot - i, if i % 4 == 0 { ring } else { mix(bark, rgb(0x8a7350), 0.35) });
        if i < 3 {
            put(img, px - 1, foot - i, ring);
        }
    }
    let (cx, cy) = (at(1.0), foot - tall);
    let long = tall as f32 * 0.42;
    // The leaves rise a little and bend under their weight.
    for (side, lift, drop, part) in [
        (-1.0, 5.0, 12.0, 0.85),
        (1.0, 5.0, 12.0, 0.85),
        (-1.0, 9.0, 5.0, 1.0),
        (1.0, 9.0, 5.0, 1.0),
        (-0.55, 12.0, 0.0, 0.9),
        (0.6, 12.0, 1.0, 0.9),
        (-0.8, 1.0, 15.0, 0.6),
        (0.8, 1.0, 15.0, 0.6),
    ] {
        let steps = (long * part * 2.0) as i32;
        for s in 0..=steps {
            let u = s as f32 / steps as f32;
            let px = cx as f32 + side * long * part * u;
            let py = cy as f32 - lift * (u * PI * 0.62).sin() * 0.8 + drop * u * u;
            put(img, px as i32, py as i32, if side > 0.0 && lift > 4.0 { vein } else { leaf });
            // The fringes hang more toward the middle of the leaf.
            let fringe = ((u * PI).sin() * 3.4) as i32;
            for d in 1..=fringe {
                if (px as i32 + d) % 2 == 0 || d == 1 {
                    put(img, px as i32, py as i32 + d, leaf);
                }
            }
        }
    }
    for (dx, dy) in [(-1, 1), (1, 2), (2, 1)] {
        put(img, cx + dx, cy + dy, rgb(0x4a3a2c));
    }
}

// ── Cherry trees ────────────────────────────────────────────────

fn cherries(img: &mut RgbaImage) {
    sky(img, &[0x0d1822, 0x151f2f, 0x20273b, 0x2e2f47, 0x413a55].map(rgb));
    stars(img, 95, [0x2b374a, 0xf0e6e8, 0x6c7088].map(rgb));
    crescent(img);
    for (foot, tall, grain, seed, tone) in [(51, 16.0, 0.022, 101, 0x35334e), (56, 12.0, 0.034, 102, 0x2a2b42)] {
        fill(img, |x| foot - (noise(x as f32 * grain, 0.5, 9, seed) * tall) as i32, |_, _, _| rgb(tone));
    }
    let rows = [
        (15, 17.0, 5.0, 57, 24, 105, [0x40324c, 0x584059, 0x725069], 0x2a2436),
        (31, 29.0, 7.0, 62, 60, 106, [0x4c3049, 0x744760, 0x9c647c], 0x2b1f2b),
        (52, 42.0, 9.0, 70, 112, 107, [0x3d2740, 0x633d56, 0x8c5a73], 0x21181f),
    ];
    for (step, tall, extra, foot, gap, seed, tones, bark) in rows {
        for (i, x, away) in planted(step, gap, seed) {
            cherry(
                img,
                x,
                foot,
                grown(tall + hash(i, 5, seed) * extra, away - gap),
                tones.map(rgb),
                rgb(bark),
                seed + i.rem_euclid(97) as u32 * 7,
            );
        }
    }
    ground(img, &[PAGE, rgb(0x172a2b), rgb(0x213434), rgb(0x2d3e3b)]);
    litter(img, 330, |img, x, y, i| {
        let tone = [0x6d4a60, 0x8a5c74, 0xb98098, 0x24403a][i as usize % 4];
        put(img, x, y, rgb(tone));
        if i % 5 == 0 {
            put(img, x + 1, y, rgb(tone));
        }
    });
    tent(img, HEARTH.0 + 118, 67);
    hush(img);
}

/// `tones`: the blossoms, from shade to moonlight.
fn cherry(img: &mut RgbaImage, x: i32, foot: i32, tall: i32, tones: [Rgb; 3], bark: Rgb, seed: u32) {
    let size = tall as f32;
    let (wide, crown) = (size * 0.5, foot as f32 - size * 0.66);
    for i in 0..tall * 3 / 5 {
        let up = i as f32 / size;
        let thick = if up < 0.08 { 2 } else { i32::from(tall > 24) };
        let bend = ((up * 5.0 + seed as f32).sin() * size * 0.05) as i32;
        (-thick / 2..=(thick + 1) / 2).for_each(|dx| put(img, x + bend + dx, foot - i, bark));
        // The branches come out at mid height.
        if up > 0.3 {
            let away = ((up - 0.3) * size * 0.7) as i32;
            put(img, x + bend - away, foot - i, bark);
            put(img, x + bend + away, foot - i, bark);
        }
    }
    let puffs: Vec<(f32, f32, f32)> = (0..9)
        .map(|i| {
            let turn = i as f32 / 9.0 * PI * 2.0 + hash(i, 1, seed) * 0.7;
            let far = if i % 3 == 0 { 0.25 } else { 0.72 };
            let r = size * (0.15 + hash(i, 2, seed) * 0.08);
            (x as f32 + turn.cos() * wide * far, crown + turn.sin() * size * 0.24 * far, r)
        })
        .collect();
    let reach = (wide * 1.3) as i32 + 2;
    for py in foot - tall - 2..foot - tall / 6 {
        for px in x - reach..=x + reach {
            let near = puffs.iter().map(|&(bx, by, r)| {
                let (dx, dy) = ((px as f32 - bx) / r, (py as f32 - by) / (r * 0.86));
                (dx.hypot(dy), dx * 0.45 - dy * 0.8)
            });
            let Some((far, light)) = near.min_by(|a, b| a.0.total_cmp(&b.0)) else { continue };
            if far + (hash(px, py, seed) - 0.5) * 0.4 > 1.0 {
                continue;
            }
            // The whole crown also has a dark side, underneath.
            let low = (py as f32 - crown) / (size * 0.4);
            let level = 1.05 + light * 0.95 - low * 0.55 + (hash(px / 2, py, seed + 1) - 0.5) * 0.7;
            put(img, px, py, shade(&tones, level, px, py));
        }
    }
}

// ── Cave ────────────────────────────────────────────────────────

fn cave(img: &mut RgbaImage) {
    let rock = [0x09131a, 0x0d1b24, 0x12252f, 0x182f3a, 0x1f3b46].map(rgb);
    for y in 0..H {
        for x in 0..W {
            let deep = 1.0 - (y as f32 - 40.0).abs() / 44.0;
            let (block, edge, slant) = boulder(x, y);
            // Each block gets the moon on its top right face.
            let level = 0.3 + deep * 1.3 + block * 0.9 + slant * 0.55 - if edge { 1.1 } else { 0.0 };
            put(img, x, y, shade(&rock, level, x, y));
        }
    }
    mouth(img);
    for (step, tall, extra, gap, seed, tones) in
        [(17, 7.0, 13.0, 0, 113, [0x122029, 0x1e333d]), (29, 14.0, 19.0, 66, 114, [0x0a141a, 0x182b34])]
    {
        for (i, x, _) in planted(step, gap, seed) {
            let hole = (x - HEARTH.0 - 58).abs() < 28;
            if !hole {
                spike(img, x, 0, 1, (tall + hash(i, 5, seed) * extra) as i32, 3 + i.rem_euclid(3), tones.map(rgb));
            }
        }
    }
    // Glowworms hanging from the ceiling.
    for (i, start, salt) in scattered(46) {
        let (x, y) = (
            EDGE + start + (hash(i, 1, 115 + salt) * STRETCH as f32) as i32,
            5 + (hash(i, 2, 115 + salt).powf(1.5) * 26.0) as i32,
        );
        if (x - HEARTH.0 - 58).abs() > 26 && x > HEARTH.0 - 50 || y > 34 {
            (1..4).for_each(|up| tint(img, x, y - up, rgb(0x57b8a6), 0.2));
            put(img, x, y, rgb(if i % 3 == 0 { 0x9fe8d2 } else { 0x4fa796 }));
        }
    }
    for (i, x, _) in planted(23, 34, 116) {
        spike(img, x, 60, -1, 5 + (hash(i, 5, 116) * 12.0) as i32, 3, [rgb(0x142731), rgb(0x233c47)]);
    }
    ground(img, &[PAGE, rgb(0x15282e), rgb(0x1d353c), rgb(0x28444c)]);
    litter(img, 110, |img, x, y, i| {
        (0..1 + i % 3).for_each(|dx| put(img, x + dx, y, rgb(0x2f4a52)));
        (0..1 + i % 3).for_each(|dx| put(img, x + dx, y + 1, rgb(0x101f25)));
    });
    let violet = [0x4a3a86, 0x8468d0, 0xcbb6ff].map(rgb);
    let aqua = [0x1f6470, 0x3fa3aa, 0xa8f0e6].map(rgb);
    for (dx, foot, size, tones) in [
        (-47, 61, 12, violet),
        (44, 60, 9, aqua),
        (-142, 66, 19, aqua),
        (168, 66, 20, violet),
        (-226, 68, 23, violet),
        (246, 68, 17, aqua),
        (-320, 66, 16, aqua),
        (330, 67, 22, violet),
        (-404, 69, 22, violet),
        (420, 68, 18, aqua),
    ] {
        crystals(img, HEARTH.0 + dx, foot, size, tones);
    }
    tent(img, HEARTH.0 + 118, 67);
    hush(img);
}

/// Which rock block a point falls in: its tone, whether it is a crack and which way it faces.
fn boulder(x: i32, y: i32) -> (f32, bool, f32) {
    let (wide, high) = (30, 17);
    let mut near = [(f32::MAX, 0, 0, 0.0); 2];
    for cy in y / high - 1..=y / high + 1 {
        for cx in x / wide - 1..=x / wide + 1 {
            let (px, py) = ((cx as f32 + hash(cx, cy, 111)) * wide as f32, (cy as f32 + hash(cx, cy, 112)) * high as f32);
            let (dx, dy) = ((x as f32 - px) / wide as f32, (y as f32 - py) / high as f32);
            let one = (dx.hypot(dy), cx, cy, dx * 0.6 - dy);
            if one.0 < near[0].0 {
                near = [one, near[0]];
            } else if one.0 < near[1].0 {
                near[1] = one;
            }
        }
    }
    let [(first, cx, cy, slant), (second, ..)] = near;
    (hash(cx, cy, 113), second - first < 0.045, slant)
}

/// A hole in the ceiling through which the night shows and the moon comes in.
fn mouth(img: &mut RgbaImage) {
    let (cx, night) = (HEARTH.0 + 56, [0x101f2b, 0x182f3d, 0x234453].map(rgb));
    for y in 0..60 {
        // The light falls slanted toward the tent.
        let (from, to) = (cx - 17 + y / 4, cx + 15 + y * 3 / 5);
        for x in from..=to {
            let edge = (x - from).min(to - x) as f32 / 7.0;
            let level = dither(edge.min(1.0) * (1.6 - y as f32 / 60.0), x, y);
            tint(img, x, y, rgb(0x8fb8b4), [0.0, 0.09, 0.16][level.min(2)]);
        }
    }
    for y in 0..19 {
        for x in -27..=27i32 {
            let rough = noise((x + 40) as f32 * 0.2, y as f32 * 0.22, 90, 117) * 0.3;
            let far = (x as f32 / 24.0).hypot((y + 2) as f32 / 17.0) + rough;
            if far < 1.0 {
                put(img, cx + x, y, shade(&night, y as f32 / 9.0, cx + x, y));
            } else if far < 1.16 {
                put(img, cx + x, y, rgb(0x2f4d58));
            }
        }
    }
    for (dx, y) in [(-12, 3), (-8, 9), (9, 2), (13, 6), (-2, 12), (-15, 7)] {
        put(img, cx + dx, y, rgb(0xb9ccc8));
    }
    for y in -5..=5i32 {
        for x in -5..=5i32 {
            if x * x + y * y <= 26 && (x + 3).pow(2) + (y + 1).pow(2) > 21 {
                put(img, cx + 3 + x, 6 + y, MOON[usize::from(x * x + y * y > 18)]);
            }
        }
    }
}

/// A point of rock that hangs (`way` 1) or rises (`way` -1).
fn spike(img: &mut RgbaImage, x: i32, from: i32, way: i32, long: i32, wide: i32, tones: [Rgb; 2]) {
    for i in 0..long {
        let half = ((1.0 - i as f32 / long as f32).powf(0.75) * wide as f32).round() as i32;
        for dx in -half..=half {
            put(img, x + dx, from + i * way, tones[usize::from(dx == half && half > 0)]);
        }
    }
}

/// A cluster of crystals. `tones`: the dark face, the light one and the edge.
fn crystals(img: &mut RgbaImage, x: i32, foot: i32, size: i32, tones: [Rgb; 3]) {
    let halo = size as f32 * 1.35;
    for y in foot - size * 3 / 2..=foot + 3 {
        for px in x - size * 3 / 2..=x + size * 3 / 2 {
            let far = ((px - x) as f32).hypot((y - foot + size / 2) as f32) / halo;
            let level = dither((1.0 - far).max(0.0) * 2.2, px, y);
            tint(img, px, y, tones[1], [0.0, 0.1, 0.2, 0.2][level.min(3)]);
        }
    }
    let thick = size / 5 + 1;
    // The back ones first; the tallest, in front of all.
    for (side, part, lean) in [(-2, 0.42, 0.55), (2, 0.5, 0.5), (-1, 0.68, 0.24), (1, 0.6, 0.28), (0, 1.0, 0.04)] {
        let long = (size as f32 * part) as i32 + (hash(side, x, 118) * 3.0) as i32;
        let wide = if side == 0 { thick + 1 } else { thick };
        for i in 0..long {
            let middle = (x + side * thick * 3 / 4) as f32 + i as f32 * lean * side.signum() as f32;
            // The tip is sharpened on both sides.
            let half = (wide as f32 / 2.0).min((long - i) as f32 * 0.6);
            let (from, to) = ((middle - half).round() as i32, (middle + half).round() as i32);
            for px in from..to.max(from + 1) {
                let across = (px - from) as f32 / (to - from).max(1) as f32;
                let tone = if i == long - 1 || side == 0 && px == to - 1 && i > 2 {
                    tones[2]
                } else if across >= 0.45 {
                    tones[1]
                } else {
                    tones[0]
                };
                put(img, px, foot - i, tone);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::Range;

    fn light(tone: [u8; 4]) -> f32 {
        let [r, g, b, _] = tone.map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// The worst contrast of that area with the status text, in `--color-ink-2`. `shade` is how
    /// much the sky color covers it.
    fn worst(img: &RgbaImage, xs: Range<u32>, ys: Range<u32>, shade: f32) -> (f32, u32, u32) {
        let seen = |x: u32, y: u32| {
            let [r, g, b, _] = img.get_pixel(x, y).0;
            let [r, g, b] = mix([r, g, b], rgb(0x09141c), shade);
            light([r, g, b, 255])
        };
        let ink = light([0xbc, 0xcd, 0xc3, 255]) + 0.05;
        xs.flat_map(|x| ys.clone().map(move |y| (x, y)))
            .map(|(x, y)| {
                // A single star does not get in the way: what counts is the patch around it.
                let near = (0..16).map(|i| seen(x + i % 4, y + i / 4)).sum::<f32>() / 16.0;
                (ink / (near + 0.05), x, y)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
    }

    #[test]
    fn the_server_name_is_readable_on_any_landscape() {
        let left = HEARTH.0 as u32;
        for land in Land::ALL {
            for lit in [None, Some(Flame::Sun)] {
                let img = scene(land, lit);
                // Large, it goes over the sky; in the low strip, over the ground and with a shadow.
                for seen in [worst(&img, 0..left - 90, 6..46, 0.0), worst(&img, 0..left - 72, 28..66, 0.6)] {
                    assert!(seen.0 >= 4.5, "{}: {seen:?}", land.id());
                }
            }
        }
    }

    #[test]
    fn the_ground_ends_in_the_window_color() {
        for land in Land::ALL {
            let img = scene(land, Some(Flame::Sun));
            let same = (0..SCENE.0).filter(|&x| img.get_pixel(x, SCENE.1 - 1).0[..3] == PAGE).count();
            assert!(same * 4 > SCENE.0 as usize * 3, "{}: only {same}", land.id());
        }
    }

    #[test]
    fn an_unknown_landscape_is_the_forest() {
        let read = |text: &str| serde_json::from_str::<Land>(text).unwrap();
        assert_eq!((read("\"cueva\""), read("\"moon\"")), (Land::Cave, Land::Forest));
        for land in Land::ALL {
            assert_eq!(read(&serde_json::to_string(&land).unwrap()), land);
        }
    }

    #[test]
    fn the_postcard_has_the_fire_and_what_falls_is_transparent() {
        let card = postcard(Land::Coast, Flame::Soul);
        let without = scene(Land::Coast, Some(Flame::Soul));
        assert_eq!(card.get_pixel(76, 18), without.get_pixel(HEARTH.0 as u32 + 58, 18), "the moon");
        assert_ne!(card.get_pixel(18, 55), without.get_pixel(HEARTH.0 as u32, 55), "the flame");
        for land in Land::ALL {
            let clear = air(land).map(|a| a.pixels().filter(|p| p[3] == 0).count() * 100 / a.pixels().len());
            assert!(clear.is_none_or(|c| (90..100).contains(&c)), "{}: {clear:?}", land.id());
        }
    }
}
