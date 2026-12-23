//! Traer lo que ya existía: la carpeta de un servidor, la instancia de otro
//! launcher, un modpack descargado o algo exportado desde otro bonfire.

use crate::create::{Basics, Choice, Draft, Extras, Summary};
use crate::shop::Picked;
use crate::ui::{Icon, Notice, Pic, Wait, go, icon};
use crate::{engine, pick, pics, words};
use dioxus::prelude::*;
use engine::profile::Profile;
use engine::{Arrivals, Arrived, Found, NewWay, Shape};
use std::path::PathBuf;
use std::time::Duration;
use tokio::time::sleep;

/// Cada cuánto se mira si ya llegó una descarga.
pub const EVERY: Duration = Duration::from_millis(1200);

/// Lo que ya hay en este PC. Buscarlo tarda: con una vez basta.
#[derive(Clone, Copy, PartialEq)]
pub struct Here {
    servers: Signal<Option<Vec<Found>>>,
    instances: Signal<Option<Vec<Found>>>,
}

pub fn use_here() -> Here {
    Here { servers: use_signal(|| None), instances: use_signal(|| None) }
}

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

/// Un archivo casi siempre lo hizo otra persona, y los mods son programas. Los que
/// bonfire descarga de Modrinth, no: esos salen de su página.
pub fn warning(found: &Found) -> Option<&'static str> {
    if !found.path.is_file() {
        return None;
    }
    match found.shape {
        Shape::Server | Shape::Export => Some("Un servidor es un programa: ábrelo solo si te fías de quien lo hizo."),
        Shape::Pack | Shape::Instance if found.own > 0 => {
            Some("Trae mods, que son programas: ábrelo solo si te fías de quien lo hizo.")
        }
        Shape::Pack | Shape::Instance => None,
    }
}

fn picture(found: &Found) -> String {
    found.icon.as_ref().map(|raw| pics::link("image/png", raw)).unwrap_or_default()
}

