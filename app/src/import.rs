//! Bringing over what already existed: a server folder, another launcher's instance, a downloaded
//! modpack or something exported from another bonfire.

use crate::create::{Basics, Choice, Draft, Extras, Summary};
use crate::shop::Picked;
use crate::ui::{Icon, Notice, Pic, Wait, go, icon};
use crate::{engine, pick, pics, words};
use dioxus::prelude::*;
use engine::profile::Profile;
use engine::{Arrivals, Arrived, Found, NewWay, Shape};
use i18n::t;
use std::path::PathBuf;
use std::time::Duration;
use tokio::time::sleep;

/// How often to check whether a download has arrived.
pub const EVERY: Duration = Duration::from_millis(1200);

/// What is already on this PC. Looking for it takes a while: once is enough.
#[derive(Clone, Copy, PartialEq)]
pub struct Here {
    servers: Signal<Option<Vec<Found>>>,
    instances: Signal<Option<Vec<Found>>>,
}

pub fn use_here() -> Here {
    Here { servers: use_signal(|| None), instances: use_signal(|| None) }
}

/// "Forge 1.20.1, 219 mods", with whatever is known.
fn about(game: &Profile, found: &Found) -> String {
    let kind = game.kind(&found.kind).ok();
    let mut text = format!("{} {}", kind.map_or("", |k| &k.name), found.version).trim().to_string();
    if let Some(rules) = kind.and_then(|k| k.addons.as_ref()).filter(|_| found.mods > 0) {
        text += &format!(", {}", words::addons(found.mods, rules));
    }
    text
}

/// A file was almost always made by someone else, and mods are programs. Not the ones bonfire
/// downloads from Modrinth: those come from their page.
pub fn warning(found: &Found) -> Option<&'static str> {
    if !found.path.is_file() {
        return None;
    }
    match found.shape {
        Shape::Server | Shape::Export => Some(t!("A server is a program: only open it if you trust whoever made it.")),
        Shape::Pack | Shape::Instance if found.own > 0 => {
            Some(t!("It has mods, which are programs: only open it if you trust whoever made it."))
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
                        if let Some(path) = pick::folder(t!("Choose the folder of the server or the instance")).await {
                            look(path);
                        }
                    },
                    Icon { svg: icon::FOLDER }
                    {t!("Choose a folder")}
                }
                button {
                    r#type: "button",
                    class: "btn",
                    aria_busy: looking(),
                    onclick: move |_| async move {
                        if let Some(path) = pick::file(t!("Choose the file"), t!("Servers and modpacks"), &["zip", "mrpack"]).await {
                            look(path);
                        }
                    },
                    Icon { svg: icon::ARCHIVE }
                    {t!("Choose a file")}
                }
            }
            p { class: "muted", {t!("It can be a server, an instance from another launcher, a downloaded modpack or something exported from bonfire.")} }
            section { class: "stack",
                h2 { {t!("Servers on this PC")} }
                match servers() {
                    None => rsx! { p { class: "muted", role: "status", {t!("Looking for servers")} " " Wait {} } },
                    Some(list) if list.is_empty() => rsx! {
                        p { class: "muted", {t!("None were found. If yours is somewhere else, choose its folder.")} }
                    },
                    Some(list) => rsx! { Finds { draft, list, onpick } },
                }
            }
            Instances { draft, here, onpick }
            Downloads { draft, onpick, quiet: true }
        }
    }
}

/// Other launchers' instances. With none, nothing is said: not everyone uses them.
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
            h2 { {t!("Instances from other launchers")} }
            Finds { draft, list, onpick }
        }
    }
}

/// What is in Downloads, right away. With `quiet`, it only shows if there is something.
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
            h2 { {t!("In Downloads")} }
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
                                            span { class: "hit-about", {t!("It's the one for playing, which doesn't include the mods. Its “Server Pack” is missing.")} }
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
                    {t!("Your browser is downloading something")} " "
                    Wait {}
                } else if looked && list.is_empty() {
                    {t!("There are none yet.")}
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

/// One to choose. `place` is where it is.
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
                    span { {t!("On")} }
                }
            }
        }
    }
}

