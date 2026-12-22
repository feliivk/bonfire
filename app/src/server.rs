//! La página de un servidor propio: la escena, el botón de encender y las
//! pestañas.

use crate::addons::Addons;
use crate::app::SNAP;
use crate::backups::Backups;
use crate::camp::{Camp, Light};
use crate::console::Console;
use crate::friends::Friends;
use crate::settings::Settings;
use crate::ui::{Confirm, Icon, Notice, Progress, Wait, attempt, icon};
use crate::{engine, words};
use anyhow::Result;
use dioxus::prelude::*;
use motor::Phase;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Friends,
    Settings,
    Addons,
    Backups,
    Console,
}

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Install,
    Start,
    Stop,
    Restart,
}

/// Con un doble clic, el segundo caería en el botón que sustituye al primero.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// Lo enciende. Si falla al arrancar, ya lo cuenta la propia página.
async fn start(id: String) -> Result<()> {
    let result = engine().start(&id).await;
    let told = |s: &motor::ServerView| s.id == id && matches!(s.phase, Phase::Crashed(_));
    if engine().snapshot().servers.iter().any(told) { Ok(()) } else { result }
}

async fn run(what: Do, id: String) -> Result<()> {
    match what {
        Do::Install => engine().retry(&id).await,
        Do::Start => start(id).await,
        Do::Stop => engine().stop(&id).await,
        Do::Restart => {
            engine().stop(&id).await?;
            start(id).await
        }
    }
}

#[component]
pub fn ServerPage(id: ReadSignal<String>) -> Element {
    let view = use_memo(move || SNAP.read().servers.iter().find(|s| s.id == id()).cloned());
    let mut tab = use_signal(|| Tab::Friends);
    let mut asking = use_signal(|| None::<Do>);
    let mut pressed = use_signal(|| None::<Instant>);
    let act = use_callback(move |what: Do| {
        if pressed.peek().is_some_and(|at| at.elapsed() < DOUBLE_CLICK) {
            return;
        }
        pressed.set(Some(Instant::now()));
        spawn(async move { _ = attempt(run(what, id())).await });
    });
    let Some(view) = view() else { return rsx! {} };

    let record = &view.record;
    let kind = engine().game(&record.game).ok().and_then(|g| g.kind(&record.kind).ok());
    let mut tabs = vec![(Tab::Friends, "Amigos"), (Tab::Settings, "Ajustes")];
    if let Some(rules) = kind.and_then(|k| k.addons.as_ref()) {
        tabs.push((Tab::Addons, &rules.title));
    }
    tabs.extend([(Tab::Backups, "Copias"), (Tab::Console, "Consola")]);

    let players: Vec<String> = view.players.iter().map(|p| words::who(p).to_string()).collect();
    let crowd = !players.is_empty();
    let (tone, state) = words::server(&view);
    let trouble = match &view.phase {
        Phase::NotInstalled(t) | Phase::Crashed(t) => Some(t.clone()),
        _ => None,
    };
    // Lo que echa a la gente se pregunta antes.
    let mut careful = move |what| if crowd { asking.set(Some(what)) } else { act(what) };
    rsx! {
        Camp {
            flame: record.flame,
            light: match view.phase {
                Phase::On | Phase::Orphan => Light::High,
                Phase::Starting(_) | Phase::Stopping => Light::Low,
                _ => Light::Out,
            },
            campers: players.clone(),
            div { class: "camp-name",
                h1 { "data-long": if record.name.chars().count() > 18 { "" }, "{record.name}" }
                p { class: "status", role: "status", "data-tone": tone.id(), i {} span { "{state}" } }
                if let Some(job) = view.job.clone() {
                    Progress { job }
                }
            }
            match &view.phase {
                Phase::Installing => rsx! {},
                Phase::NotInstalled(_) => rsx! {
                    button {
                        class: "btn btn-main",
                        onclick: move |_| act(Do::Install),
                        Icon { svg: icon::RELOAD }
                        "Reintentar"
                    }
                },
                Phase::Off | Phase::Crashed(_) => rsx! {
                    button {
                        class: "btn btn-main",
                        disabled: view.job.is_some(),
                        onclick: move |_| act(Do::Start),
                        Icon { svg: icon::POWER }
                        "Encender"
                    }
                },
                Phase::Starting(_) => rsx! {
                    button { class: "btn", onclick: move |_| act(Do::Stop), "Cancelar" }
                },
                Phase::On => rsx! {
                    button { class: "btn", onclick: move |_| careful(Do::Stop), Icon { svg: icon::POWER } "Apagar" }
                },
                Phase::Orphan => rsx! {
                    button { class: "btn btn-main", onclick: move |_| act(Do::Stop), Icon { svg: icon::POWER } "Apagar" }
                },
                Phase::Stopping => rsx! {
                    button { class: "btn", aria_busy: true, "Apagando" Wait {} }
                },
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
                Notice { bad: true, title: trouble.title, text: trouble.help,
                    if matches!(view.phase, Phase::Crashed(_)) && tab() != Tab::Console {
                        button { class: "btn btn-s", onclick: move |_| tab.set(Tab::Console), "Ver la consola" }
                    }
                }
            }
            if view.phase == Phase::Orphan {
                Notice {
                    title: "Sigue encendido desde la última vez",
                    text: "Fogata se cerró de golpe. Tus amigos no pueden entrar hasta que lo apagues y lo vuelvas a encender.",
                }
            }
            if view.phase == Phase::On && view.restart_needed {
                Notice { text: "Hay cambios que se aplican al reiniciar.",
                    button {
                        class: "btn btn-s",
                        onclick: move |_| careful(Do::Restart),
                        Icon { svg: icon::RELOAD }
                        "Reiniciar"
                    }
                }
            }
            match tab() {
                Tab::Friends => rsx! { Friends { view: view.clone() } },
                Tab::Settings => rsx! { Settings { view: view.clone() } },
                Tab::Addons => rsx! { Addons { view: view.clone() } },
                Tab::Backups => rsx! { Backups { view: view.clone() } },
                Tab::Console => rsx! { Console { id: id(), on: matches!(view.phase, Phase::On | Phase::Starting(_)) } },
            }
        }
        if let Some(what) = asking() {
            Confirm {
                title: if what == Do::Stop { "¿Apagar con gente jugando?" } else { "¿Reiniciar con gente jugando?" },
                text: if what == Do::Stop {
                    format!("{} {} del juego. Antes se guarda el mundo.", words::names(&players, 3), if players.len() == 1 { "saldrá" } else { "saldrán" })
                } else {
                    format!("{} {} que volver a entrar cuando termine. Antes se guarda el mundo.", words::names(&players, 3), if players.len() == 1 { "tendrá" } else { "tendrán" })
                },
                action: if what == Do::Stop { "Apagar" } else { "Reiniciar" },
                doing: "",
                onaccept: move |_| {
                    asking.set(None);
                    act(what);
                },
                onclose: move |_| asking.set(None),
            }
        }
    }
}
