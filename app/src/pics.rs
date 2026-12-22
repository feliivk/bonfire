//! Los dibujos de `motor::art`, listos para la ventana.

use data_encoding::BASE64;
use image::RgbaImage;
use motor::art::{self, FLAME, Flame, SPARK};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

fn link(kind: &str, bytes: &[u8]) -> String {
    format!("data:{kind};base64,{}", BASE64.encode(bytes))
}

fn picture(image: &RgbaImage) -> String {
    motor::png(image).map(|png| link("image/png", &png)).unwrap_or_default()
}

/// Las letras y los dibujos fijos, como variables de CSS.
pub fn css() -> String {
    let mut css = String::new();
    let fonts: [(&str, &str, &[u8]); 2] = [
        ("Departure Mono", "400", include_bytes!("../assets/fuentes/departure-mono-latin-400-normal.woff2")),
        ("Instrument Sans", "400 700", include_bytes!("../assets/fuentes/instrument-sans-latin-wght-normal.woff2")),
    ];
    for (family, weight, bytes) in fonts {
        let src = link("font/woff2", bytes);
        let _ = write!(
            css,
            "@font-face{{font-family:\"{family}\";font-weight:{weight};font-display:block;src:url({src}) format(\"woff2\")}}"
        );
    }
    // Como imagen no hereda el color del texto: hay que decírselo.
    let chevron = include_str!("../assets/iconos/chevron-down.svg").replace("currentColor", "#bccdc3");
    let _ = write!(
        css,
        ":root{{--pic-night:url({});--pic-chevron:url({})}}",
        picture(&art::scene(None)),
        link("image/svg+xml", chevron.as_bytes())
    );
    for flame in Flame::ALL {
        let _ = write!(
            css,
            "[data-flame=\"{}\"]{{--pic-scene:url({});--pic-fire:url({});--pic-ember:url({});--pic-spark:url({})}}",
            flame.id(),
            picture(&art::scene(Some(flame))),
            picture(&art::flame_sheet(flame, 0.9, FLAME)),
            picture(&art::flame_sheet(flame, 0.45, FLAME)),
            picture(&art::flame_sheet(flame, 0.95, SPARK)),
        );
    }
    css
}

thread_local! {
    static CAMPERS: RefCell<HashMap<String, Rc<str>>> = RefCell::default();
}

/// El campista de cada nombre: siempre el mismo, con la luz de ese fuego.
pub fn camper(name: &str, light: Option<Flame>) -> Rc<str> {
    let key = format!("{}/{name}", light.map_or("", Flame::id));
    CAMPERS.with_borrow_mut(|all| all.entry(key).or_insert_with(|| picture(&art::camper(name, light)).into()).clone())
}
