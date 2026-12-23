//! «Jugar»: abre el juego ya dentro del servidor o, si no está claro con qué,
//! lo pregunta una vez.

use crate::instance::{Ask, ask};
use crate::ui::{Dialog, Icon, Pic, Wait, attempt, go, icon, say};
use crate::{engine, pics, words};
use dioxus::prelude::*;
use engine::{HostState, Phase, Snapshot, Way, Whose};
use std::time::{Duration, Instant};
use tokio::time::sleep_until;

/// Lo que tarda en verse el launcher. Hasta entonces parece que no pasó nada.
const OPENING: Duration = Duration::from_secs(12);

/// El que se está abriendo, y hasta cuándo se dice.
static OPEN: GlobalSignal<Option<(Whose, Instant)>> = Signal::global(|| None);

fn opened(whose: Whose, way: &Way, about: &Entry) {
    *OPEN.write() = Some((whose, Instant::now() + OPENING));
    if !way.direct {
        say(format!("Elige ahí Minecraft {}. En Multijugador, «{}» sale solo.", about.version, about.name));
    }
}

/// Lo que se dice de un servidor en el que se puede entrar.
#[derive(Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub version: String,
    /// Qué hacer si ningún Minecraft de aquí lleva los mods que pide.
    without: Option<String>,
}

impl Entry {
    /// Nada, si ahora mismo no se puede entrar.
    pub fn of(whose: &Whose, snap: &Snapshot) -> Option<Entry> {
        let (name, version, pack, mods, kit) = match whose {
            Whose::Own(id) => {
                let view = snap.servers.iter().find(|s| s.id == *id && s.phase == Phase::On)?;
                let pack = view.record.pack.as_ref().map(|p| words::pack(&p.title, &p.version));
                let kit = engine().has_kit(id).then_some("Prepara uno para tu launcher en la pestaña Mods.");
                (&view.record.name, &view.record.version, pack, view.addons.iter().any(|a| a.for_friends()), kit)
            }
            Whose::Friend(id) => {
                let view = snap.guests.iter().find(|g| g.id == *id)?;
                let news = view.news.as_ref().filter(|n| n.state == HostState::On)?;
                let pack = news.pack.as_ref().map(|p| words::pack(&p.title, &p.version));
                let kit = news.kit.is_some().then_some("Pulsa antes «Preparar para mi launcher», en la página del servidor.");
                (&view.name, &view.version, pack, !news.mods.is_empty(), kit)
            }
        };
        let without = match (pack, kit) {
            (Some(pack), _) => Some(format!("Instala antes {pack} en tu launcher.")),
            (None, Some(kit)) => Some(kit.into()),
            (None, None) => mods.then(|| "Instálalos antes en tu launcher.".into()),
        };
        Some(Entry { name: name.clone(), version: version.clone(), without })
    }
}

#[component]
pub fn PlayButton(whose: ReadSignal<Whose>, #[props(default)] main: bool) -> Element {
    let busy = use_signal(|| false);
    let opening = use_memo(move || OPEN.read().as_ref().is_some_and(|(one, _)| *one == *whose.read()));
    use_effect(move || {
        let Some((_, until)) = OPEN() else { return };
        spawn(async move {
            sleep_until(until.into()).await;
            if OPEN.peek().as_ref().is_some_and(|(_, last)| *last == until) {
                *OPEN.write() = None;
            }
        });
    });
    let play = move |_| {
        if opening() {
            return;
        }
        let whose = whose();
        let asked = whose.clone();
        go(busy, async move { engine().play(&whose).await }, move |way| {
            let about = Entry::of(&asked, &crate::app::SNAP.peek());
            match way.zip(about) {
                Some((way, about)) => opened(asked, &way, &about),
                None => ask(Ask::Play(asked)),
            }
        });
    };
    rsx! {
        button { r#type: "button", class: if main { "btn btn-main" } else { "btn" }, aria_busy: busy() || opening(), onclick: play,
            if busy() || opening() { span { "Abriendo" } Wait {} } else { Icon { svg: icon::PLAY } span { "Jugar" } }
        }
    }
}

/// Qué lleva puesto esa instancia.
fn wears(way: &Way) -> String {
    let mods = match way.mods {
        0 => "sin mods".to_string(),
        1 => "un mod".into(),
        n => format!("{n} mods"),
    };
    match &way.loader {
        Some(loader) if way.mods > 0 => format!("{}, con {loader} y {mods}", way.launcher),
        Some(loader) => format!("{}, con {loader}", way.launcher),
        None => format!("{}, {mods}", way.launcher),
    }
}

/// La ventana para elegir con qué se juega.
#[component]
pub fn Choose(whose: Whose, about: Entry, onclose: EventHandler<()>) -> Element {
    let busy = use_signal(|| false);
    let mut chosen = use_signal(String::new);
    let ways = use_resource({
        let whose = whose.clone();
        move || {
            let whose = whose.clone();
            attempt(async move { engine().ways(&whose).await })
        }
    });
    let ways = ways().map(Option::unwrap_or_default);
    let direct = ways.iter().flatten().any(|w| w.direct);
    let open = {
        let about = about.clone();
        Callback::new(move |id: String| {
            chosen.set(id.clone());
            let (whose, about, asked) = (whose.clone(), about.clone(), whose.clone());
            go(busy, async move { engine().play_with(&whose, &id).await }, move |way| {
                opened(asked, &way, &about);
                onclose.call(());
            });
        })
    };
    rsx! {
        Dialog { title: "¿Con qué quieres jugar?", onclose: move |_| if !busy() { onclose.call(()) },
            match ways {
                None => rsx! { p { class: "muted", role: "status", "Mirando qué hay en este PC " Wait {} } },
                Some(ways) => rsx! {
                    if let Some(without) = about.without.clone().filter(|_| !direct) {
                        p { class: "muted", "Ningún Minecraft de este PC lleva los mods del servidor. {without}" }
                    }
                    if !ways.is_empty() {
                        ul { class: "list hits", aria_busy: busy(),
                            for way in ways {
                                li { key: "{way.id}", Choice { opening: busy() && chosen() == way.id, version: about.version.clone(), way, onpick: open } }
                            }
                        }
                    }
                },
            }
            p { class: "small muted", "¿Ya tienes abierto Minecraft {about.version}? Entra en Multijugador: «{about.name}» sale solo al final de la lista." }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| onclose.call(()), "Cancelar" }
            }
        }
    }
}

#[component]
fn Choice(way: Way, version: String, opening: bool, onpick: EventHandler<String>) -> Element {
    let id = way.id.clone();
    let src = way.icon.as_ref().map(|raw| pics::link("image/png", raw)).unwrap_or_default();
    rsx! {
        button { r#type: "button", class: "hit", onclick: move |_| onpick.call(id.clone()),
            Pic { src, pixels: way.icon.as_deref().is_some_and(pics::tiny), svg: if way.direct { icon::PLAY } else { icon::LINK } }
            span { class: "hit-text",
                strong { "{way.name}" }
                span { class: "hit-about", if way.direct { {wears(&way)} } else { "Lo abre. Elige ahí Minecraft {version}." } }
            }
            span { class: "hit-side nums",
                if opening {
                    span { "Abriendo" Wait {} }
                } else if way.direct {
                    span { "Entra directo" }
                    match way.lacks {
                        0 => rsx! {},
                        1 => rsx! { span { "Le falta un mod" } },
                        n => rsx! { span { "Le faltan {n} mods" } },
                    }
                }
            }
        }
    }
}
