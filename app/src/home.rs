//! The home page: each server is a camp, and they are gathered into groups.

use crate::app::{Page, SNAP, open};
use crate::camp::{Camp, Den, Light};
use crate::instance::{MoreButton, Target, menu_here};
use crate::power::{self, Do};
use crate::prefs::Gear;
use crate::ui::{Dialog, Ebb, Icon, Wait, check, icon};
use crate::{engine, pics, words};
use dioxus::prelude::*;
use engine::art::{Flame, Icon as Look};
use engine::land::Land;
use engine::{GuestPhase, GuestView, HostState, Phase, ServerView, Snapshot};
use i18n::t;
use std::collections::BTreeMap;

/// The servers by group, in alphabetical order. Ungrouped ones go last.
pub fn grouped(snap: &Snapshot) -> Vec<(String, Vec<ServerView>)> {
    let mut groups: BTreeMap<(bool, String), (String, Vec<ServerView>)> = BTreeMap::new();
    for server in &snap.servers {
        let group = &server.record.group;
        let entry = groups.entry((group.is_empty(), group.to_lowercase())).or_insert_with(|| (group.clone(), vec![]));
        entry.1.push(server.clone());
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    for (_, servers) in &mut groups {
        servers.sort_by_key(|s| s.record.name.to_lowercase());
    }
    groups
}

/// Whichever camp is on and whoever is playing, from any server.
#[component]
pub fn Scene(children: Element) -> Element {
    let snap = SNAP.read();
    let camps: Vec<(Light, Flame, Land)> = snap.servers.iter().map(|s| (Light::of(s), s.record.flame, s.record.land)).collect();
    let best = |wanted| camps.iter().find(|camp| camp.0 == wanted).copied();
    let (light, flame, land) = [Light::High, Light::Low, Light::Out].into_iter().find_map(best).unwrap_or((
        Light::Out,
        Flame::default(),
        Land::default(),
    ));
    let campers: Vec<String> = snap.servers.iter().flat_map(|s| s.players.iter().map(|p| words::who(p).to_string())).collect();
    rsx! {
        Camp { land, flame, light, campers, {children} }
    }
}

#[component]
pub fn Home() -> Element {
    let snap = SNAP.read();
    if snap.servers.is_empty() && snap.guests.is_empty() {
        return rsx! { Welcome {} };
    }
    let on = snap.servers.iter().filter(|s| Light::of(s) == Light::High).count();
    let now = words::overview(on, snap.servers.iter().map(|s| s.players.len()).sum());
    let groups = grouped(&snap);
    let named = groups.iter().any(|(name, _)| !name.is_empty());
    let own = !snap.servers.is_empty();
    rsx! {
        Scene {
            div { class: "camp-name",
                h1 { {t!("Servers")} }
                if own {
                    p { class: "status", role: "status", "data-tone": if on > 0 { "on" } else { "off" },
                        i {}
                        span { "{now}" }
                    }
                }
            }
            div { class: "row",
                if own {
                    button { class: "btn btn-main", onclick: move |_| open(Page::Create), Icon { svg: icon::PLUS } {t!("Create server")} }
                }
                Gear {}
            }
        }
        div { class: "page",
            for (name, servers) in groups {
                Group { key: "{name}", name, servers, named }
            }
            if !snap.guests.is_empty() {
                section { class: "group",
                    if own {
                        h2 { {t!("From your friends")} }
                    }
                    ul { class: "tiles",
                        for guest in &snap.guests {
                            GuestTile { key: "{guest.id}", view: guest.clone() }
                        }
                    }
                }
            }
        }
    }
}

/// `named` is whether there is any group: without one, the title is not needed.
#[component]
fn Group(name: String, servers: Vec<ServerView>, named: bool) -> Element {
    let key = use_hook(|| name.clone());
    let mut folded = use_signal(|| engine().prefs().folded.contains(&key));
    let mut renaming = use_signal(|| false);
    let shut = named && folded();
    let label = if name.is_empty() { t!("No group") } else { name.as_str() };
    let fold = {
        let key = key.clone();
        move |_| {
            let new = !folded();
            folded.set(new);
            check(engine().fold(&key, new));
        }
    };
    rsx! {
        section { class: "group",
            if named {
                div { class: "group-head",
                    h2 {
                        button { r#type: "button", class: "group-name", aria_expanded: !shut, onclick: fold,
                            Icon { svg: icon::CHEVRON }
                            span { title: "{label}", "{label}" }
                            span { class: "small muted nums", "{servers.len()}" }
                        }
                    }
                    if !name.is_empty() {
                        button {
                            r#type: "button",
                            class: "btn btn-s btn-quiet btn-icon",
                            aria_label: t!("Rename the group {name}"),
                            title: t!("Rename"),
                            onclick: move |_| renaming.set(true),
                            Icon { svg: icon::EDIT }
                        }
                    }
                }
            }
            if !shut {
                ul { class: "tiles",
                    for view in servers {
                        Tile { key: "{view.id}", view }
                    }
                }
            }
            if renaming() {
                GroupName { old: name, onclose: move |_| renaming.set(false) }
            }
        }
    }
}

#[component]
fn GroupName(old: String, onclose: EventHandler<()>) -> Element {
    let mut name = use_signal(|| old.clone());
    rsx! {
        Dialog { title: t!("Name of the group"), onclose,
            form {
                class: "stack",
                onsubmit: move |e| {
                    e.prevent_default();
                    if check(engine().rename_group(&old, &name())).is_some() {
                        onclose.call(());
                    }
                },
                div { class: "field",
                    label { class: "hidden-text", r#for: "group-name", {t!("Name of the group")} }
                    input {
                        id: "group-name",
                        class: "input",
                        maxlength: "32",
                        autocomplete: "off",
                        value: "{name}",
                        oninput: move |e| name.set(e.value()),
                    }
                    p { class: "help", {t!("If you leave it empty, the group is undone.")} }
                }
                div { class: "row row-end",
                    button { r#type: "button", class: "btn btn-quiet", onclick: move |_| onclose.call(()), {t!("Cancel")} }
                    button { r#type: "submit", class: "btn btn-main", {t!("Save")} }
                }
            }
        }
    }
}

#[component]
fn Tile(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let record = &view.record;
    let (tone, state) = words::server_short(&view);
    let target = Target::Server(id.clone());
    let (here, power_id) = (target.clone(), id.clone());
    let busy = matches!(view.phase, Phase::Installing | Phase::Stopping) || view.job.is_some();
    let (svg, verb, what) = match view.phase {
        Phase::NotInstalled(_) => (icon::RELOAD, t!("Install again"), Do::Install),
        Phase::Starting(_) | Phase::On | Phase::Orphan => (icon::POWER, t!("Turn off"), Do::Stop),
        _ => (icon::POWER, t!("Turn on"), Do::Start),
    };
    let done = view.job.as_ref().and_then(|job| Some(job.done as f64 / job.total?.max(1) as f64));
    rsx! {
        li { class: "tile", "data-flame": record.flame.id(), oncontextmenu: move |e| menu_here(here.clone(), &e),
            button { r#type: "button", class: "tile-open", onclick: move |_| open(Page::Server(id.clone())),
                Den {
                    land: record.land,
                    flame: record.flame,
                    light: Light::of(&view),
                    icon: if record.icon == Look::Fire { String::new() } else { pics::server_icon(&view.id, record) },
                    campers: view.players.iter().map(|p| words::who(p).to_string()).collect::<Vec<_>>(),
                }
                strong { title: "{record.name}", "{record.name}" }
                span { class: "small muted", {words::flavour(record)} }
            }
            div { class: "tile-foot",
                p { class: "status small", "data-tone": tone.id(), i {} span { "{state}" } }
                button {
                    r#type: "button",
                    class: "btn btn-s btn-icon",
                    "data-on": if what == Do::Stop { "" },
                    aria_label: "{verb} {record.name}",
                    title: verb,
                    disabled: busy,
                    onclick: move |_| power::ask(what, &power_id),
                    if view.phase == Phase::Stopping { Ebb {} } else if busy { Wait {} } else { Icon { svg } }
                }
                MoreButton { target, name: record.name.clone(), class: "btn-s btn-quiet" }
            }
            if let Some(done) = done {
                div { class: "track", i { style: "--done:{done:.3}" } }
            }
        }
    }
}

#[component]
fn GuestTile(view: GuestView) -> Element {
    let id = view.id;
    let (tone, state) = words::guest(&view, true);
    let news = view.news.as_ref().filter(|_| view.phase == GuestPhase::Online);
    let game = engine().game(&view.game).map_or("", |g| &g.name);
    let light = match news.map(|n| n.state) {
        Some(HostState::On) => Light::High,
        Some(HostState::Starting | HostState::Stopping) => Light::Low,
        _ => Light::Out,
    };
    rsx! {
        li { class: "tile", "data-flame": view.flame.id(), oncontextmenu: move |e| menu_here(Target::Guest(id), &e),
            button { r#type: "button", class: "tile-open", onclick: move |_| open(Page::Guest(id)),
                Den { land: view.land, flame: view.flame, light, campers: news.map(|n| n.players.clone()).unwrap_or_default() }
                strong { title: "{view.name}", "{view.name}" }
                span { class: "small muted", if view.version.is_empty() { {t!("From a friend")} } else { "{game} {view.version}" } }
            }
            div { class: "tile-foot",
                p { class: "status small", "data-tone": tone.id(), i {} span { "{state}" } }
                MoreButton { target: Target::Guest(id), name: view.name.clone(), class: "btn-s btn-quiet" }
            }
        }
    }
}

#[component]
fn Welcome() -> Element {
    let games: Vec<&str> = engine().games().iter().map(|g| g.name.as_str()).collect();
    let games = words::names(&games, 6);
    rsx! {
        Scene { Gear {} }
        div { class: "page",
            div { class: "welcome",
                div { class: "stack",
                    h1 { {t!("Play with your friends without touching the router.")} }
                    p { class: "lead",
                        {t!("You set up the server on this PC and give a code to each friend. No opening ports, no accounts and no paying.")}
                    }
                    div { class: "row",
                        button { class: "btn btn-main", onclick: move |_| open(Page::Create), {t!("Create server")} }
                        button { class: "btn", onclick: move |_| open(Page::Join), {t!("Join with a code")} }
                    }
                    p { class: "small muted", {t!("For now, for {games}.")} }
                }
                ol { class: "steps",
                    li { {t!("Create the server, or bring one you already have.")} }
                    li { {t!("Invite each friend with their own code.")} }
                    li { {t!("Your friend opens bonfire on their PC, pastes it and joins the game as always.")} }
                }
            }
        }
    }
}
