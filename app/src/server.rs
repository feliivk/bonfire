//! La página de un servidor propio: la escena, el botón de encender y las
//! pestañas.

use crate::addons::Addons;
use crate::allowlist::Refused;
use crate::app::SNAP;
use crate::backups::Backups;
use crate::camp::{Camp, Light};
use crate::console::Console;
use crate::friends::Friends;
use crate::instance::{MoreButton, Target};
use crate::play::PlayButton;
use crate::players::Players;
use crate::power::{Do, act, ask};
use crate::settings::Settings;
use crate::ui::{Confirm, Ebb, Icon, Notice, Progress, Wait, go, icon};
use crate::{engine, pics, words};
use dioxus::prelude::*;
use engine::art::Icon as Look;
use engine::{Phase, ServerView, Trouble, Who, Whose, Why};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Friends,
    Players,
    Settings,
    Addons,
    Backups,
    Console,
}

/// Si lo siguiente es lo de arriba. El botón naranja es uno solo por pantalla.
pub fn leads(phase: &Phase) -> bool {
    matches!(phase, Phase::NotInstalled(_) | Phase::Off | Phase::Crashed(_) | Phase::Orphan)
}

#[component]
pub fn ServerPage(id: ReadSignal<String>) -> Element {
    let view = use_memo(move || SNAP.read().servers.iter().find(|s| s.id == id()).cloned());
    let mut tab = use_signal(|| Tab::Friends);
    let friend = use_signal(|| None::<String>);
    let Some(view) = view() else { return rsx! {} };

    let record = &view.record;
    let game = engine().game(&record.game).ok();
    let kind = game.and_then(|g| g.kind(&record.kind).ok());
    let mut tabs = vec![(Tab::Friends, "Amigos")];
    if game.is_some_and(|g| g.players.is_some()) {
        tabs.push((Tab::Players, "Jugadores"));
    }
    tabs.push((Tab::Settings, "Ajustes"));
    if let Some(rules) = kind.and_then(|k| k.addons.as_ref()) {
        tabs.push((Tab::Addons, &rules.title));
    }
    tabs.extend([(Tab::Backups, "Copias"), (Tab::Console, "Consola")]);

    let (tone, state) = words::server(&view);
    // Lo siguiente es jugar cuando ya hay con quién y no queda un código por mandar.
    let inside = view.players.iter().any(|p| p.who == Who::Owner);
    let sending = view.friends.iter().any(|f| !f.joined_before && friend().as_ref() == Some(&f.name));
    let play = tab() == Tab::Friends && !view.friends.is_empty() && !inside && !sending;
    let trouble = match &view.phase {
        Phase::NotInstalled(t) | Phase::Crashed(t) => Some(t.clone()),
        _ => None,
    };
    rsx! {
        Camp {
            land: record.land,
            flame: record.flame,
            light: Light::of(&view),
            campers: view.players.iter().map(|p| words::who(p).to_string()).collect::<Vec<_>>(),
            // Donde hay que leer o escribir, el sitio es para eso.
            small: tab() != Tab::Friends,
            div { class: "camp-name",
                div { class: "camp-title",
                    if record.icon != Look::Fire {
                        img { src: pics::server_icon(&view.id, record), alt: "" }
                    }
                    h1 { "data-long": words::length(&record.name), title: "{record.name}", "{record.name}" }
                }
                p { class: "status", role: "status", "data-tone": tone.id(), i {} span { "{state}" } }
                if let Some(job) = view.job.clone() {
                    Progress { job }
                }
            }
            div { class: "row",
                match &view.phase {
                    Phase::Installing => rsx! {},
                    Phase::NotInstalled(_) => rsx! {
                        button { class: "btn btn-main", onclick: move |_| act(Do::Install, &id()), Icon { svg: icon::RELOAD } span { "Reintentar" } }
                    },
                    Phase::Off | Phase::Crashed(_) => rsx! {
                        button {
                            class: "btn btn-main",
                            disabled: view.job.is_some(),
                            onclick: move |_| act(Do::Start, &id()),
                            Icon { svg: icon::POWER }
                            span { "Encender" }
                        }
                    },
                    Phase::Starting(_) => rsx! {
                        button { class: "btn", onclick: move |_| act(Do::Stop, &id()), "Cancelar" }
                    },
                    Phase::On => rsx! {
                        PlayButton { whose: Whose::Own(id()), main: play }
                        button { class: "btn", onclick: move |_| ask(Do::Stop, &id()), Icon { svg: icon::POWER } span { "Apagar" } }
                    },
                    Phase::Orphan => rsx! {
                        button { class: "btn btn-main", onclick: move |_| act(Do::Stop, &id()), Icon { svg: icon::POWER } span { "Apagar" } }
                    },
                    Phase::Stopping => rsx! {
                        button { class: "btn", aria_busy: true, Ebb {} span { "Apagando" } }
                    },
                }
                MoreButton { target: Target::Server(id()), name: record.name.clone() }
            }
        }
        nav { class: "tabs", aria_label: "Secciones del servidor",
            for (one, name) in tabs {
                button {
                    key: "{name}",
                    class: "tab",
                    aria_current: if tab() == one { "true" },
                    onclick: move |_| tab.set(one),
                    "{name}"
                }
            }
        }
        div { class: "page",
            if let Some(trouble) = trouble {
                Broken { view: view.clone(), trouble, tab }
            }
            if view.phase == Phase::Orphan {
                Notice {
                    title: "Sigue encendido desde la última vez",
                    text: "El programa se cerró de golpe. Tus amigos no pueden entrar hasta que lo apagues y lo vuelvas a encender.",
                }
            }
            if view.phase == Phase::On && view.restart_needed {
                Notice { text: "Hay cambios que se aplican al reiniciar.",
                    button { class: "btn btn-s", onclick: move |_| ask(Do::Restart, &id()), Icon { svg: icon::RELOAD } "Reiniciar" }
                }
            }
            for player in view.refused.clone() {
                Refused { key: "{player.name}", id: id(), player }
            }
            match tab() {
                Tab::Friends => rsx! { Friends { view: view.clone(), open: friend } },
                Tab::Players => rsx! { Players { view: view.clone() } },
                Tab::Settings => rsx! { Settings { view: view.clone() } },
                Tab::Addons => rsx! { Addons { view: view.clone() } },
                Tab::Backups => rsx! { Backups { view: view.clone() } },
                Tab::Console => rsx! { Console { id: id(), on: matches!(view.phase, Phase::On | Phase::Starting(_)) } },
            }
        }
    }
}

