//! La escena: el claro del bosque con el fuego y quienes están jugando.

use crate::pics;
use dioxus::prelude::*;
use motor::art::{CAMPER, Flame, HEARTH};

#[derive(Clone, Copy, PartialEq)]
pub enum Light {
    Out,
    /// Arrancando: brasas y media luz.
    Low,
    High,
}

/// Los que caben sin taparse, la mitad a cada lado.
const SEATS: usize = 6;

/// Dónde se sienta cada uno, en píxeles del dibujo: x, y, y si mira a la izquierda.
fn seat(i: usize) -> (i32, i32, bool) {
    let (left, place) = (i % 2 == 0, i as i32 / 2);
    let away = 26 + place * 24;
    let x = if left { HEARTH.0 - away - CAMPER.0 as i32 } else { HEARTH.0 + away };
    (x, HEARTH.1 - 10 - (place % 2) * 2, !left)
}

#[component]
pub fn Camp(flame: Flame, light: Light, #[props(default)] campers: Vec<String>, children: Element) -> Element {
    let extra = campers.len().saturating_sub(SEATS);
    let lit = (light == Light::High).then_some(flame);
    rsx! {
        header {
            class: "camp",
            "data-flame": flame.id(),
            "data-light": match light { Light::Out => "out", Light::Low => "low", Light::High => "high" },
            div { class: "camp-land", aria_hidden: "true",
                div { class: "camp-dark" }
                div { class: "camp-lit" }
                if light != Light::Out {
                    div { class: "fire", div {} }
                }
                for (i, name) in campers.iter().take(SEATS).enumerate() {
                    div {
                        key: "{name}",
                        class: "camper",
                        "data-side": if seat(i).2 { "right" } else { "left" },
                        "data-row": if i / 2 % 2 == 1 { "back" } else { "front" },
                        style: "--x:{seat(i).0};--y:{seat(i).1}",
                        img { src: "{pics::camper(name, lit)}", alt: "" }
                        span { "{name}" }
                    }
                }
                if extra > 0 {
                    span { class: "camp-more", "+{extra}" }
                }
            }
            div { class: "camp-head", {children} }
        }
    }
}

/// El fuego pequeño que acompaña a cada servidor.
#[component]
pub fn Spark(flame: Flame, #[props(default)] out: bool) -> Element {
    rsx! {
        div { class: "spark", "data-flame": flame.id(), "data-out": if out { "" }, aria_hidden: "true", div {} }
    }
}
