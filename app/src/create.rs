//! Crear un servidor: todo en una página, con lo importante ya elegido.

use crate::app::{Page, SNAP, open};
use crate::camp::{Camp, Light};
use crate::settings::Rules;
use crate::ui::{Flames, Icon, Memory, Segments, Wait, attempt, check, icon, js, tell};
use crate::{engine, words};
use dioxus::prelude::*;
use motor::art::Flame;
use motor::profile::Value;
use motor::worlds::World;
use motor::{NewServer, worlds};
use std::collections::BTreeMap;

#[component]
pub fn Create() -> Element {
    let games = engine().games();
    let mut game = use_signal(|| games[0].id.clone());
    let options = games.iter().map(|g| (g.id.clone(), g.name.clone())).collect::<Vec<_>>();
    // Con otro juego, el formulario empieza de cero.
    rsx! {
        for id in [game()] {
            Form { key: "{id}", game: id.clone(),
                if games.len() > 1 {
                    fieldset {
                        legend { "Juego" }
                        Segments { label: "Juego", options: options.clone(), value: id, onchange: move |id| game.set(id) }
                    }
                }
            }
        }
    }
}

/// El primer color que no use otro servidor.
fn spare_flame() -> Flame {
    let snap = SNAP.peek();
    let used = |f: &Flame| snap.servers.iter().any(|s| s.record.flame == *f);
    Flame::ALL.into_iter().find(|f| !used(f)).unwrap_or_default()
}

