//! La escena: el claro del bosque con el fuego y quienes están jugando.

use crate::pics;
use dioxus::prelude::*;
use motor::art::{CAMPER, Flame, HEARTH};
use motor::{Phase, ServerView};

#[derive(Clone, Copy, PartialEq)]
pub enum Light {
    Out,
    /// Arrancando: brasas y media luz.
    Low,
    High,
}

impl Light {
    fn id(self) -> &'static str {
        match self {
            Light::Out => "out",
            Light::Low => "low",
            Light::High => "high",
        }
    }

    pub fn of(server: &ServerView) -> Light {
        match server.phase {
            Phase::On | Phase::Orphan => Light::High,
            Phase::Starting(_) | Phase::Stopping => Light::Low,
            _ => Light::Out,
        }
    }
}

/// Los que caben sin taparse, la mitad a cada lado.
const SEATS: usize = 6;

/// Dónde se sienta cada uno, en píxeles del dibujo: x, y, y si mira a la izquierda.
fn seat(i: usize) -> (i32, i32, bool) {
    let (left, place) = (i.is_multiple_of(2), i as i32 / 2);
    let away = 26 + place * 24;
    let x = if left { HEARTH.0 - away - CAMPER.0 as i32 } else { HEARTH.0 + away };
    (x, HEARTH.1 - 10 - (place % 2) * 2, !left)
}

#[component]
fn Land(flame: Flame, light: Light, campers: Vec<String>, children: Element) -> Element {
    let lit = (light == Light::High).then_some(flame);
    rsx! {
        div { class: "camp-land", aria_hidden: "true",
            div { class: "camp-dark" }
            div { class: "camp-lit" }
            {children}
            for (i, name) in campers.iter().enumerate() {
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
        }
    }
}

/// `small` lo deja en una tira baja, para cuando lo que importa está debajo.
#[component]
pub fn Camp(
    flame: Flame,
    light: Light,
    #[props(default)] campers: Vec<String>,
    #[props(default)] small: bool,
    children: Element,
) -> Element {
    let extra = campers.len().saturating_sub(SEATS);
    let seated: Vec<String> = campers.into_iter().take(SEATS).collect();
    rsx! {
        header { class: "camp", "data-flame": flame.id(), "data-light": light.id(), "data-small": if small { "" },
            Land { flame, light, campers: seated,
                if light != Light::Out {
                    div { class: "fire", div {} }
                }
                if extra > 0 {
                    span { class: "camp-more", "+{extra}" }
                }
            }
            div { class: "camp-head", {children} }
        }
    }
}

/// El mismo claro en pequeño, para la portada.
#[component]
pub fn Den(flame: Flame, light: Light, #[props(default)] icon: String, #[props(default)] campers: Vec<String>) -> Element {
    let seated: Vec<String> = campers.into_iter().take(2).collect();
    rsx! {
        div { class: "den", "data-light": light.id(),
            Land { flame, light, campers: seated,
                if light != Light::Out {
                    div { class: "fire", div {} }
                }
            }
            if !icon.is_empty() {
                img { class: "den-icon", src: "{icon}", alt: "" }
            }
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
