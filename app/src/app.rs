//! The frame: the list on the left, the open page and the notices.

use crate::about::{self, About, UpdateButton, use_updates};
use crate::camp::Spark;
use crate::create::Create;
use crate::guest::{GuestPage, Join};
use crate::home::{Home, grouped};
use crate::instance::{Instances, Target, menu_here};
use crate::power::{self, Careful, Do};
use crate::prefs::{PREFS, Prefs, change};
use crate::server::ServerPage;
use crate::ui::{Dialog, Icon, Notice, Toasts, Wait, check, icon, tell, use_notices};
use crate::{engine, pics, tray, window, words};
use dioxus::prelude::*;
use engine::art::{Flame, Icon as Look};
use engine::prefs::OnClose;
use engine::shortcut::Order;
use engine::{GuestPhase, HostState, Phase, Snapshot};
use i18n::{t, tr};
use std::time::Duration;
use tokio::time::sleep;

/// The latest snapshot from the engine.
pub static SNAP: GlobalSignal<Snapshot> = Signal::global(|| engine().snapshot());
pub static PAGE: GlobalSignal<Page> = Signal::global(|| Page::Home);

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    /// All the servers; if there are none, the welcome screen.
    Home,
    Server(String),
    Guest(u64),
    Create,
    Join,
    Prefs,
}

/// Switches page with an up-to-date snapshot: what was just created has to be there already.
pub fn open(page: Page) {
    refresh();
    *PAGE.write() = page;
}

fn refresh() {
    let now = engine().snapshot();
    if *SNAP.peek() != now {
        *SNAP.write() = now;
    }
}

/// What can really be shown: it may no longer exist.
fn resolve(page: &Page, snap: &Snapshot) -> Page {
    let there = match page {
        Page::Server(id) => snap.servers.iter().any(|s| s.id == *id),
        Page::Guest(id) => snap.guests.iter().any(|g| g.id == *id),
        _ => true,
    };
    if there { page.clone() } else { Page::Home }
}

/// What the desktop shortcuts ask for.
async fn obey() {
    loop {
        let order = window::next_order().await;
        let (Order::Open(id) | Order::Start(id)) = &order;
        let server = engine().snapshot().servers.into_iter().find(|s| s.id == *id);
        open(server.as_ref().map_or(Page::Home, |s| Page::Server(s.id.clone())));
        match server {
            None => tell(t!("That server is gone. You can delete its shortcut from the desktop.").into()),
            Some(s) if matches!(order, Order::Start(_)) && matches!(s.phase, Phase::Off | Phase::Crashed(_)) => {
                power::act(Do::Start, &s.id);
            }
            Some(_) => {}
        }
    }
}

#[component]
pub fn App() -> Element {
    use_hook(|| {
        window::zoom(PREFS.peek().zoom);
        #[cfg(windows)]
        if let Err(e) = crate::menus::trim() {
            eprintln!("warning: the right button brings the menu of a page: {e}");
        }
        // Here and no later: once hidden, the page no longer advances.
        if window::starts_hidden() {
            check(tray::hide());
        }
    });
    pics::use_pictures();
    use_notices();
    use_updates();
    use_future(|| async {
        let mut changes = engine().changes();
        loop {
            refresh();
            // A download reports every chunk: ten snapshots a second are plenty.
            sleep(Duration::from_millis(100)).await;
            if changes.changed().await.is_err() {
                return;
            }
        }
    });
    use_future(obey);
    let page = use_memo(|| resolve(&PAGE.read(), &SNAP.read()));
    // The color of what is being viewed also tints the list and the windows.
    let flame = use_memo(move || {
        let snap = SNAP.read();
        match page() {
            Page::Server(id) => snap.servers.iter().find(|s| s.id == id).map(|s| s.record.flame),
            Page::Guest(id) => snap.guests.iter().find(|g| g.id == id).map(|g| g.flame),
            _ => None,
        }
        .unwrap_or_default()
    });
    rsx! {
        // No text is watched: in another language everything is mounted again.
        for language in [PREFS.read().language.clone()] {
        div { key: "{language}", class: "app", "data-flame": flame().id(), "data-still": if !PREFS.read().fire_moves { "" },
            Rail { page: page() }
            // With a different key it mounts again: every page starts from the top.
            for page in [page()] {
                main { key: "{page:?}", class: "stage",
                    Warnings {}
                    match page {
                        Page::Home => rsx! { Home {} },
                        Page::Server(id) => rsx! { ServerPage { id } },
                        Page::Guest(id) => rsx! { GuestPage { id } },
                        Page::Create => rsx! { Create {} },
                        Page::Join => rsx! { Join {} },
                        Page::Prefs => rsx! { Prefs {} },
                    }
                }
            }
            About {}
            Instances {}
            Careful {}
            Closing {}
            Toasts {}
        }
        }
    }
}

