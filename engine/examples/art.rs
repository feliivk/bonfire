//! Guarda los dibujos en PNG para revisarlos y hace el icono del programa:
//! `cargo run -p engine --example art -- carpeta`

use engine::art::{self, CAMPER, FLAME, Flame, SPARK};
use engine::drawings::DRAWINGS;
use engine::land::{HEARTH, Land, SCENE, scene};
use image::{Rgba, RgbaImage, imageops};

fn camp(land: Land, light: Option<Flame>, names: &[&str]) -> RgbaImage {
    let mut img = scene(land, light);
    if let Some(color) = light {
        let one = imageops::crop_imm(&art::flame_sheet(color, 0.9, FLAME), FLAME.0 * 3, 0, FLAME.0, FLAME.1).to_image();
        imageops::overlay(&mut img, &one, i64::from(HEARTH.0) - 13, i64::from(HEARTH.1) - 37);
    }
    for (i, name) in names.iter().enumerate() {
        let (left, place) = (i % 2 == 0, i as i64 / 2);
        let away = 26 + place * 24;
        let one = art::camper(name, light);
        let y = i64::from(HEARTH.1) - 10 - (place % 2) * 2;
        if left {
            imageops::overlay(&mut img, &one, i64::from(HEARTH.0) - away - i64::from(CAMPER.0), y);
        } else {
            imageops::overlay(&mut img, &imageops::flip_horizontal(&one), i64::from(HEARTH.0) + away, y);
        }
    }
    img
}

/// El fuego solo, centrado en un cuadrado. Cada tamaño es un número entero de
/// píxeles del dibujo, para que no salgan borrosos.
fn icon(side: u32) -> RgbaImage {
    if side == 32 || side >= 64 {
        // Los grandes llevan el claro del bosque detrás.
        return imageops::resize(&art::server_icon(Flame::Brasa), side, side, imageops::FilterType::Nearest);
    }
    let one = imageops::crop_imm(&art::flame_sheet(Flame::Brasa, 0.95, SPARK), SPARK.0 * 2, 0, SPARK.0, SPARK.1).to_image();
    let times = side / SPARK.1;
    let one = art::scale(&one, times);
    let mut out = RgbaImage::new(side, side);
    imageops::overlay(&mut out, &one, i64::from(side - one.width()) / 2, i64::from(side - one.height()));
    out
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("carpeta"));
    let names = ["Ana", "Luis", "Marta", "Steve", "Nico", "Valentina"];
    let mut board = RgbaImage::from_pixel(300, (SCENE.1 + 4) * 3 + 44, Rgba([12, 20, 23, 255]));
    for (row, img) in [(Some(Flame::Brasa), 6), (None, 2), (Some(Flame::Alma), 3)]
        .map(|(f, n)| camp(Land::Bosque, f, &names[..n]))
        .into_iter()
        .enumerate()
    {
        let middle = imageops::crop_imm(&img, HEARTH.0 as u32 - 150, 0, 300, SCENE.1).to_image();
        imageops::overlay(&mut board, &middle, 0, row as i64 * i64::from(SCENE.1 + 4));
    }
    let foot = i64::from((SCENE.1 + 4) * 3) + 4;
    for (i, color) in Flame::ALL.into_iter().enumerate() {
        imageops::overlay(&mut board, &art::server_icon(color).clone(), i as i64 * 34 - 400, foot);
        let icon = imageops::resize(&art::server_icon(color), 32, 32, imageops::FilterType::Nearest);
        imageops::overlay(&mut board, &icon, i as i64 * 36, foot);
        let spark = art::flame_sheet(color, 0.95, SPARK);
        let one = imageops::crop_imm(&spark, SPARK.0 * 2, 0, SPARK.0, SPARK.1).to_image();
        imageops::overlay(&mut board, &one, 222 + (i as i64 % 3) * 16, foot + (i as i64 / 3) * 17);
    }
    art::scale(&board, 4).save(dir.join("escena.png")).unwrap();
    // Cada paisaje: apagado, encendido y entero, para ver también los lados.
    let gap = 4;
    let mut all = RgbaImage::from_pixel(466 * 2 + gap, (SCENE.1 + gap) * Land::ALL.len() as u32, Rgba([90, 90, 90, 255]));
    for (row, (land, flame)) in Land::ALL.into_iter().zip(Flame::ALL).enumerate() {
        let y = row as i64 * i64::from(SCENE.1 + gap);
        for (x, img) in [camp(land, None, &[]), camp(land, Some(Flame::Brasa), &names[..row])].into_iter().enumerate() {
            let middle = imageops::crop_imm(&img, HEARTH.0 as u32 - 233, 0, 466, SCENE.1).to_image();
            imageops::overlay(&mut all, &middle, x as i64 * i64::from(466 + gap), y);
        }
        art::scale(&camp(land, Some(flame), &names[..4]), 2).save(dir.join(format!("{}.png", land.id()))).unwrap();
    }
    art::scale(&all, 2).save(dir.join("paisajes.png")).unwrap();
    std::fs::write(dir.join("bonfire.ico"), art::ico(&[16, 32, 48, 64, 128, 256].map(icon)).unwrap()).unwrap();
    icon(64).save(dir.join("bonfire.png")).unwrap();
    // Todos juntos y agrandados, para mirarlos.
    let mut sizes = RgbaImage::from_pixel(560, 260, Rgba([32, 32, 32, 255]));
    let mut x = 2;
    for side in [16, 32, 48, 64, 128, 256] {
        imageops::overlay(&mut sizes, &icon(side), x, 2);
        x += i64::from(side) + 2;
    }
    sizes.save(dir.join("iconos.png")).unwrap();
    // Los dibujos que se pueden elegir, cada fila con un fuego distinto.
    let side = DRAWINGS.len() as u32 * 18 + 2;
    let mut all = RgbaImage::from_pixel(side, Flame::ALL.len() as u32 * 18 + 2, Rgba([24, 36, 40, 255]));
    for (y, color) in Flame::ALL.into_iter().enumerate() {
        for (x, d) in DRAWINGS.iter().enumerate() {
            let one = art::drawing(d.id, color).unwrap();
            imageops::overlay(&mut all, &one, x as i64 * 18 + 2, y as i64 * 18 + 2);
        }
    }
    art::scale(&all, 5).save(dir.join("dibujos.png")).unwrap();
}