/// Por qué no está encendido. Si es por un mod que se puede cambiar, lo cambia y
/// vuelve a encender.
#[component]
fn Broken(view: ServerView, trouble: Trouble, tab: Signal<Tab>) -> Element {
    let busy = use_signal(|| false);
    let mut risking = use_signal(|| false);
    let id = use_hook(|| Signal::new(view.id.clone()));
    let (title, text) = words::broken(&trouble);
    let unsaved = trouble.unsaved;
    let fix = trouble.fix.filter(|_| matches!(view.phase, Phase::Crashed(_)));
    let one = |all: &[String]| all.len() == 1;
    let absent = fix.as_ref().filter(|f| f.why == Why::Missing).map(|f| if one(&f.names) { "Buscarlo" } else { "Buscarlos" });
    let ready = fix.as_ref().filter(|f| !f.files.is_empty());
    let mend = ready.map(|f| match (f.why == Why::Off, one(&f.files)) {
        (true, true) => "Encender con él",
        (true, false) => "Encender con ellos",
        (false, true) => "Encender sin él",
        (false, false) => "Encender sin ellos",
    });
    rsx! {
        Notice { bad: true, title, text,
            if matches!(view.phase, Phase::Crashed(_)) {
                div { class: "row row-end",
                    if tab() != Tab::Console {
                        button {
                            r#type: "button",
                            class: "btn btn-s",
                            class: if mend.is_some() || absent.is_some() { "btn-quiet" },
                            onclick: move |_| tab.set(Tab::Console),
                            "Ver la consola"
                        }
                    }
                    if let Some(find) = absent.filter(|_| tab() != Tab::Addons) {
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| tab.set(Tab::Addons), "{find}" }
                    }
                    if let Some(mend) = mend {
                        button {
                            r#type: "button",
                            class: "btn btn-s",
                            aria_busy: busy(),
                            disabled: view.job.is_some(),
                            onclick: move |_| {
                                let id = id();
                                go(busy, async move { engine().mend(&id).await }, |()| ());
                            },
                            if busy() { "Un momento" Wait {} } else { "{mend}" }
                        }
                    }
                    if unsaved {
                        button { r#type: "button", class: "btn btn-s", disabled: view.job.is_some(), onclick: move |_| risking.set(true), "Encender sin copia" }
                    }
                }
            }
        }
        if risking() {
            Confirm {
                title: "¿Encender sin copia?",
                text: "Lo que esos mods pusieron en el mundo se pierde, y no quedará una copia para volver atrás. Si primero los vuelves a poner, no se pierde nada.",
                action: "Encender sin copia",
                danger: true,
                onaccept: move |()| {
                    risking.set(false);
                    act(Do::StartUnsaved, &id());
                },
                onclose: move |()| risking.set(false),
            }
        }
    }
}
