//! The drawings from `engine::art`, ready for the window.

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

/// A PNG this small is scaled up as pixels; a photo would look jagged.
pub fn tiny(png: &[u8]) -> bool {
    png.get(16..20).is_some_and(|width| width[..3] == [0; 3] && width[3] <= 64)
}

/// An image packed into its own address.
pub fn link(kind: &str, bytes: &[u8]) -> String {
    format!("data:{kind};base64,{}", BASE64.encode(bytes))
}

fn picture(image: &RgbaImage) -> String {
    art::png(image).map(|png| link("image/png", &png)).unwrap_or_default()
}

/// What is served from here, by the start of its address.
const OWN: [&str; 7] = ["icon", "drawing", "landscape", "postcard", "air", "mod", "arrived"];

/// Whether an image can be shown. Some addresses come in other people's files, and of those only
/// the ones from mod sites are allowed: Dioxus looks for anything else on disk, or on another PC,
/// and if it cannot make sense of it, it closes the program. Another page could redirect to exactly
/// one of those.
pub fn safe(src: &str) -> bool {
    let kind = src.strip_prefix('/').and_then(|rest| rest.split('/').next()).unwrap_or_default();
    is_picture(src) || src.starts_with("data:image/") || OWN.contains(&kind)
}

/// The same, told to the browser, in case one slips through.
pub fn policy() -> String {
    let sites: String = PICTURES.iter().map(|host| format!(" https://{host}")).collect();
    format!("img-src 'self' data:{sites}; object-src 'none'; frame-src 'none'")
}

/// What changes, or is large, does not go in the stylesheet: the page asks for it with these
/// addresses, as if it were a website.
pub fn use_pictures() {
    serve("icon", |parts| engine().icon(parts.first().context("the server is missing")?));
    serve("drawing", |parts| {
        let (id, flame) = (parts.first().context("the picture is missing")?, parts.get(1).and_then(|id| Flame::from_id(id)));
        let drawn = art::icon(&Icon::Drawing(id.to_string()), flame.unwrap_or_default(), None);
        art::png(&drawn)
    });
    serve("landscape", |parts| {
        let (land, light) = place(parts)?;
        art::png(&land::scene(land, light))
    });
    serve("postcard", |parts| {
        let (land, light) = place(parts)?;
        art::png(&land::postcard(land, light.unwrap_or_default()))
    });
    serve("air", |parts| art::png(&land::air(place(parts)?.0).context("nothing falls there")?));
    serve("mod", |parts| {
        let [id, file] = parts else { anyhow::bail!("the file is missing") };
        engine().addon_picture(id, &unfold(file)?)
    });
    serve("arrived", |parts| engine().arrived_picture(&unfold(parts.first().context("the file is missing")?)?));
}

/// The landscape and the fire of an address.
fn place(parts: &[&str]) -> Result<(Land, Option<Flame>)> {
    let land = parts.first().and_then(|id| Land::from_id(id)).context("there is no landscape with that name")?;
    Ok((land, parts.get(1).and_then(|id| Flame::from_id(id))))
}

/// Answers separately, because reading inside a file would slow the window down. Each address
/// always shows the same thing, so all of them can be remembered.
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
            responder.respond(answer.expect("the answer is well written"));
        });
    });
}

/// A server's icon. The address changes when the drawing changes.
pub fn server_icon(id: &str, record: &engine::Record) -> String {
    let look = match &record.icon {
        Icon::Drawing(drawing) if record.icon.exists() => drawing.clone(),
        Icon::Fire | Icon::Drawing(_) => "fuego".into(),
        // The style tells photos apart by this address: they are scaled down smoothly.
        Icon::Picture(when) => format!("photo-{when}"),
    };
    format!("/icon/{id}/{look}-{}", record.flame.id())
}

pub fn drawing(id: &str, flame: Flame) -> String {
    format!("/drawing/{id}/{}", flame.id())
}

/// The large drawings can change with each version, and so does their address.
const EDITION: &str = env!("CARGO_PKG_VERSION");

/// A landscape in the dark or by the light of a fire.
pub fn land(land: Land, light: Option<Flame>) -> String {
    format!("/landscape/{}/{}?{EDITION}", land.id(), light.map_or("night", Flame::id))
}

pub fn postcard(land: Land, light: Flame) -> String {
    format!("/postcard/{}/{}?{EDITION}", land.id(), light.id())
}

/// What falls in a landscape, if anything does.
pub fn air(land: Land) -> Option<String> {
    matches!(land, Land::Snow | Land::Blossom).then(|| format!("/air/{}?{EDITION}", land.id()))
}

/// The drawing a mod carries inside.
pub fn addon(server: &str, file: &str) -> String {
    format!("/mod/{server}/{}", BASE64URL_NOPAD.encode(file.as_bytes()))
}

/// The one of a mod that just arrived in Downloads.
pub fn arrived(file: &str) -> String {
    format!("/arrived/{}", BASE64URL_NOPAD.encode(file.as_bytes()))
}

fn unfold(file: &str) -> Result<String> {
    Ok(String::from_utf8(BASE64URL_NOPAD.decode(file.as_bytes())?)?)
}

/// The fonts and the fixed drawings, as CSS variables.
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
    // As an image it does not inherit the text color: it has to be told.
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

/// The camper for each name: always the same one, lit by that fire.
pub fn camper(name: &str, light: Option<Flame>) -> Rc<str> {
    let key = format!("{}/{name}", light.map_or("", Flame::id));
    CAMPERS.with_borrow_mut(|all| {
        // A friend's PC also supplies names: this must not grow without end.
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
    fn only_images_from_the_internet_or_own_ones_are_shown() {
        let own = [drawing("house", Flame::Soul), addon("island", "a.jar"), arrived("b.jar")];
        for good in own.iter().map(String::as_str).chain(["https://cdn.modrinth.com/a.webp", "data:image/png;base64,AA=="]) {
            assert!(safe(good), "{good}");
        }
        for bad in [
            "",
            "/",
            "//another-pc/c/x.png",
            "/%FF",
            "http://dioxus.index.html/%FF",
            "file:///C:/x.png",
            "data:text/html,x",
            "a.png",
        ] {
            assert!(!safe(bad), "{bad}");
        }
        // They could redirect to any of the ones above.
        for other in
            ["https://from-another.com/a.png", "https://cdn.modrinth.com.from-another.com/a", "https://yo@cdn.modrinth.com/a"]
        {
            assert!(!safe(other), "{other}");
        }
    }

    #[test]
    fn a_drawing_that_does_not_exist_shows_as_the_fire() {
        let mut record: engine::Record = serde_json::from_value(serde_json::json!({
            "name": "From another", "flame": "brasa", "game": "minecraft", "kind": "paper", "version": "26.3", "build": null,
            "port": 25565, "memory": 4096, "backups": { "hours": null, "keep": 5 }, "created": "2026-12-22T10:00:00",
        }))
        .unwrap();
        for (drawing, seen) in [("espada", "espada"), ("../../%FF", "fuego"), ("//another-pc/c", "fuego")] {
            record.icon = Icon::Drawing(drawing.into());
            assert!(server_icon("island", &record).starts_with(&format!("/icon/island/{seen}-")), "{drawing}");
        }
    }
}