#[component]
fn Form(game: String, children: Element) -> Element {
    let game = use_hook(|| engine().game(&game).expect("sale de la lista de juegos"));
    let templates = use_hook(|| engine().templates(&game.id));
    let total = use_hook(motor::total_memory);
    let mut name = use_signal(String::new);
    let mut flame = use_signal(spare_flame);
    let mut template = use_signal(|| templates[0].id.clone());
    let mut kind = use_signal(|| game.kinds[0].id.clone());
    let mut picked = use_signal(|| None::<String>);
    let mut own = use_signal(|| false);
    let mut world = use_signal(|| None::<World>);
    // Lo que se cambió a mano, por encima de la plantilla.
    let mut touched = use_signal(BTreeMap::<String, Value>::new);
    let mut memory = use_signal(|| motor::suggested_memory(total));
    let mut terms = use_signal(|| false);
    let mut tried = use_signal(|| false);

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

    let from_template = templates.iter().find(|t| t.id == template()).map(|t| t.settings.clone()).unwrap_or_default();
    let mut settings = from_template;
    settings.extend(touched());
    let now = version().unwrap_or_default();
    let missing_name = tried() && name().trim().is_empty();
    let missing_terms = tried() && game.terms.is_some() && !terms();
    let missing_world = tried() && own() && world().is_none();
    let kind_name = game.kind(&kind()).map_or("", |k| &k.name).to_string();

    let submit = {
        let settings = settings.clone();
        move |e: FormEvent| {
            e.prevent_default();
            tried.set(true);
            if name().trim().is_empty() || (own() && world().is_none()) || (game.terms.is_some() && !terms()) {
                // Lleva a lo primero que falte.
                js("requestAnimationFrame(() => document.querySelector('[aria-invalid=\"true\"]')?.focus())");
                return;
            }
            let Some(version) = version() else {
                tell("Todavía no se sabe qué versiones hay. Revisa tu conexión y prueba otra vez.".into());
                return;
            };
            let mut settings = settings.clone();
            if own() {
                settings.retain(|key, _| game.setting(key).is_some_and(|s| !s.creation));
            }
            let new = NewServer {
                name: name(),
                flame: flame(),
                game: game.id.clone(),
                kind: kind(),
                version,
                settings,
                memory: memory(),
                world: world().filter(|_| own()).map(|w| w.folder),
                terms: terms(),
            };
            if let Some(id) = check(engine().create(new)) {
                open(Page::Server(id));
            }
        }
    };
    rsx! {
        Camp { flame: flame(), light: Light::High,
            div { class: "camp-name",
                h1 { "data-long": if name().chars().count() > 18 { "" },
                    if name().trim().is_empty() { "Un servidor nuevo" } else { "{name}" }
                }
            }
        }
        div { class: "page",
            form { class: "create", onsubmit: submit, novalidate: true,
                div { class: "form",
                    {children}
                    div { class: "stack",
                        div { class: "field",
                            label { r#for: "nombre", "Nombre" }
                            input {
                                id: "nombre",
                                class: "input",
                                maxlength: "32",
                                autocomplete: "off",
                                placeholder: "El que verán tus amigos",
                                aria_invalid: missing_name,
                                aria_describedby: "nombre-ayuda",
                                value: "{name}",
                                oninput: move |e| name.set(e.value()),
                            }
                            p { id: "nombre-ayuda", class: "help", "data-error": if missing_name { "" },
                                if missing_name { "Ponle un nombre." } else { "Lo puedes cambiar después." }
                            }
                        }
                        div { class: "field",
                            span { class: "label", "Color del fuego" }
                            Flames { value: flame(), onchange: move |f| flame.set(f) }
                        }
                    }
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
                            for k in &game.kinds {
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
                    details { class: "more",
                        summary {
                            div {
                                strong { "Más opciones" }
                                span { class: "small muted", if own() { "Memoria" } else { "Memoria, semilla y terreno" } }
                            }
                            Icon { svg: icon::CHEVRON }
                        }
                        div { class: "more-body",
                            div { class: "field",
                                span { class: "label", "Memoria" }
                                Memory { value: memory(), total, onchange: move |mb| memory.set(mb) }
                                p { class: "help", "Lo que puede gastar como máximo. Deja sitio para tu propio juego." }
                            }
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
                }
                aside { class: "summary",
                    h2 { "{kind_name} {now}" }
                    dl { class: "facts",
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
                        dt { "Memoria" }
                        dd { {words::memory(memory())} }
                    }
                    if let Some(conditions) = &game.terms {
                        div { class: "field",
                            label { class: "check",
                                input {
                                    r#type: "checkbox",
                                    aria_invalid: missing_terms,
                                    checked: terms(),
                                    onchange: move |e| terms.set(e.checked()),
                                }
                                span { class: "small",
                                    "Acepto "
                                    a { class: "link", href: "{conditions.url}", "{conditions.label}" }
                                    "."
                                }
                            }
                            p { class: "help", "data-error": "", role: "alert",
                                if missing_terms { "Sin aceptarlas, el servidor no arranca." }
                            }
                        }
                    }
                    button { class: "btn btn-main", r#type: "submit", "Crear servidor" }
                }
            }
        }
    }
}

#[component]
fn Choice(
    group: String,
    title: String,
    about: String,
    on: bool,
    #[props(default)] locked: bool,
    onpick: EventHandler<()>,
) -> Element {
    rsx! {
        label { class: "option",
            div {
                strong { "{title}" }
                if !about.is_empty() {
                    p { "{about}" }
                }
            }
            input { r#type: "radio", name: "{group}", checked: on, disabled: locked, onchange: move |_| onpick.call(()) }
        }
    }
}

/// Los mundos de este PC, o cualquier otra carpeta.
#[component]
fn Worlds(game: String, version: String, chosen: Option<World>, missing: bool, onpick: EventHandler<World>) -> Element {
    let mut list = use_signal(|| engine().worlds(&game));
    let elsewhere = move |_| {
        spawn(async move {
            let window = dioxus::desktop::window();
            let dialog = rfd::AsyncFileDialog::new().set_title("Elige la carpeta del mundo").set_parent(&window.window);
            let Some(folder) = dialog.pick_folder().await else { return };
            match worlds::read(folder.path()) {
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
        let played = chrono::DateTime::from_timestamp_millis(w.last_played).filter(|_| w.last_played > 0).map(|at| {
            format!(", jugado {}", words::day(at.with_timezone(&chrono::Local).naive_local(), chrono::Local::now().naive_local()))
        });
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