/// A line in the list: the fire or the icon, the name and how it is doing.
#[component]
fn Place(
    target: Page,
    flame: Flame,
    #[props(default)] picture: String,
    out: bool,
    name: String,
    state: String,
    here: bool,
) -> Element {
    let menu = match &target {
        Page::Server(id) => Some(Target::Server(id.clone())),
        Page::Guest(id) => Some(Target::Guest(*id)),
        _ => None,
    };
    rsx! {
        button {
            class: "place",
            "data-on": if !out { "" },
            aria_current: if here { "page" },
            onclick: move |_| open(target.clone()),
            oncontextmenu: move |e| if let Some(menu) = &menu { menu_here(menu.clone(), &e) },
            if picture.is_empty() {
                Spark { flame, out }
            } else {
                img { src: "{picture}", alt: "" }
            }
            div {
                strong { "{name}" }
                span { class: "place-state", "{state}" }
            }
        }
    }
}

#[component]
fn Rail(page: Page) -> Element {
    let snap = SNAP.read();
    rsx! {
        nav { class: "rail", aria_label: t!("Servers"),
            button { class: "brand", onclick: move |_| about::show(), title: t!("Version and updates"),
                Spark { flame: Flame::Ember }
                span { "bonfire" }
            }
            div { class: "rail-lists",
                section {
                    button {
                        class: "place place-home",
                        aria_current: if page == Page::Home { "page" },
                        onclick: move |_| open(Page::Home),
                        Icon { svg: icon::HOME }
                        strong { {t!("Servers")} }
                    }
                    ul {
                        for s in grouped(&snap).into_iter().flat_map(|(_, servers)| servers) {
                            li { key: "{s.id}",
                                Place {
                                    here: page == Page::Server(s.id.clone()),
                                    target: Page::Server(s.id.clone()),
                                    flame: s.record.flame,
                                    picture: if s.record.icon == Look::Fire { String::new() } else { pics::server_icon(&s.id, &s.record) },
                                    out: !s.phase.alive(),
                                    name: s.record.name.clone(),
                                    state: words::server_short(&s).1,
                                }
                            }
                        }
                    }
                }
                if !snap.guests.is_empty() {
                    section {
                        h2 { {t!("From your friends")} }
                        ul {
                            for g in &snap.guests {
                                li { key: "{g.id}",
                                    Place {
                                        here: page == Page::Guest(g.id),
                                        target: Page::Guest(g.id),
                                        flame: g.flame,
                                        out: g.phase != GuestPhase::Online || g.news.as_ref().is_some_and(|n| n.state != HostState::On),
                                        name: g.name.clone(),
                                        state: words::guest(g, true).1,
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "rail-actions",
                UpdateButton {}
                button {
                    class: "btn btn-quiet",
                    aria_current: if page == Page::Create { "page" },
                    onclick: move |_| open(Page::Create),
                    Icon { svg: icon::PLUS }
                    span { {t!("Create server")} }
                }
                button {
                    class: "btn btn-quiet",
                    aria_current: if page == Page::Join { "page" },
                    onclick: move |_| open(Page::Join),
                    Icon { svg: icon::JOIN }
                    span { {t!("Join with a code")} }
                }
            }
        }
    }
}

/// What the engine wanted to say when nobody was looking.
#[component]
fn Warnings() -> Element {
    let warnings = SNAP.read().warnings.clone();
    if warnings.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "page warnings",
            Notice { bad: true, title: t!("Something went wrong"), text: warnings.join("\n"),
                button { class: "btn btn-s", onclick: move |_| engine().dismiss_warnings(), {t!("Got it")} }
            }
        }
    }
}

pub fn any_on(snap: &Snapshot) -> bool {
    snap.servers.iter().any(|s| s.phase.alive())
}

/// What gets cut off if it closes now. Empty if nothing is running.
pub fn turning_off(snap: &Snapshot) -> String {
    let on: Vec<&str> = snap.servers.iter().filter(|s| s.phase.alive()).map(|s| s.record.name.as_str()).collect();
    let half = snap.servers.iter().filter(|s| s.phase.idle() && s.job.is_some());
    let half: Vec<&str> = half.map(|s| s.record.name.as_str()).collect();
    let fresh: Vec<&str> = snap.servers.iter().filter(|s| s.phase == Phase::Installing).map(|s| s.record.name.as_str()).collect();
    let mine: Vec<&str> = snap.guests.iter().filter(|g| g.playing).map(|g| g.name.as_str()).collect();
    let mut told = vec![];
    if !on.is_empty() {
        told.push(t!("First, bonfire saves the world and turns off {names}.", names = words::names(&on, 3)));
    }
    if !half.is_empty() {
        told.push(t!("First, what {names} is doing gets finished.", names = words::names(&half, 3)));
    }
    if !fresh.is_empty() {
        told.push(t!(
            "The installation of {names} is left half done, and you can go on with it when you come back.",
            names = words::names(&fresh, 3)
        ));
    }
    match snap.servers.iter().map(|s| s.players.len()).sum() {
        0 => {}
        1 => told.push(t!("One person is playing, and they will be disconnected.").into()),
        n => told.push(t!("{n} people are playing, and they will be disconnected.")),
    }
    if !mine.is_empty() {
        told.push(t!("You are playing in {names}, and the game will be cut off.", names = words::names(&mine, 2)));
    }
    told.join(" ")
}

fn crowded(snap: &Snapshot) -> bool {
    snap.servers.iter().any(|s| !s.players.is_empty())
}

/// Closing with something running asks first, unless what to do was already chosen; if there is
/// nothing, it just closes.
#[component]
fn Closing() -> Element {
    let mut asking = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut always = use_signal(|| false);
    let mut leave = move || {
        asking.set(true);
        if !busy.replace(true) {
            spawn(window::leave(None));
        }
    };
    window::use_close_button();
    tray::use_tray(move || if crowded(&engine().snapshot()) { asking.set(true) } else { leave() });
    use_future(move || async move {
        loop {
            window::closing().await;
            refresh();
            if turning_off(&SNAP.peek()).is_empty() {
                window::leave(None).await;
                continue;
            }
            match PREFS.peek().on_close {
                OnClose::Hide if check(tray::hide()).is_some() => {}
                // With people inside, it does not turn off without warning.
                OnClose::Leave if !crowded(&SNAP.peek()) => leave(),
                _ => {
                    window::show();
                    always.set(false);
                    asking.set(true);
                }
            }
        }
    });
    use_future(|| async {
        loop {
            window::MINIMIZING.notified().await;
            // Without the icon there would be no way back: it minimizes as usual.
            if tray::hide().is_err() {
                window::minimize();
            }
        }
    });
    use_future(move || async move {
        window::ENDING.notified().await;
        busy.set(true);
        asking.set(true);
    });
    if !asking() {
        return rsx! {};
    }
    let own = any_on(&SNAP.read());
    let choose = move |what: OnClose| {
        if always() {
            change(|p| p.on_close = what);
        }
    };
    rsx! {
        Dialog { title: t!("Close bonfire?"), onclose: move |_| if !busy() { asking.set(false) },
            p { class: "muted", "{turning_off(&SNAP.read())}" }
            if !busy() {
                p { class: "muted", {tr(tray::STILL_ON)} }
                div { class: "field",
                    label { class: "check",
                        input { r#type: "checkbox", checked: always(), onchange: move |e| always.set(e.checked()) }
                        span { class: "small", {t!("Always do what I choose now. It can be changed in Settings.")} }
                    }
                }
            }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| asking.set(false), {t!("Cancel")} }
                button { r#type: "button", class: "btn", aria_busy: busy(),
                    onclick: move |_| {
                        choose(OnClose::Leave);
                        leave();
                    },
                    if busy() { {t!("Saving")} Wait {} } else if own { {t!("Turn off and close")} } else { {t!("Close")} }
                }
                if !busy() {
                    button { r#type: "button", class: "btn btn-main",
                        onclick: move |_| {
                            choose(OnClose::Hide);
                            asking.set(false);
                            // Let the dialog go away before the page stops.
                            spawn(async {
                                sleep(Duration::from_millis(60)).await;
                                _ = check(tray::hide());
                            });
                        },
                        {tr(tray::HIDE)}
                    }
                }
            }
        }
    }
}
