//! Traer un servidor que ya existía: de una carpeta, de un modpack descargado
//! o de algo exportado desde otro bonfire.

use crate::create::{Basics, Draft, Extras, Summary};
use crate::shop::Picked;
use crate::ui::{Icon, Notice, Pic, Wait, go, icon};
use crate::{engine, pick, pics, words};
use dioxus::prelude::*;
use motor::profile::Profile;
use motor::{Found, NewWay, Shape};
use std::path::PathBuf;

/// «Forge 1.20.1, 219 mods», con lo que se sepa.
fn about(game: &Profile, found: &Found) -> String {
    let kind = game.kind(&found.kind).ok();
    let mut text = format!("{} {}", kind.map_or("", |k| &k.name), found.version).trim().to_string();
    if found.mods > 0 {
        let one = kind.and_then(|k| k.addons.as_ref()).map_or("mod", |a| &a.one);
        text += &format!(", {} {one}{}", found.mods, if found.mods == 1 { "" } else { "s" });
    }
    text
}

fn picture(found: &Found) -> String {
    found.icon.as_ref().map(|raw| pics::link("image/png", raw)).unwrap_or_default()
}

#[component]
pub fn Import(draft: Draft, nearby: Signal<Option<Vec<Found>>>) -> Element {
    let game = draft.game;
    let mut chosen = use_signal(|| None::<Found>);
    let looking = use_signal(|| false);
    use_future(move || async move {
        if nearby.peek().is_none() {
            let list = engine().nearby(&game.id).await;
            nearby.set(Some(list));
        }
    });
    let mut take = move |found: Found| {
        let mut memory = draft.memory;
        draft.suggest(&found.name);
        memory.set(found.memory);
        chosen.set(Some(found));
    };
    let look = move |path: PathBuf| go(looking, async move { engine().look(&game.id, &path).await }, take);
    if let Some(found) = chosen() {
        let again = found.path.clone();
        return rsx! {
            Review {
                draft,
                found,
                looking: looking(),
                onagain: move |_| look(again.clone()),
                onchange: move |found| chosen.set(Some(found)),
                onback: move |_| chosen.set(None),
            }
        };
    }
    rsx! {
        div { class: "stack narrow",
            div { class: "row",
                button {
                    r#type: "button",
                    class: "btn btn-main",
                    aria_busy: looking(),
                    onclick: move |_| async move {
                        if let Some(path) = pick::folder("Elige la carpeta del servidor").await {
                            look(path);
                        }
                    },
                    Icon { svg: icon::FOLDER }
                    "Elegir una carpeta"
                }
                button {
                    r#type: "button",
                    class: "btn",
                    aria_busy: looking(),
                    onclick: move |_| async move {
                        if let Some(path) = pick::file("Elige el archivo", "Servidores y modpacks", &["zip", "mrpack"]).await {
                            look(path);
                        }
                    },
                    Icon { svg: icon::ARCHIVE }
                    "Elegir un archivo"
                }
            }
            p { class: "muted", "Sirve la carpeta de cualquier servidor, un modpack descargado o algo exportado desde bonfire." }
            section { class: "stack",
                h2 { "En este PC" }
                match nearby() {
                    None => rsx! { p { class: "muted", role: "status", "Buscando servidores " Wait {} } },
                    Some(list) if list.is_empty() => rsx! {
                        p { class: "muted", "No encontré ninguno. Si lo tienes en otro sitio, elige su carpeta." }
                    },
                    Some(list) => rsx! {
                        ul { class: "list hits",
                            for found in list {
                                li { key: "{found.path.display()}",
                                    button { r#type: "button", class: "hit", onclick: { let found = found.clone(); move |_| take(found.clone()) },
                                        Pic { src: picture(&found), pixels: true, svg: icon::FOLDER }
                                        span { class: "hit-text",
                                            strong { "{found.name}" }
                                            span { class: "hit-about", {about(game, &found)} }
                                            span { class: "hit-facts", "{found.path.display()}" }
                                        }
                                        span { class: "hit-side nums",
                                            span { {words::size(found.size)} }
                                            if found.running {
                                                span { "Encendido" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

/// Lo que se averiguó, antes de copiar nada.
#[component]
fn Review(
    draft: Draft,
    found: Found,
    looking: bool,
    onagain: EventHandler<()>,
    onchange: EventHandler<Found>,
    onback: EventHandler<()>,
) -> Element {
    let game = draft.game;
    // Solo se pregunta la versión si no hubo forma de saberla.
    let unknown = use_hook(|| found.version.is_empty());
    let versions = use_resource(move || async move {
        match (unknown, game.kinds.iter().find(|k| k.id == "vanilla")) {
            (true, Some(kind)) => engine().releases(&game.id, &kind.id).await.unwrap_or_default(),
            _ => vec![],
        }
    });
    let missing = draft.tried() && found.version.trim().is_empty();
    let heavy = found.mods >= 40;
    let send = found.clone();
    let typed = found.clone();
    let kind = game.kind(&found.kind).ok();
    let addons = kind.and_then(|k| k.addons.as_ref());
    rsx! {
        form {
            class: "create",
            novalidate: true,
            onsubmit: move |e| {
                e.prevent_default();
                let ready = !send.version.trim().is_empty();
                draft.send(heavy, send.accepted, ready, || Some(NewWay::Import(Box::new(send.clone()))));
            },
            div { class: "form",
                div { class: "stack",
                    Picked { src: picture(&found), pixels: true, title: found.name.clone(), about: "{found.path.display()}",
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| onback.call(()), "Elegir otro" }
                    }
                    p { class: "small muted", "Se hace una copia: el original se queda como está." }
                    if found.running {
                        Notice { title: "Está encendido", text: "Apágalo donde lo abriste para poder copiarlo entero.",
                            button { r#type: "button", class: "btn btn-s", aria_busy: looking, onclick: move |_| onagain.call(()),
                                if looking { "Mirando" Wait {} } else { "Volver a mirar" }
                            }
                        }
                    }
                    if unknown {
                        div { class: "field version",
                            label { r#for: "version", "Versión de {game.name}" }
                            input {
                                id: "version",
                                class: "input",
                                list: "versiones",
                                autocomplete: "off",
                                aria_invalid: missing,
                                aria_describedby: "version-ayuda",
                                value: "{found.version}",
                                oninput: move |e| {
                                    let mut typed = typed.clone();
                                    typed.version = e.value().trim().into();
                                    onchange.call(typed);
                                },
                            }
                            datalist { id: "versiones",
                                for r in versions().unwrap_or_default() {
                                    option { key: "{r.version}", value: "{r.version}" }
                                }
                            }
                            p { id: "version-ayuda", class: "help", "data-error": if missing { "" },
                                "No encontré la versión en sus archivos: escribe la que usabas para entrar."
                            }
                        }
                    }
                }
                Basics { draft }
                Extras { draft, heavy }
            }
            Summary {
                draft,
                heavy,
                title: "{kind.map_or(\"\", |k| &k.name)} {found.version}",
                action: "Importar",
                accepted: found.accepted,
                locked: found.running,
                if let (Some(rules), true) = (addons, found.mods > 0) {
                    dt { "{rules.title}" }
                    dd { "{found.mods}" }
                }
                dt { "Mundo" }
                dd { if found.has_world { "El que ya tiene" } else { "Uno nuevo" } }
                dt { if found.shape == Shape::Pack { "Se descarga" } else { "Se copia" } }
                dd { {words::size(found.size)} }
            }
        }
    }
}
