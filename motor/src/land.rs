//! Los paisajes donde acampa cada servidor, en píxeles. El campamento es siempre
//! el mismo, de noche y con el fuego en el mismo sitio: cambia lo que lo rodea.

use crate::art::{FLAME, Flame, Rgb, flame_sheet, hash, logs, mix, noise, put, rgb};
use image::{RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

/// Dónde acampa cada servidor.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Land {
    #[default]
    Bosque,
    Nieve,
    Desierto,
    Costa,
    Cerezos,
    Cueva,
}

impl Land {
    pub const ALL: [Land; 6] = [Land::Bosque, Land::Nieve, Land::Desierto, Land::Costa, Land::Cerezos, Land::Cueva];

    pub fn id(self) -> &'static str {
        match self {
            Land::Bosque => "bosque",
            Land::Nieve => "nieve",
            Land::Desierto => "desierto",
            Land::Costa => "costa",
            Land::Cerezos => "cerezos",
            Land::Cueva => "cueva",
        }
    }

    pub fn from_id(id: &str) -> Option<Land> {
        Land::ALL.into_iter().find(|l| l.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Land::Bosque => "Bosque",
            Land::Nieve => "Nieve",
            Land::Desierto => "Desierto",
            Land::Costa => "Costa",
            Land::Cerezos => "Cerezos",
            Land::Cueva => "Cueva",
        }
    }
}

/// Uno que no se conoce es de un bonfire más nuevo: se acampa en el bosque.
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
/// Dónde se apoyan los leños en la escena.
pub const HEARTH: (i32, i32) = (480, 67);
/// Lo del centro se coloca contando desde aquí. Los lados, que solo se ven en
/// una ventana ancha, se alargan sin moverlo.
const EDGE: i32 = 240;
/// El ancho de cada tramo donde se reparte lo que cae al azar.
const STRETCH: i32 = 480;
/// El fondo de la ventana. Abajo del todo, el suelo acaba siempre en él.
const PAGE: Rgb = rgb(0x0f2023);
const MOON: [Rgb; 2] = [rgb(0xf2edcf), rgb(0xc9cfae)];

/// El sitio, de noche. `light` es el fuego que lo ilumina, si está encendido.
pub fn scene(land: Land, light: Option<Flame>) -> RgbaImage {
    let mut img = RgbaImage::new(SCENE.0, SCENE.1);
    match land {
        Land::Bosque => forest(&mut img),
        Land::Nieve => snow(&mut img),
        Land::Desierto => desert(&mut img),
        Land::Costa => coast(&mut img),
        Land::Cerezos => cherries(&mut img),
        Land::Cueva => cave(&mut img),
    }
    if let Some(light) = light {
        glow(&mut img, light);
    }
    logs(&mut img, HEARTH.0, HEARTH.1, light);
    img
}

/// Lo que cae por delante de todo, si cae algo: una hoja transparente que se
/// repite hacia los cuatro lados.
pub fn air(land: Land) -> Option<RgbaImage> {
    let mut img = RgbaImage::new(SCENE.0, SCENE.1);
    let (each, near, far, dim) = match land {
        Land::Nieve => (95, rgb(0xc4dade), rgb(0x6d8f9d), rgb(0x2b4553)),
        Land::Cerezos => (34, rgb(0xc58ba2), rgb(0x9a6680), rgb(0x4a3a4e)),
        _ => return None,
    };
    for (i, start, salt) in scattered(each) {
        let x = (EDGE + start + (hash(i, 8, 83 + salt) * STRETCH as f32) as i32).rem_euclid(W);
        let y = (hash(i, 9, 83 + salt) * H as f32) as i32;
        // Por delante del nombre del servidor, apenas se ven.
        let tone = if x < HEARTH.0 - 25 {
            dim
        } else if hash(i, 10, 83 + salt) > 0.7 {
            near
        } else {
            far
        };
        put(&mut img, x, y, tone);
        if land == Land::Cerezos {
            put(&mut img, (x + 1) % W, (y + i % 2) % H, tone);
        }
    }
    Some(img)
}

