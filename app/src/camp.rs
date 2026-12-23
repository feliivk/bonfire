//! The scene: the place where a server camps, with the fire and whoever is playing.

use crate::pics;
use dioxus::prelude::*;
use engine::art::{CAMPER, Flame};
use engine::land::{HEARTH, Land};
use engine::{Phase, ServerView};

#[derive(Clone, Copy, PartialEq)]
pub enum Light {
    Out,
    /// Starting up: embers and half light.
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

/// As many as fit without covering each other, half on each side.
const SEATS: usize = 6;

/// Where each one sits, in pixels of the drawing: x, y, and whether they face left.
fn seat(i: usize) -> (i32, i32, bool) {
    let (left, place) = (i.is_multiple_of(2), i as i32 / 2);
    let away = 26 + place * 24;
    let x = if left { HEARTH.0 - away - CAMPER.0 as i32 } else { HEARTH.0 + away };
    (x, HEARTH.1 - 10 - (place % 2) * 2, !left)
}

#[component]
fn Clearing(land: Land, flame: Flame, light: Light, campers: Vec<String>, children: Element) -> Element {
    let lit = (light == Light::High).then_some(flame);
    // Two can have the same name, each on a different server or with two accounts.
    let twin = |i: usize| campers[..i].iter().filter(|name| **name == campers[i]).count();
    rsx! {
        div { class: "camp-land", aria_hidden: "true",
            div { class: "camp-dark", style: "background-image:url({pics::land(land, None)})" }
            div { class: "camp-lit", style: "background-image:url({pics::land(land, Some(flame))})" }
            div { class: "camp-shade" }
            {children}
            for (i, name) in campers.iter().enumerate() {
                div {
                    key: "{name}/{twin(i)}",
                    class: "camper",
                    "data-side": if seat(i).2 { "right" } else { "left" },
                    "data-row": if i / 2 % 2 == 1 { "back" } else { "front" },
                    style: "--x:{seat(i).0};--y:{seat(i).1}",
                    img { src: "{pics::camper(name, lit)}", alt: "" }
                    span { "{name}" }
                }
            }
            if let Some(air) = pics::air(land) {
                div { class: "camp-air", "data-land": land.id(), style: "background-image:url({air})" }
            }
        }
    }
}

/// `small` leaves it as a low strip, for when what matters is below.
#[component]
pub fn Camp(
    #[props(default)] land: Land,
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
            Clearing { land, flame, light, campers: seated,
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

/// The same place in small, for the home page.
#[component]
pub fn Den(
    land: Land,
    flame: Flame,
    light: Light,
    #[props(default)] icon: String,
    #[props(default)] campers: Vec<String>,
) -> Element {
    let seated: Vec<String> = campers.into_iter().take(2).collect();
    rsx! {
        div { class: "den", "data-light": light.id(),
            Clearing { land, flame, light, campers: seated,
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

/// The small fire that goes with each server.
#[component]
pub fn Spark(flame: Flame, #[props(default)] out: bool) -> Element {
    rsx! {
        div { class: "spark", "data-flame": flame.id(), "data-out": if out { "" }, aria_hidden: "true", div {} }
    }
}
