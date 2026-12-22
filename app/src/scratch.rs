//! Un servidor desde cero: cómo se juega, de qué tipo y en qué mundo.

use crate::create::{Basics, Choice, Draft, Extras, Summary};
use crate::settings::Rules;
use crate::ui::{Icon, Wait, attempt, icon, tell};
use crate::{engine, pick, words};
use dioxus::prelude::*;
use motor::profile::Value;
use motor::worlds::World;
use motor::{NewWay, worlds};
use std::collections::BTreeMap;

#[component]
pub fn Scratch(draft: Draft) -> Element {
    let game = draft.game;
    let templates = use_hook(|| engine().templates(&game.id));
    let mut template = use_signal(|| templates[0].id.clone());
    let mut kind = use_signal(|| game.kinds[0].id.clone());
    let mut picked = use_signal(|| None::<String>);
    let mut own = use_signal(|| false);
    let mut world = use_signal(|| None::<World>);
    // Lo que se cambió a mano, por encima de la plantilla.
    let mut touched = use_signal(BTreeMap::<String, Value>::new);

    let releases = use_resource(move || {
        let kind = kind();
        attempt(async move { engine().releases(&game.id, &kind).await })
    });
    let releases_now = use_memo(move || releases().flatten().unwrap_or_default());
    // De entrada, la más nueva que ya sea estable.
    let version = use_memo(move || {
        let all = releases_now.read();
        picked()
            .filter(|v| all.iter().any(|r| r.version == *v))
            .or_else(|| all.iter().find(|r| !r.testing).or(all.first()).map(|r| r.version.clone()))
    });
    let sizes = use_resource(move || {
        let (kind, version) = (kind(), version());
        async move {
            let version = version?;
            attempt(async move { engine().downloads(&game.id, &kind, &version).await }).await
        }
    });

    let mut settings = templates.iter().find(|t| t.id == template()).map(|t| t.settings.clone()).unwrap_or_default();
    settings.extend(touched());
    let now = version().unwrap_or_default();
    let missing_world = draft.tried() && own() && world().is_none();
    let chosen = game.kind(&kind()).ok();
    let kind_name = chosen.map_or("", |k| &k.name);
    // Los que llevan mods piden más memoria que los de plugins.
    let heavy = chosen.and_then(|k| k.addons.as_ref()).is_some_and(|a| a.project_type == "mod");

    let submit = {
        let settings = settings.clone();
        move |e: FormEvent| {
            e.prevent_default();
            draft.send(heavy, false, !own() || world().is_some(), || {
                let Some(version) = version() else {
                    tell("Todavía no se sabe qué versiones hay. Revisa tu conexión y prueba otra vez.".into());
                    return None;
                };
                let mut settings = settings.clone();
                if own() {
                    settings.retain(|key, _| game.setting(key).is_some_and(|s| !s.creation));
                }
                Some(NewWay::Scratch { kind: kind(), version, settings, world: world().filter(|_| own()).map(|w| w.folder) })
            });
        }
    };
    rsx! {
        form { class: "create", onsubmit: submit, novalidate: true,
            div { class: "form",
                Basics { draft }
                fieldset {
                    legend { "Cómo quieren jugar" }
                    div { class: "options",
                        for t in &templates {
                            Choice {
                                key: "{t.id}",
                                group: "plantilla",
                                title: t.name.clone(),
                                about: t.summary.clone(),
                                on: template() == t.id,
                                onpick: { let id = t.id.clone(); move |_| { template.set(id.clone()); touched.set(BTreeMap::new()); } },
                            }
                        }
                    }
                    p { class: "small muted", "Es solo el punto de partida: cada regla se cambia después en Ajustes." }
                }
                fieldset {
                    legend { "Tipo de servidor" }
                    div { class: "options",
                        for k in game.kinds.iter().filter(|k| !k.hidden) {
                            Choice {
                                key: "{k.id}",
                                group: "tipo",
                                title: k.name.clone(),
                                about: k.summary.clone(),
                                on: kind() == k.id,
                                onpick: { let id = k.id.clone(); move |_| kind.set(id.clone()) },
                            }
                        }
                    }
                    div { class: "field version",
                        label { r#for: "version", "Versión de {game.name}" }
                        select {
                            id: "version",
                            class: "select",
                            aria_describedby: "version-ayuda",
                            disabled: releases_now.read().is_empty(),
                            onchange: move |e| picked.set(Some(e.value())),
                            if releases_now.read().is_empty() {
                                option { if releases().is_none() { "Buscando versiones" } else { "No se pudieron consultar" } }
                            }
                            for r in releases_now() {
                                option { key: "{r.version}", value: "{r.version}", selected: r.version == now,
                                    "{r.version}"
                                    if r.testing { " (de prueba)" }
                                }
                            }
                        }
                        p { id: "version-ayuda", class: "help", "Tus amigos tienen que usar la misma." }
                    }
                }
                if game.import.is_some() {
                    fieldset {
                        legend { "Mundo" }
                        div { class: "options",
                            Choice { group: "mundo", title: "Empezar uno nuevo", about: "", on: !own(), onpick: move |_| own.set(false) }
                            Choice { group: "mundo", title: "Seguir uno que ya tengo", about: "Se copia: el original se queda como está.", on: own(), onpick: move |_| own.set(true) }
                        }
                        if own() {
                            Worlds { game: game.id.clone(), version: now.clone(), chosen: world(), missing: missing_world, onpick: move |w| world.set(Some(w)) }
                        }
                    }
                }
                Extras { draft, heavy, more: if own() { "" } else { ", semilla y terreno" },
                    if !own() {
                        div {
                            for rule in game.settings.iter().filter(|s| s.creation && s.target(&now).is_some()) {
                                Rules {
                                    key: "{rule.key}",
                                    rule: rule.clone(),
                                    value: game.value(rule, &settings).clone(),
                                    onchange: { let key = rule.key.clone(); move |v| _ = touched.write().insert(key.clone(), v) },
                                }
                            }
                        }
                    }
                }
            }
            Summary { draft, title: "{kind_name} {now}", heavy, action: "Crear servidor",
                match sizes() {
                    Some(Some(list)) => rsx! {
                        for (what, size) in list {
                            dt { key: "{what}", "Descarga de {what.trim_end_matches(&now).trim_end()}" }
                            dd { {size.map_or("tamaño sin indicar".into(), words::size)} }
                        }
                    },
                    Some(None) => rsx! { dt { "Descarga" } dd { "No se pudo consultar" } },
                    None => rsx! { dt { "Descarga" } dd { Wait {} } },
                }
            }
        }
    }
}

/// Los mundos de este PC, o cualquier otra carpeta.
#[component]
fn Worlds(game: String, version: String, chosen: Option<World>, missing: bool, onpick: EventHandler<World>) -> Element {
    let mut list = use_signal(|| engine().worlds(&game));
    let elsewhere = move |_| {
        spawn(async move {
            let Some(folder) = pick::folder("Elige la carpeta del mundo").await else { return };
            match worlds::read(&folder) {
                Ok(world) => {
                    if !list.read().iter().any(|w| w.folder == world.folder) {
                        list.write().insert(0, world.clone());
                    }
                    onpick.call(world);
                }
                Err(_) => tell(
                    "En esa carpeta no hay un mundo de Minecraft: tiene que ser la que lleva dentro el archivo level.dat.".into(),
                ),
            }
        });
    };
    let about = |w: &World| {
        let made = w.version.as_ref().map_or("Versión desconocida".into(), |v| format!("Versión {v}"));
        let played = chrono::DateTime::from_timestamp_millis(w.last_played)
            .filter(|_| w.last_played > 0)
            .map(|at| format!(", jugado {}", words::date(at.with_timezone(&chrono::Local).naive_local())));
        if w.fits(&version) {
            format!("{made}{}", played.unwrap_or_default())
        } else {
            format!("{made}: elige esa o una más nueva para usarlo")
        }
    };
    rsx! {
        div { class: "stack",
            if list.read().is_empty() {
                p { class: "muted", "No encontré mundos de Minecraft en este PC. Si lo tienes en otro sitio, elige su carpeta." }
            } else {
                div { class: "options worlds",
                    for w in list() {
                        Choice {
                            key: "{w.folder.display()}",
                            group: "mundo-propio",
                            title: w.name.clone(),
                            about: about(&w),
                            on: chosen.as_ref().is_some_and(|c| c.folder == w.folder),
                            locked: !w.fits(&version),
                            onpick: move |_| onpick.call(w.clone()),
                        }
                    }
                }
            }
            div { class: "row",
                button { r#type: "button", class: "btn btn-s", aria_invalid: missing, onclick: elsewhere,
                    Icon { svg: icon::FOLDER }
                    "Elegir otra carpeta"
                }
                p { class: "help small", "data-error": "", role: "alert", if missing { "Elige qué mundo quieres usar." } }
            }
        }
    }
}