/// Un paisaje en pequeño, para elegirlo. Empieza en el fuego y sigue hacia la
/// luna, que es donde cada uno se reconoce aunque se corte por la derecha.
pub fn postcard(land: Land, light: Flame) -> RgbaImage {
    const BEFORE: i32 = 18;
    let mut img = scene(land, Some(light));
    let sheet = flame_sheet(light, 0.9, FLAME);
    let one = imageops::crop_imm(&sheet, FLAME.0 * 3, 0, FLAME.0, FLAME.1);
    imageops::overlay(&mut img, &*one, i64::from(HEARTH.0 - 13), i64::from(HEARTH.1 - 37));
    imageops::crop_imm(&img, (HEARTH.0 - BEFORE) as u32, 0, 240, SCENE.1).to_image()
}

// ── Piezas comunes ─────────────────────────────────────────────

/// Reparte `each` cosas en cada tramo: cuál es, dónde empieza su tramo y qué
/// sumar al azar para que no salgan todos iguales.
fn scattered(each: i32) -> impl Iterator<Item = (i32, i32, u32)> {
    [(0, 0), (-STRETCH, 500), (STRETCH, 900)].into_iter().flat_map(move |(start, salt)| (0..each).map(move |i| (i, start, salt)))
}

/// Convierte un nivel con decimales en uno entero con una trama de puntos.
fn dither(level: f32, x: i32, y: i32) -> usize {
    const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let limit = (f32::from(BAYER[y.rem_euclid(4) as usize][x.rem_euclid(4) as usize]) + 0.5) / 16.0;
    level.floor() as usize + usize::from(level.fract() > limit)
}

/// El tono que toca a esa altura de una escala, con su trama.
fn shade(tones: &[Rgb], level: f32, x: i32, y: i32) -> Rgb {
    tones[dither(level.max(0.0), x, y).min(tones.len() - 1)]
}

/// Tiñe lo que ya hay en un punto.
fn tint(img: &mut RgbaImage, x: i32, y: i32, tone: Rgb, amount: f32) {
    if (0..W).contains(&x) && (0..H).contains(&y) {
        let [r, g, b, _] = img.get_pixel(x as u32, y as u32).0;
        put(img, x, y, mix([r, g, b], tone, amount));
    }
}

/// Todo lo que queda por debajo de una línea. `paint` recibe también su altura.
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

/// `tones`: la que casi no se ve, la que brilla y la de siempre.
fn stars(img: &mut RgbaImage, each: i32, tones: [Rgb; 3]) {
    for (i, start, salt) in scattered(each) {
        let (x, y) =
            (EDGE + start + (hash(i, 1, 41 + salt) * STRETCH as f32) as i32, (hash(i, 2, 41 + salt).powf(1.3) * 40.0) as i32);
        // Sobre la izquierda va el nombre del servidor: ahí, apenas se ven.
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

/// Una luna creciente a la derecha del fuego.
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

/// Dónde empieza el suelo en cada columna.
fn shore(x: i32) -> i32 {
    60 - (noise((x - EDGE) as f32 * 0.05, 0.5, 9, 71) * 4.0) as i32
}

/// El suelo, del tono más cercano al más lejano.
fn ground(img: &mut RgbaImage, tones: &[Rgb]) {
    let reach = tones.len() as f32 - 1.3;
    fill(img, shore, |x, y, edge| {
        let far = 1.0 - (y - edge) as f32 / (H - edge) as f32;
        let level = far * reach + noise((x - EDGE) as f32 * 0.09, y as f32 * 0.3, 90, 72) * 0.7 - 0.2;
        shade(tones, level, x, y)
    });
}

/// Lo que hay suelto por el suelo.
fn litter(img: &mut RgbaImage, each: i32, mut lay: impl FnMut(&mut RgbaImage, i32, i32, i32)) {
    for (i, start, salt) in scattered(each) {
        let x = EDGE + start + (hash(i, 6, 73 + salt) * STRETCH as f32) as i32;
        lay(img, x, 62 + (hash(i, 7, 73 + salt) * 22.0) as i32, i);
    }
}

/// Un punto de cada `step`, movido al azar, si deja libre el claro.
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
        // La entrada mira al fuego.
        for dx in -(i * 2 / 3)..=-(i / 4) {
            if i > 5 {
                put(img, x + dx, y, dark);
            }
        }
    }
    put(img, x, foot - 18, pole);
    put(img, x + 13, foot - 18, pole);
}

