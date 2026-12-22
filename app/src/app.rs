//! El armazón: la lista de la izquierda, la página abierta y los avisos.

use crate::about::{self, About, UpdateButton, use_updates};
use crate::camp::Spark;
use crate::create::Create;
use crate::guest::{GuestPage, Join};
use crate::home::{Home, grouped};
use crate::instance::{Instances, Target, menu_here};
use crate::power::{self, Careful, Do};
use crate::server::ServerPage;
use crate::ui::{Confirm, Icon, Notice, Toasts, icon, tell};
use crate::{engine, pics, window, words};
use dioxus::prelude::*;
use motor::art::{Flame, Icon as Look};
use motor::shortcut::Order;
use motor::{GuestPhase, HostState, Phase, Snapshot};
use std::time::Duration;
use tokio::time::sleep;

/// La última foto del motor.
pub static SNAP: GlobalSignal<Snapshot> = Signal::global(|| engine().snapshot());
pub static PAGE: GlobalSignal<Page> = Signal::global(|| Page::Home);

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    /// Todos los servidores; si no hay ninguno, la bienvenida.
    Home,
    Server(String),
    Guest(u64),
    Create,
    Join,
}

/// Cambia de página con la foto al día: lo recién creado ya tiene que estar.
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

/// Lo que de verdad se puede enseñar: puede que ya no exista.
fn resolve(page: &Page, snap: &Snapshot) -> Page {
    let there = match page {
        Page::Server(id) => snap.servers.iter().any(|s| s.id == *id),
        Page::Guest(id) => snap.guests.iter().any(|g| g.id == *id),
        _ => true,
    };
    if there { page.clone() } else { Page::Home }
}

/// Lo que piden los accesos directos del escritorio.
async fn obey() {
    loop {
        let order = window::next_order().await;
        let (Order::Open(id) | Order::Start(id)) = &order;
        let server = engine().snapshot().servers.into_iter().find(|s| s.id == *id);
        open(server.as_ref().map_or(Page::Home, |s| Page::Server(s.id.clone())));
        match server {
            None => tell("Ese servidor ya no está. Puedes borrar su atajo del escritorio.".into()),
            Some(s) if matches!(order, Order::Start(_)) && matches!(s.phase, Phase::Off | Phase::Crashed(_)) => {
                power::act(Do::Start, &s.id);
            }
            Some(_) => {}
        }
    }
}

#[component]
pub fn App() -> Element {
    pics::use_pictures();
    use_updates();
    use_future(|| async {
        let mut changes = engine().changes();
        loop {
            refresh();
            // Una descarga avisa con cada trozo: con diez fotos por segundo sobra.
            sleep(Duration::from_millis(100)).await;
            if changes.changed().await.is_err() {
                return;
            }
        }
    });
    use_future(obey);
    let page = use_memo(|| resolve(&PAGE.read(), &SNAP.read()));
    // El color de lo que se está viendo tiñe también la lista y las ventanas.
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
        div { class: "app", "data-flame": flame().id(),
            Rail { page: page() }
            // Con otra clave se monta de nuevo: cada página empieza desde arriba.
            for page in [page()] {
                main { key: "{page:?}", class: "stage",
                    Warnings {}
                    match page {
                        Page::Home => rsx! { Home {} },
                        Page::Server(id) => rsx! { ServerPage { id } },
                        Page::Guest(id) => rsx! { GuestPage { id } },
                        Page::Create => rsx! { Create {} },
                        Page::Join => rsx! { Join {} },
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

/// Una línea de la lista: el fuego o el icono, el nombre y cómo está.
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
        nav { class: "rail", aria_label: "Servidores",
            button { class: "brand", onclick: move |_| about::show(), title: "Versión y actualizaciones",
                Spark { flame: Flame::Brasa }
                span { "bonfire" }
            }
            div { class: "rail-lists",
                section {
                    button {
                        class: "place place-home",
                        aria_current: if page == Page::Home { "page" },
                        onclick: move |_| open(Page::Home),
                        Icon { svg: icon::HOME }
                        strong { "Servidores" }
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
                        h2 { "De tus amigos" }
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
                    span { "Crear servidor" }
                }
                button {
                    class: "btn btn-quiet",
                    aria_current: if page == Page::Join { "page" },
                    onclick: move |_| open(Page::Join),
                    Icon { svg: icon::JOIN }
                    span { "Entrar con un código" }
                }
            }
        }
    }
}

/// Lo que el motor quiso contar cuando nadie estaba mirando.
#[component]
fn Warnings() -> Element {
    let warnings = SNAP.read().warnings.clone();
    if warnings.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "page warnings",
            Notice { bad: true, title: "Algo no salió bien", text: warnings.join("\n"),
                button { class: "btn btn-s", onclick: move |_| engine().dismiss_warnings(), "Entendido" }
            }
        }
    }
}

/// Qué se apaga si se cierra ahora. Vacío si no hay nada encendido.
pub fn turning_off(snap: &Snapshot) -> String {
    let on: Vec<&str> = snap.servers.iter().filter(|s| s.phase.alive()).map(|s| s.record.name.as_str()).collect();
    let off = if on.len() == 1 { "apaga" } else { "apagan" };
    let players: usize = snap.servers.iter().map(|s| s.players.len()).sum();
    let who = match players {
        0 => String::new(),
        1 => " Hay una persona jugando, y saldrá.".into(),
        n => format!(" Hay {n} personas jugando, y saldrán."),
    };
    if on.is_empty() { who } else { format!("Antes se guarda el mundo y se {off} {}.{who}", words::names(&on, 3)) }
}

/// Al cerrar con algo encendido se pregunta; si no, se cierra sin más.
#[component]
fn Closing() -> Element {
    let mut asking = use_signal(|| false);
    let mut busy = use_signal(|| false);
    window::use_close_button();
    use_future(move || async move {
        loop {
            window::CLOSING.notified().await;
            if engine().snapshot().servers.iter().any(|s| s.phase.alive()) {
                window::show();
                asking.set(true);
            } else {
                window::leave(None).await;
            }
        }
    });
    if !asking() {
        return rsx! {};
    }
    rsx! {
        Confirm {
            title: "¿Cerrar bonfire?",
            text: turning_off(&SNAP.read()),
            action: "Apagar y cerrar",
            doing: "Guardando",
            busy: busy(),
            onaccept: move |_| {
                busy.set(true);
                spawn(window::leave(None));
            },
            onclose: move |_| asking.set(false),
        }
    }
}
