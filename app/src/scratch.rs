//! Un servidor desde cero: cómo se juega, de qué tipo y en qué mundo.

use crate::create::{Basics, Choice, Draft, Extras, Summary};
use crate::settings::Rules;
use crate::ui::{Wait, attempt, tell};
use crate::world::{Origin, use_start};
use crate::{engine, words};
use dioxus::prelude::*;
use motor::NewWay;
use motor::profile::Value;
use motor::sources::Release;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[component]
pub fn Scratch(draft: Draft) -> Element {
    let game = draft.game;
    let templates = use_hook(|| engine().templates(&game.id));
    let mut template = use_signal(|| templates[0].id.clone());
    let mut kind = use_signal(|| game.kinds[0].id.clone());
    // La versión elegida a mano, y para qué mundo: con otro se vuelve a la suya.
    let mut picked = use_signal(|| None::<(Option<PathBuf>, String)>);
    let start = use_start();
    // Lo que se cambió a mano, por encima de la plantilla.
    let mut touched = use_signal(BTreeMap::<String, Value>::new);

    let releases = use_resource(move || {
        let kind = kind();
        attempt(async move { engine().releases(&game.id, &kind).await })
    });
    let releases_now = use_memo(move || releases().flatten().unwrap_or_default());
    let world = use_memo(move || start.world(&releases_now.read()));
    let version = use_memo(move || {
        let (all, world) = (releases_now.read(), world());
        let by_hand = picked().filter(|(of, _)| *of == world.as_ref().map(|w| w.folder.clone())).map(|(_, version)| version);
        let fits: Vec<&Release> = all.iter().filter(|r| world.as_ref().is_none_or(|w| w.fits(&r.version))).collect();
        let stable = |r: &&&Release| !r.testing;
        // De entrada, la más nueva que ya sea estable. Para seguir un mundo, la
        // más cercana a la suya: así no cambia nada al abrirlo.
        let usual = match &world {
            Some(w) if w.version.is_some() => fits.iter().rev().find(stable).or(fits.last()),
            _ => fits.iter().find(stable).or(fits.first()),
        };
        fits.iter().find(|r| Some(&r.version) == by_hand.as_ref()).or(usual).map(|r| r.version.clone())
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
    let missing_world = draft.tried() && !start.is_new() && world().is_none();
    let keeps = world().is_some() && start.keeps();
    let chosen = game.kind(&kind()).ok();
    let kind_name = chosen.map_or("", |k| &k.name);
    // Los que llevan mods piden más memoria que los de plugins.
    let heavy = chosen.and_then(|k| k.addons.as_ref()).is_some_and(|a| a.project_type == "mod");

    let submit = {
        let settings = settings.clone();
        move |e: FormEvent| {
            e.prevent_default();
            draft.send(heavy, false, start.is_new() || world().is_some(), || {
                let Some(version) = version() else {
                    tell("Todavía no se sabe qué versiones hay. Revisa tu conexión y prueba otra vez.".into());
                    return None;
                };
                let mut settings = settings.clone();
                // Lo de un mundo nuevo no le sirve a uno que ya está hecho.
                if world().is_some() {
                    settings.retain(|key, _| !keeps && game.setting(key).is_some_and(|s| !s.creation && !s.asked));
                }
                Some(NewWay::Scratch { kind: kind(), version, settings, world: world().map(|w| w.folder) })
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
                                on: !keeps && template() == t.id,
                                locked: keeps,
                                onpick: { let id = t.id.clone(); move |_| { template.set(id.clone()); touched.set(BTreeMap::new()); } },
                            }
                        }
                    }
                    p { class: "small muted",
                        if keeps {
                            "Ese mundo sigue con sus propias reglas: puedes cambiarlas después en Ajustes."
                        } else {
                            "Es solo el punto de partida: cada regla se cambia después en Ajustes."
                        }
                    }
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
                            onchange: move |e| picked.set(Some((world().map(|w| w.folder), e.value()))),
                            if releases_now.read().is_empty() {
                                option { if releases().is_none() { "Buscando versiones" } else { "No se pudieron consultar" } }
                            }
                            for r in releases_now() {
                                option {
                                    key: "{r.version}",
                                    value: "{r.version}",
                                    selected: r.version == now,
                                    disabled: world().is_some_and(|w| !w.fits(&r.version)),
                                    "{r.version}"
                                    if r.testing { " (de prueba)" }
                                }
                            }
                        }
                        p { id: "version-ayuda", class: "help", "Tus amigos tienen que usar la misma." }
                    }
                }
                Origin { draft, start, releases: releases_now, version: now.clone(), missing: missing_world,
                    div {
                        for rule in game.settings.iter().filter(|s| (s.creation || s.asked) && s.target(&now).is_some()) {
                            Rules {
                                key: "{rule.key}",
                                rule: rule.clone(),
                                value: game.value(rule, &settings).clone(),
                                onchange: { let key = rule.key.clone(); move |v| _ = touched.write().insert(key.clone(), v) },
                            }
                        }
                    }
                }
                Extras { draft, heavy }
            }
            Summary { draft, title: "{kind_name} {now}", heavy, action: "Crear servidor",
                dt { "Mundo" }
                dd { {world().map_or("Uno nuevo".into(), |w| w.name)} }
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