/// Sobre la izquierda va el nombre del servidor: ahí el dibujo se apaga un poco.
fn hush(img: &mut RgbaImage) {
    for x in 0..HEARTH.0 - 60 {
        let amount = ((HEARTH.0 - 60 - x) as f32 / 50.0).min(1.0) * 0.42;
        for y in 0..64 {
            tint(img, x, y, rgb(0x0d1a22), amount * (1.0 - (y - 48).max(0) as f32 / 16.0));
        }
    }
}

/// Ilumina lo que ya está dibujado, más cuanto más cerca del fuego.
fn glow(img: &mut RgbaImage, light: Flame) {
    let [_, body, heart, _] = light.tones();
    for (px, py, pixel) in img.enumerate_pixels_mut() {
        let (x, y) = (px as i32, py as i32);
        let dx = (x - HEARTH.0) as f32;
        let floor = y >= 60;
        let far =
            if floor { (dx / 92.0).hypot((y - HEARTH.1 - 2) as f32 / 17.0) } else { (dx / 120.0).hypot((y - 52) as f32 / 44.0) };
        // Anillos planos con el borde punteado: con trama entera, el suelo vibra.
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

// ── Bosque ─────────────────────────────────────────────────────

fn forest(img: &mut RgbaImage) {
    sky(img, &[0x0d1821, 0x101f29, 0x142831, 0x193339, 0x1f3f42].map(rgb));
    stars(img, 110, [0x263d46, 0xdfe9d8, 0x56737a].map(rgb));
    crescent(img);
    // De lejos a cerca: cada fila es más alta, más oscura y deja más hueco.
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

/// Los del borde del claro son más bajos, para que respire.
fn grown(tall: f32, away: i32) -> i32 {
    (tall * ((away as f32 / 60.0).min(1.0) * 0.4 + 0.6)) as i32
}

/// `white` es la nieve que se queda en las ramas, a la sombra y a la luna.
fn pine(img: &mut RgbaImage, x: i32, foot: i32, tall: i32, tone: Rgb, white: Option<[Rgb; 2]>) {
    let mut above = -1;
    for i in 0..tall {
        // Las ramas se abren y se recogen en pisos.
        let half = if i < 2 { 0 } else { (i as f32 * 0.24 + ((i % 5) as f32 - 2.0) * 0.55).max(1.0) as i32 };
        for dx in -half..=half {
            let bare = dx.abs() > above;
            let tone = white.filter(|_| bare).map_or(tone, |w| w[usize::from(dx >= 0)]);
            put(img, x + dx, foot - tall + i, tone);
        }
        above = half;
    }
}

// ── Nieve ──────────────────────────────────────────────────────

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

/// Cortinas de luz detrás de las montañas.
fn aurora(img: &mut RgbaImage) {
    for x in 0..W {
        let along = x as f32;
        // Sobre el nombre del servidor, apenas un reflejo.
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

/// Una sierra. `tones`: la roca y la nieve, a la sombra y a la luna.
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

// ── Desierto ───────────────────────────────────────────────────

fn desert(img: &mut RgbaImage) {
    sky(img, &[0x0e1822, 0x161d2e, 0x212539, 0x302e43, 0x44394a].map(rgb));
    stars(img, 150, [0x2c3447, 0xf0e8d8, 0x6d7084].map(rgb));
    // La Vía Láctea cruza por encima del fuego.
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
        // Las ondas que deja el viento.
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

/// Un cerro de paredes rectas y cima plana. `tones`: a la sombra y a la luna.
fn mesa(img: &mut RgbaImage, x: i32, half: i32, tall: i32, foot: i32, tones: [Rgb; 2]) {
    for i in 0..tall + 10 {
        let y = foot - tall + i;
        // Las paredes caen a plomo hasta media altura y ahí empieza el derrumbe.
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

/// Dunas: suben despacio y caen de golpe del lado de la luna.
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
            // La cresta corre hacia la izquierda según baja.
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
    // Un brazo a cada lado, a distinta altura.
    post(x + wide, low, low - 1, 3);
    post(x + wide + 2, low - 2, low - tall / 3, 3);
    if tall > 17 {
        post(x - 3, high, high - 1, 3);
        post(x - 5, high - 1, high - tall / 4, 3);
    }
}

// ── Costa ──────────────────────────────────────────────────────

/// Hasta dónde llega el cielo.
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
    // El camino de la luna sobre el agua.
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
        // La espuma, en lo que alcanza cada ola.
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

/// Tierra a lo lejos, con un faro encendido.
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
    // Un halo, y el haz que barre el mar.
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
    // Las hojas suben un poco y se doblan con su peso.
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
            // Los flecos cuelgan más hacia la mitad de la hoja.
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

// ── Cerezos ────────────────────────────────────────────────────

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

/// `tones`: las flores, de la sombra a la luna.
fn cherry(img: &mut RgbaImage, x: i32, foot: i32, tall: i32, tones: [Rgb; 3], bark: Rgb, seed: u32) {
    let size = tall as f32;
    let (wide, crown) = (size * 0.5, foot as f32 - size * 0.66);
    for i in 0..tall * 3 / 5 {
        let up = i as f32 / size;
        let thick = if up < 0.08 { 2 } else { i32::from(tall > 24) };
        let bend = ((up * 5.0 + seed as f32).sin() * size * 0.05) as i32;
        (-thick / 2..=(thick + 1) / 2).for_each(|dx| put(img, x + bend + dx, foot - i, bark));
        // Las ramas salen a media altura.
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
            // La copa entera también tiene un lado oscuro, abajo.
            let low = (py as f32 - crown) / (size * 0.4);
            let level = 1.05 + light * 0.95 - low * 0.55 + (hash(px / 2, py, seed + 1) - 0.5) * 0.7;
            put(img, px, py, shade(&tones, level, px, py));
        }
    }
}

// ── Cueva ──────────────────────────────────────────────────────

fn cave(img: &mut RgbaImage) {
    let rock = [0x09131a, 0x0d1b24, 0x12252f, 0x182f3a, 0x1f3b46].map(rgb);
    for y in 0..H {
        for x in 0..W {
            let deep = 1.0 - (y as f32 - 40.0).abs() / 44.0;
            let (block, edge, slant) = boulder(x, y);
            // Cada bloque recibe la luna en la cara de arriba a la derecha.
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
    // Gusanos de luz colgando del techo.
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

/// En qué bloque de roca cae un punto: su tono, si es una grieta y hacia dónde mira.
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

/// Un agujero en el techo por donde se ve la noche y entra la luna.
fn mouth(img: &mut RgbaImage) {
    let (cx, night) = (HEARTH.0 + 56, [0x101f2b, 0x182f3d, 0x234453].map(rgb));
    for y in 0..60 {
        // La luz cae inclinada hacia la tienda.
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

/// Una punta de roca que cuelga (`way` 1) o que sube (`way` -1).
fn spike(img: &mut RgbaImage, x: i32, from: i32, way: i32, long: i32, wide: i32, tones: [Rgb; 2]) {
    for i in 0..long {
        let half = ((1.0 - i as f32 / long as f32).powf(0.75) * wide as f32).round() as i32;
        for dx in -half..=half {
            put(img, x + dx, from + i * way, tones[usize::from(dx == half && half > 0)]);
        }
    }
}

/// Un ramo de cristales. `tones`: la cara oscura, la clara y el filo.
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
    // Primero los de atrás; el más alto, delante de todos.
    for (side, part, lean) in [(-2, 0.42, 0.55), (2, 0.5, 0.5), (-1, 0.68, 0.24), (1, 0.6, 0.28), (0, 1.0, 0.04)] {
        let long = (size as f32 * part) as i32 + (hash(side, x, 118) * 3.0) as i32;
        let wide = if side == 0 { thick + 1 } else { thick };
        for i in 0..long {
            let middle = (x + side * thick * 3 / 4) as f32 + i as f32 * lean * side.signum() as f32;
            // La punta se afila por los dos lados.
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

    /// El peor contraste de esa zona con la letra del estado, en `--color-ink-2`.
    /// `shade` es cuánto la tapa el color del cielo.
    fn worst(img: &RgbaImage, xs: Range<u32>, ys: Range<u32>, shade: f32) -> (f32, u32, u32) {
        let seen = |x: u32, y: u32| {
            let [r, g, b, _] = img.get_pixel(x, y).0;
            let [r, g, b] = mix([r, g, b], rgb(0x09141c), shade);
            light([r, g, b, 255])
        };
        let ink = light([0xbc, 0xcd, 0xc3, 255]) + 0.05;
        xs.flat_map(|x| ys.clone().map(move |y| (x, y)))
            .map(|(x, y)| {
                // Una estrella suelta no estorba: cuenta la mancha de alrededor.
                let near = (0..16).map(|i| seen(x + i % 4, y + i / 4)).sum::<f32>() / 16.0;
                (ink / (near + 0.05), x, y)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
    }

    #[test]
    fn el_nombre_del_servidor_se_lee_en_cualquier_paisaje() {
        let left = HEARTH.0 as u32;
        for land in Land::ALL {
            for lit in [None, Some(Flame::Sol)] {
                let img = scene(land, lit);
                // En grande va sobre el cielo; en la tira baja, sobre el suelo y con sombra.
                for seen in [worst(&img, 0..left - 90, 6..46, 0.0), worst(&img, 0..left - 72, 28..66, 0.6)] {
                    assert!(seen.0 >= 4.5, "{}: {seen:?}", land.id());
                }
            }
        }
    }

    #[test]
    fn el_suelo_acaba_en_el_color_de_la_ventana() {
        for land in Land::ALL {
            let img = scene(land, Some(Flame::Sol));
            let same = (0..SCENE.0).filter(|&x| img.get_pixel(x, SCENE.1 - 1).0[..3] == PAGE).count();
            assert!(same * 4 > SCENE.0 as usize * 3, "{}: solo {same}", land.id());
        }
    }

    #[test]
    fn un_paisaje_que_no_se_conoce_es_el_bosque() {
        let read = |text: &str| serde_json::from_str::<Land>(text).unwrap();
        assert_eq!((read("\"cueva\""), read("\"luna\"")), (Land::Cueva, Land::Bosque));
        for land in Land::ALL {
            assert_eq!(read(&serde_json::to_string(&land).unwrap()), land);
        }
    }

    #[test]
    fn la_postal_lleva_el_fuego_y_lo_que_cae_es_transparente() {
        let card = postcard(Land::Costa, Flame::Alma);
        let without = scene(Land::Costa, Some(Flame::Alma));
        assert_eq!(card.get_pixel(76, 18), without.get_pixel(HEARTH.0 as u32 + 58, 18), "la luna");
        assert_ne!(card.get_pixel(18, 55), without.get_pixel(HEARTH.0 as u32, 55), "la llama");
        for land in Land::ALL {
            let clear = air(land).map(|a| a.pixels().filter(|p| p[3] == 0).count() * 100 / a.pixels().len());
            assert!(clear.is_none_or(|c| (90..100).contains(&c)), "{}: {clear:?}", land.id());
        }
    }
}
