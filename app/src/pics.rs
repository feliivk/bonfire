//! Los dibujos de `engine::art`, listos para la ventana.

use crate::engine;
use anyhow::{Context, Result};
use data_encoding::{BASE64, BASE64URL_NOPAD};
use dioxus::desktop::use_asset_handler;
use dioxus::desktop::wry::http::Response;
use engine::art::{self, FLAME, Flame, Icon, SPARK};
use engine::land::{self, Land};
use engine::providers::{PICTURES, is_picture};
use image::RgbaImage;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

/// Un PNG tan pequeño se amplía a píxeles; una foto se vería dentada.
pub fn tiny(png: &[u8]) -> bool {
    png.get(16..20).is_some_and(|width| width[..3] == [0; 3] && width[3] <= 64)
}

/// Una imagen metida en su propia dirección.
pub fn link(kind: &str, bytes: &[u8]) -> String {
    format!("data:{kind};base64,{}", BASE64.encode(bytes))
}

fn picture(image: &RgbaImage) -> String {
    art::png(image).map(|png| link("image/png", &png)).unwrap_or_default()
}

/// Lo que se sirve desde aquí, por el principio de su dirección.
const OWN: [&str; 7] = ["icono", "dibujo", "paisaje", "postal", "aire", "mod", "bajado"];

/// Si se puede enseñar una imagen. Algunas direcciones vienen en archivos de otra
/// gente, y de esas solo valen las de los sitios de mods: lo demás Dioxus lo busca
/// en el disco, o en otro PC, y si no lo entiende cierra el programa. Otra página
/// podría mandar justo a una de esas.
pub fn safe(src: &str) -> bool {
    let kind = src.strip_prefix('/').and_then(|rest| rest.split('/').next()).unwrap_or_default();
    is_picture(src) || src.starts_with("data:image/") || OWN.contains(&kind)
}

/// Lo mismo, dicho al navegador, por si alguna se escapa.
pub fn policy() -> String {
    let sites: String = PICTURES.iter().map(|host| format!(" https://{host}")).collect();
    format!("img-src 'self' data:{sites}; object-src 'none'; frame-src 'none'")
}

/// Lo que cambia, o es mucho, no va en la hoja de estilos: la página lo pide
/// con estas direcciones, como si fuera una web.
pub fn use_pictures() {
    serve("icono", |parts| engine().icon(parts.first().context("falta el servidor")?));
    serve("dibujo", |parts| {
        let (id, flame) = (parts.first().context("falta el dibujo")?, parts.get(1).and_then(|id| Flame::from_id(id)));
        let drawn = art::icon(&Icon::Drawing(id.to_string()), flame.unwrap_or_default(), None);
        art::png(&drawn)
    });
    serve("paisaje", |parts| {
        let (land, light) = place(parts)?;
        art::png(&land::scene(land, light))
    });
    serve("postal", |parts| {
        let (land, light) = place(parts)?;
        art::png(&land::postcard(land, light.unwrap_or_default()))
    });
    serve("aire", |parts| art::png(&land::air(place(parts)?.0).context("ahí no cae nada")?));
    serve("mod", |parts| {
        let [id, file] = parts else { anyhow::bail!("falta el archivo") };
        engine().addon_picture(id, &unfold(file)?)
    });
    serve("bajado", |parts| engine().arrived_picture(&unfold(parts.first().context("falta el archivo")?)?));
}

/// El paisaje y el fuego de una dirección.
fn place(parts: &[&str]) -> Result<(Land, Option<Flame>)> {
    let land = parts.first().and_then(|id| Land::from_id(id)).context("no hay ningún paisaje que se llame así")?;
    Ok((land, parts.get(1).and_then(|id| Flame::from_id(id))))
}

/// Contesta aparte, porque leer un archivo por dentro frenaría la ventana. Cada
/// dirección enseña siempre lo mismo, así que se pueden recordar todas.
fn serve(name: &'static str, draw: fn(&[&str]) -> Result<Vec<u8>>) {
    use_asset_handler(name, move |request, responder| {
        let path = request.uri().path().to_string();
        tokio::task::spawn_blocking(move || {
            let parts: Vec<&str> = path.split('/').skip(2).collect();
            let answer = Response::builder();
            let answer = match draw(&parts) {
                Ok(png) => {
                    answer.header("Content-Type", "image/png").header("Cache-Control", "max-age=31536000, immutable").body(png)
                }
                Err(_) => answer.status(404).body(vec![]),
            };
            responder.respond(answer.expect("la respuesta está bien escrita"));
        });
    });
}

/// El icono de un servidor. La dirección cambia cuando cambia el dibujo.
pub fn server_icon(id: &str, record: &engine::Record) -> String {
    let look = match &record.icon {
        Icon::Drawing(drawing) if record.icon.exists() => drawing.clone(),
        Icon::Fire | Icon::Drawing(_) => "fuego".into(),
        // El estilo distingue las fotos por esta dirección: se reducen suaves.
        Icon::Picture(when) => format!("foto-{when}"),
    };
    format!("/icono/{id}/{look}-{}", record.flame.id())
}