#[component]
pub fn Import(draft: Draft, here: Here, onpick: EventHandler<Found>) -> Element {
    let game = draft.game;
    let looking = use_signal(|| false);
    let look =
        move |path: PathBuf| go(looking, async move { engine().look(&game.id, &path).await }, move |found| onpick.call(found));
    let Here { mut servers, .. } = here;
    use_future(move || async move {
        if servers.peek().is_none() {
            let list = engine().nearby(&game.id).await;
            servers.set(Some(list));
        }
    });
    rsx! {
        div { class: "stack narrow",
            div { class: "row",
                button {
                    r#type: "button",
                    class: "btn btn-main",
                    aria_busy: looking(),
                    onclick: move |_| async move {
                        if let Some(path) = pick::folder("Elige la carpeta del servidor o de la instancia").await {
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
            p { class: "muted", "Sirve un servidor, una instancia de otro launcher, un modpack descargado o algo exportado desde bonfire." }
            section { class: "stack",
                h2 { "Servidores en este PC" }
                match servers() {
                    None => rsx! { p { class: "muted", role: "status", "Buscando servidores " Wait {} } },
                    Some(list) if list.is_empty() => rsx! {
                        p { class: "muted", "No encontré ninguno. Si lo tienes en otro sitio, elige su carpeta." }
                    },
                    Some(list) => rsx! { Finds { draft, list, onpick } },
                }
            }
            Instances { draft, here, onpick }
            Downloads { draft, onpick, quiet: true }
        }
    }
}

/// Las instancias de otros launchers. Sin ninguna no se dice nada: no todo el
/// mundo los usa.
#[component]
pub fn Instances(draft: Draft, here: Here, onpick: EventHandler<Found>) -> Element {
    let game = draft.game;
    let Here { mut instances, .. } = here;
    use_future(move || async move {
        if instances.peek().is_none() {
            let list = engine().instances(&game.id).await;
            instances.set(Some(list));
        }
    });
    let list = instances().unwrap_or_default();
    if list.is_empty() {
        return rsx! {};
    }
    rsx! {
        section { class: "stack",
            h2 { "Instancias de otros launchers" }
            Finds { draft, list, onpick }
        }
    }
}

/// Lo que hay en Descargas, al momento. Con `quiet` solo aparece si hay algo.
#[component]
pub fn Downloads(draft: Draft, onpick: EventHandler<Found>, #[props(default)] quiet: bool) -> Element {
    let game = draft.game;
    let mut seen = use_signal(|| None::<Arrivals>);
    use_future(move || async move {
        loop {
            let now = engine().arrivals(&game.id).await;
            if seen.peek().as_ref() != Some(&now) {
                seen.set(Some(now));
            }
            sleep(EVERY).await;
        }
    });
    let looked = seen().is_some();
    let Arrivals { list, busy } = seen().unwrap_or_default();
    if quiet && list.is_empty() {
        return rsx! {};
    }
    rsx! {
        section { class: "stack",
            h2 { "En Descargas" }
            if !list.is_empty() {
                ul { class: "list hits",
                    for one in list.iter() {
                        li { key: "{one.path.display()}",
                            match &one.what {
                                Arrived::Server(found) => rsx! { Find { draft, found: (**found).clone(), place: words::file(&one.path), onpick } },
                                Arrived::OnlyList(name) => rsx! {
                                    div { class: "hit", "data-off": "",
                                        Pic { src: "", svg: icon::ARCHIVE }
                                        span { class: "hit-text",
                                            strong { "{name}" }
                                            span { class: "hit-about", "Es el de jugar, que no trae los mods. Falta su «Server Pack»." }
                                            span { class: "hit-facts", {words::file(&one.path)} }
                                        }
                                    }
                                },
                                Arrived::World(..) | Arrived::Addon(..) => rsx! {},
                            }
                        }
                    }
                }
            }
            p { class: "muted", role: "status",
                if busy {
                    "Tu navegador está descargando algo "
                    Wait {}
                } else if looked && list.is_empty() {
                    "Todavía no hay ninguno."
                }
            }
        }
    }
}

#[component]
fn Finds(draft: Draft, list: Vec<Found>, onpick: EventHandler<Found>) -> Element {
    rsx! {
        ul { class: "list hits",
            for found in list {
                li { key: "{found.path.display()}", Find { draft, place: "{found.path.display()}", found, onpick } }
            }
        }
    }
}

/// Uno para elegir. `place` es dónde está.
#[component]
fn Find(draft: Draft, found: Found, place: String, onpick: EventHandler<Found>) -> Element {
    let (src, what, size, running) = (picture(&found), about(draft.game, &found), found.size, found.running);
    let (name, pixels) = (found.name.clone(), found.icon.as_deref().is_some_and(pics::tiny));
    rsx! {
        button { r#type: "button", class: "hit", onclick: move |_| onpick.call(found.clone()),
            Pic { src, pixels, svg: icon::FOLDER }
            span { class: "hit-text",
                strong { "{name}" }
                span { class: "hit-about", "{what}" }
                span { class: "hit-facts", "{place}" }
            }
            span { class: "hit-side nums",
                span { {words::size(size)} }
                if running {
                    span { "Encendido" }
                }
            }
        }
    }
}

/// Lo que se averiguó, antes de copiar nada.
#[component]
pub fn Review(draft: Draft, found: Found, onchange: EventHandler<Found>, onback: EventHandler<()>) -> Element {
    let game = draft.game;
    let looking = use_signal(|| false);
    // Solo se pregunta la versión si no hubo forma de saberla.
    let unknown = use_hook(|| found.version.is_empty());
    let foreign = use_hook(|| warning(&found));
    let versions = use_resource(move || async move {
        match (unknown, game.kinds.iter().find(|k| k.id == "vanilla")) {
            (true, Some(kind)) => engine().releases(&game.id, &kind.id).await.unwrap_or_default(),
            _ => vec![],
        }
    });
    let missing = draft.tried() && found.version.trim().is_empty();
    let heavy = found.mods >= 40;
    let instance = found.shape == Shape::Instance;
    let (send, typed, path) = (found.clone(), found.clone(), found.path.clone());
    let follow = {
        let found = found.clone();
        use_callback(move |world: Option<PathBuf>| {
            let mut new = found.clone();
            new.follow = world;
            onchange.call(new);
        })
    };
    let kind = game.kind(&found.kind).ok();
    let addons = kind.and_then(|k| k.addons.as_ref());
    let world = match found.saves.iter().find(|w| Some(&w.folder) == found.follow.as_ref()) {
        Some(world) => world.name.clone(),
        None if found.has_world => "El que ya tiene".into(),
        None => "Uno nuevo".into(),
    };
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
                    Picked { src: picture(&found), pixels: found.icon.as_deref().is_some_and(pics::tiny), title: found.name.clone(), about: "{found.path.display()}",
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| onback.call(()), "Elegir otro" }
                    }
                    p { class: "small muted",
                        "Se hace una copia: el original se queda como está."
                        if instance { " Los mods que solo sirven para jugar, como los de gráficos, llegan apagados." }
                    }
                    if let Some(foreign) = foreign {
                        p { class: "small muted", "{foreign}" }
                    }
                    if let Some(place) = &found.lost {
                        Notice { title: "Falta su mundo", text: "Lo guarda en «{words::tail(place, 60)}», y de ahí no se pudo traer. Si sigues, empezará uno nuevo." }
                    }
                    if let Some(place) = &found.away {
                        div { class: "small muted",
                            p { "Su mundo está en otra carpeta, y se copia también:" }
                            code { class: "mono", "{place.display()}" }
                        }
                    }
                    if found.running {
                        Notice { title: "Está encendido", text: "Apágalo donde lo abriste para poder copiarlo entero.",
                            button {
                                r#type: "button",
                                class: "btn btn-s",
                                aria_busy: looking(),
                                onclick: move |_| {
                                    let path = path.clone();
                                    go(looking, async move { engine().look(&game.id, &path).await }, move |found| onchange.call(found));
                                },
                                if looking() { "Mirando" Wait {} } else { "Volver a mirar" }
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
                if !found.saves.is_empty() {
                    fieldset {
                        legend { "Mundo" }
                        div { class: "options capped",
                            Choice { group: "mundo", title: "Empezar uno nuevo", about: "", on: found.follow.is_none(), onpick: move |_| follow.call(None) }
                            for world in found.saves.clone() {
                                Choice {
                                    key: "{world.folder.display()}",
                                    group: "mundo",
                                    title: "Seguir «{world.name}»",
                                    about: words::world(&world),
                                    on: found.follow.as_ref() == Some(&world.folder),
                                    onpick: move |_| follow.call(Some(world.folder.clone())),
                                }
                            }
                        }
                    }
                }
                Extras { draft, heavy }
            }
            Summary {
                draft,
                heavy,
                title: "{kind.map_or(\"\", |k| &k.name)} {found.version}",
                action: if instance { "Crear servidor" } else { "Importar" },
                accepted: found.accepted,
                locked: found.running,
                if let Some(pack) = &found.pack {
                    dt { "Modpack" }
                    dd { {words::pack(&pack.title, &pack.version)} }
                }
                if let (Some(rules), true) = (addons, found.mods > 0) {
                    dt { "{rules.title}" }
                    dd { "{found.mods}" }
                }
                dt { "Mundo" }
                dd { "{world}" }
                dt { if found.shape == Shape::Pack { "Se descarga" } else { "Se copia" } }
                dd { {words::size(found.size)} }
            }
        }
    }
}