/// What was found out, before copying anything.
#[component]
pub fn Review(draft: Draft, found: Found, onchange: EventHandler<Found>, onback: EventHandler<()>) -> Element {
    let game = draft.game;
    let looking = use_signal(|| false);
    // The version is only asked for if there was no way to know it.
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
        None if found.has_world => t!("The one it has").into(),
        None => t!("A new one").into(),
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
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| onback.call(()), {t!("Choose another")} }
                    }
                    p { class: "small muted",
                        {t!("A copy is made: the original stays as it is.")}
                        if instance { " " {t!("The mods that are only for playing, such as graphics ones, arrive turned off.")} }
                    }
                    if let Some(foreign) = foreign {
                        p { class: "small muted", "{foreign}" }
                    }
                    if let Some(place) = &found.lost {
                        Notice { title: t!("Its world is missing"), text: t!("It keeps it in “{path}”, and it couldn't be brought from there. If you go on, it will start a new one.", path = words::tail(place, 60)) }
                    }
                    if let Some(place) = &found.away {
                        div { class: "small muted",
                            p { {t!("Its world is in another folder, and it's copied too:")} }
                            code { class: "mono", "{place.display()}" }
                        }
                    }
                    if found.running {
                        Notice { title: t!("It's on"), text: t!("Turn it off where you opened it, so all of it can be copied."),
                            button {
                                r#type: "button",
                                class: "btn btn-s",
                                aria_busy: looking(),
                                onclick: move |_| {
                                    let path = path.clone();
                                    go(looking, async move { engine().look(&game.id, &path).await }, move |found| onchange.call(found));
                                },
                                if looking() { {t!("Looking")} Wait {} } else { {t!("Look again")} }
                            }
                        }
                    }
                    if unknown {
                        div { class: "field version",
                            label { r#for: "version", {t!("{name} version", name = game.name)} }
                            input {
                                id: "version",
                                class: "input",
                                list: "versions",
                                autocomplete: "off",
                                aria_invalid: missing,
                                aria_describedby: "version-help",
                                value: "{found.version}",
                                oninput: move |e| {
                                    let mut typed = typed.clone();
                                    typed.version = e.value().trim().into();
                                    onchange.call(typed);
                                },
                            }
                            datalist { id: "versions",
                                for r in versions().unwrap_or_default() {
                                    option { key: "{r.version}", value: "{r.version}" }
                                }
                            }
                            p { id: "version-help", class: "help", "data-error": if missing { "" },
                                {t!("The version was not found in its files: type the one you used to join.")}
                            }
                        }
                    }
                }
                Basics { draft }
                if !found.saves.is_empty() {
                    fieldset {
                        legend { {t!("World")} }
                        div { class: "options capped",
                            Choice { group: "world", title: t!("Start a new one"), about: "", on: found.follow.is_none(), onpick: move |_| follow.call(None) }
                            for world in found.saves.clone() {
                                Choice {
                                    key: "{world.folder.display()}",
                                    group: "world",
                                    title: t!("Go on with “{name}”", name = world.name),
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
                action: if instance { t!("Create server") } else { t!("Import") },
                accepted: found.accepted,
                locked: found.running,
                if let Some(pack) = &found.pack {
                    dt { {t!("Modpack")} }
                    dd { {words::pack(&pack.title, &pack.version)} }
                }
                if let (Some(rules), true) = (addons, found.mods > 0) {
                    dt { "{rules.title}" }
                    dd { "{found.mods}" }
                }
                dt { {t!("World")} }
                dd { "{world}" }
                dt { if found.shape == Shape::Pack { {t!("To download")} } else { {t!("To copy")} } }
                dd { {words::size(found.size)} }
            }
        }
    }
}