pub fn drawing(id: &str, flame: Flame) -> String {
    format!("/dibujo/{id}/{}", flame.id())
}

/// Los dibujos grandes pueden cambiar con cada versión, y así también su dirección.
const EDITION: &str = env!("CARGO_PKG_VERSION");

/// Un paisaje a oscuras o a la luz de un fuego.
pub fn land(land: Land, light: Option<Flame>) -> String {
    format!("/paisaje/{}/{}?{EDITION}", land.id(), light.map_or("noche", Flame::id))
}

pub fn postcard(land: Land, light: Flame) -> String {
    format!("/postal/{}/{}?{EDITION}", land.id(), light.id())
}

/// Lo que cae en un paisaje, si cae algo.
pub fn air(land: Land) -> Option<String> {
    matches!(land, Land::Nieve | Land::Cerezos).then(|| format!("/aire/{}?{EDITION}", land.id()))
}

/// El dibujo que trae un mod por dentro.
pub fn addon(server: &str, file: &str) -> String {
    format!("/mod/{server}/{}", BASE64URL_NOPAD.encode(file.as_bytes()))
}

/// El de uno que acaba de llegar a Descargas.
pub fn arrived(file: &str) -> String {
    format!("/bajado/{}", BASE64URL_NOPAD.encode(file.as_bytes()))
}

fn unfold(file: &str) -> Result<String> {
    Ok(String::from_utf8(BASE64URL_NOPAD.decode(file.as_bytes())?)?)
}

/// Las letras y los dibujos fijos, como variables de CSS.
pub fn css() -> String {
    let mut css = String::new();
    let fonts: [(&str, &str, &[u8]); 2] = [
        ("Departure Mono", "400", include_bytes!("../assets/fonts/departure-mono-latin-400-normal.woff2")),
        ("Instrument Sans", "400 700", include_bytes!("../assets/fonts/instrument-sans-latin-wght-normal.woff2")),
    ];
    for (family, weight, bytes) in fonts {
        let src = link("font/woff2", bytes);
        let _ = write!(
            css,
            "@font-face{{font-family:\"{family}\";font-weight:{weight};font-display:block;src:url({src}) format(\"woff2\")}}"
        );
    }
    // Como imagen no hereda el color del texto: hay que decírselo.
    let chevron = include_str!("../assets/icons/chevron-down.svg").replace("currentColor", "#bccdc3");
    let _ = write!(css, ":root{{--pic-chevron:url({})}}", link("image/svg+xml", chevron.as_bytes()));
    for flame in Flame::ALL {
        let _ = write!(
            css,
            "[data-flame=\"{}\"]{{--pic-fire:url({});--pic-ember:url({});--pic-spark:url({})}}",
            flame.id(),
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
    CAMPERS.with_borrow_mut(|all| {
        // Los nombres también los dice el PC de un amigo: que no crezca sin fin.
        if all.len() >= 400 {
            all.clear();
        }
        all.entry(key).or_insert_with(|| picture(&art::camper(name, light)).into()).clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_se_ensenan_imagenes_de_internet_o_propias() {
        let own = [drawing("casa", Flame::Alma), addon("isla", "a.jar"), arrived("b.jar")];
        for good in own.iter().map(String::as_str).chain(["https://cdn.modrinth.com/a.webp", "data:image/png;base64,AA=="]) {
            assert!(safe(good), "{good}");
        }
        for bad in
            ["", "/", "//equipo/c/x.png", "/%FF", "http://dioxus.index.html/%FF", "file:///C:/x.png", "data:text/html,x", "a.png"]
        {
            assert!(!safe(bad), "{bad}");
        }
        // Podrían mandar a cualquiera de las de antes.
        for other in ["https://de-otro.com/a.png", "https://cdn.modrinth.com.de-otro.com/a", "https://yo@cdn.modrinth.com/a"] {
            assert!(!safe(other), "{other}");
        }
    }

    #[test]
    fn un_dibujo_que_no_existe_se_ve_como_el_fuego() {
        let mut record: engine::Record = serde_json::from_value(serde_json::json!({
            "name": "De otro", "flame": "brasa", "game": "minecraft", "kind": "paper", "version": "26.3", "build": null,
            "port": 25565, "memory": 4096, "backups": { "hours": null, "keep": 5 }, "created": "2026-12-22T10:00:00",
        }))
        .unwrap();
        for (drawing, seen) in [("espada", "espada"), ("../../%FF", "fuego"), ("//equipo/c", "fuego")] {
            record.icon = Icon::Drawing(drawing.into());
            assert!(server_icon("isla", &record).starts_with(&format!("/icono/isla/{seen}-")), "{drawing}");
        }
    }
}
