//! Plugins y mods: buscar, añadir, apagar y quitar.

use crate::ui::{Icon, Notice, Wait, attempt, check, go, icon};
use crate::{engine, words};
use dioxus::prelude::*;
use motor::addons::{Addon, Hit};
use motor::profile::Addons as Rules;
use motor::{Phase, ServerView};
use std::time::Duration;
use tokio::time::sleep;

#[component]
pub fn Addons(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let mut text = use_signal(String::new);
    let renewing = use_signal(|| false);
    let mut renewed = use_signal(|| None::<Vec<String>>);
    let hits = use_resource({
        let id = id.clone();
        move || {
            let (id, text) = (id.clone(), text().trim().to_string());
            async move {
                // Se espera a que deje de escribir.
                if !text.is_empty() {
                    sleep(Duration::from_millis(250)).await;
                }
                attempt(async move { engine().search_addons(&id, &text).await }).await
            }
        }
    });
    let record = &view.record;
    let rules = engine().game(&record.game).ok().and_then(|g| g.kind(&record.kind).ok()?.addons.clone());
    let Some(rules) = rules else { return rsx! {} };
    let searching = !text().trim().is_empty();
    let locked = view.phase.alive();
    let ready = !matches!(view.phase, Phase::Installing | Phase::NotInstalled(_));
    let installed = |hit: &Hit| record.addons.iter().any(|a| a.project == hit.project_id);
    let shared: Vec<&str> = record.addons.iter().filter(|a| a.friends).map(|a| a.title.as_str()).collect();
    rsx! {
        div { class: "stack narrow",
            div { class: "field",
                label { r#for: "buscar", "Buscar {rules.title.to_lowercase()} para la {record.version}" }
                input {
                    id: "buscar",
                    class: "input",
                    r#type: "search",
                    autocomplete: "off",
                    spellcheck: "false",
                    placeholder: "Nombre o para qué sirve, en inglés",
                    value: "{text}",
                    oninput: move |e| text.set(e.value()),
                }
            }
            if !searching && !view.addons.is_empty() {
                section { class: "stack",
                    div { class: "spread",
                        h2 { "Instalados" }
                        div { class: "row",
                            p { class: "small muted", role: "status",
                                if locked {
                                    "Para cambiarlos, apaga antes el servidor."
                                } else {
                                    match renewed().as_deref() {
                                        Some([]) => "No hay nada nuevo por ahora.".to_string(),
                                        Some([one]) => format!("Se actualizó {one}."),
                                        Some(all) => format!("Se actualizaron {}.", words::names(all, 3)),
                                        None => String::new(),
                                    }
                                }
                            }
                            button {
                                class: "btn btn-s",
                                aria_busy: renewing(),
                                disabled: locked,
                                onclick: {
                                    let id = id.clone();
                                    move |_| {
                                        let id = id.clone();
                                        renewed.set(None);
                                        go(renewing, async move { engine().update_addons(&id).await }, move |fresh| renewed.set(Some(fresh)));
                                    }
                                },
                                if renewing() { "Buscando" Wait {} } else { Icon { svg: icon::RELOAD } "Buscar versiones nuevas" }
                            }
                        }
                    }
                    if !shared.is_empty() {
                        Notice { text: "Tus amigos también tienen que instalar {words::names(&shared, 4)}. Lo verán en su Fogata." }
                    }
                    ul { class: "list",
                        for addon in view.addons.clone() {
                            li { key: "{addon.file}", class: "item",
                                Installed { id: id.clone(), addon, locked, one: rules.one.clone(), version: record.version.clone() }
                            }
                        }
                    }
                }
            }
            section { class: "stack",
                h2 { if searching { "Resultados" } else { "Los más descargados" } }
                match hits() {
                    None => rsx! { p { class: "muted", "Buscando " Wait {} } },
                    Some(None) => rsx! { p { class: "muted", "No se pudo buscar. Revisa tu conexión y prueba otra vez." } },
                    Some(Some(list)) if list.is_empty() => rsx! {
                        p { class: "muted", "Ningún {rules.one} coincide con «{text}» en la {record.version}. Prueba con otra palabra." }
                    },
                    Some(Some(list)) => rsx! {
                        ul { class: "list",
                            for hit in list {
                                li { key: "{hit.project_id}", class: "item",
                                    Found { id: id.clone(), have: installed(&hit), ready, rules: rules.clone(), hit }
                                }
                            }
                        }
                    },
                }
                p { class: "small muted", "Vienen de ", a { class: "link", href: "https://modrinth.com", "Modrinth" } ". Son obra de otras personas: añade solo los que conozcas o tengan muchas descargas." }
            }
        }
    }
}

#[component]
fn Installed(id: String, addon: Addon, locked: bool, one: String, version: String) -> Element {
    let about = match &addon.record {
        Some(r) if r.waiting => format!("Apagado: no se encontró para la {version}."),
        Some(r) if r.dependency => format!("Versión {}. Lo necesita otro {one}.", r.version),
        Some(r) => format!("Versión {}", r.version),
        None => "Lo pusiste tú en la carpeta".into(),
    };
    let (title, file, other) = (addon.title().to_string(), addon.file.clone(), addon.file.clone());
    let same = id.clone();
    rsx! {
        div {
            h3 { "{title}" }
            p { "{about}" }
        }
        div { class: "row",
            input {
                class: "switch",
                r#type: "checkbox",
                role: "switch",
                aria_label: "Usar {title}",
                title: if addon.enabled { "Apagarlo sin quitarlo" } else { "Volver a usarlo" },
                checked: addon.enabled,
                disabled: locked,
                onchange: move |e| _ = check(engine().enable_addon(&id, &file, e.checked())),
            }
            button {
                class: "btn btn-quiet btn-s btn-icon",
                aria_label: "Quitar {title}",
                title: "Quitar",
                disabled: locked,
                onclick: move |_| _ = check(engine().remove_addon(&same, &other)),
                Icon { svg: icon::TRASH }
            }
        }
    }
}

#[component]
fn Found(id: String, hit: Hit, have: bool, ready: bool, rules: Rules) -> Element {
    let busy = use_signal(|| false);
    let wanted = hit.clone();
    rsx! {
        div {
            h3 { a { class: "link", href: "https://modrinth.com/{rules.project_type}/{hit.slug}", "{hit.title}" } }
            p { "{hit.description}" }
            p { class: "nums",
                "{words::downloads(hit.downloads)}, de {hit.author}."
                if hit.needed_by_friends() {
                    " Tus amigos también tienen que instalarlo."
                }
            }
        }
        button {
            class: "btn btn-s",
            aria_label: if have { "{hit.title} ya está añadido" } else { "Añadir {hit.title}" },
            aria_busy: busy(),
            disabled: have || !ready,
            onclick: move |_| {
                let (id, hit) = (id.clone(), wanted.clone());
                go(busy, async move { engine().add_addon(&id, &hit).await }, |_| ());
            },
            if busy() { "Añadiendo" Wait {} } else if have { "Añadido" } else { "Añadir" }
        }
    }
}
