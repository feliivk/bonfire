//! El armazón: la lista de la izquierda, la página abierta y los avisos.

use crate::camp::{Camp, Light, Spark};
use crate::create::Create;
use crate::guest::{GuestPage, Join};
use crate::server::ServerPage;
use crate::ui::{Confirm, Dialog, Icon, Notice, Toasts, icon, reveal};
use crate::{engine, window, words};
use dioxus::prelude::*;
use motor::art::Flame;
use motor::{GuestPhase, HostState, Snapshot};
use std::time::Duration;
use tokio::time::sleep;

/// La última foto del motor.
pub static SNAP: GlobalSignal<Snapshot> = Signal::global(|| engine().snapshot());
pub static PAGE: GlobalSignal<Page> = Signal::global(|| Page::Home);

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    /// Lo primero que haya; si no hay nada, la bienvenida.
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
    match page {
        Page::Server(id) if snap.servers.iter().any(|s| s.id == *id) => page.clone(),
        Page::Guest(id) if snap.guests.iter().any(|g| g.id == *id) => page.clone(),
        Page::Create | Page::Join => page.clone(),
        _ => match (snap.servers.first(), snap.guests.first()) {
            (Some(server), _) => Page::Server(server.id.clone()),
            (None, Some(guest)) => Page::Guest(guest.id),
            _ => Page::Home,
        },
    }
}

#[component]
pub fn App() -> Element {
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
                        Page::Home => rsx! { Welcome {} },
                        Page::Server(id) => rsx! { ServerPage { id } },
                        Page::Guest(id) => rsx! { GuestPage { id } },
                        Page::Create => rsx! { Create {} },
                        Page::Join => rsx! { Join {} },
                    }
                }
            }
            Closing {}
            Toasts {}
        }
    }
}

#[component]
fn Rail(page: Page) -> Element {
    let mut about = use_signal(|| false);
    let snap = SNAP.read();
    let place = |target: Page, flame: Flame, out: bool, name: &str, state: (words::Tone, String)| {
        let here = page == target;
        rsx! {
            button {
                class: "place",
                "data-on": if !out { "" },
                aria_current: if here { "page" },
                onclick: move |_| open(target.clone()),
                Spark { flame, out }
                div {
                    strong { "{name}" }
                    span { class: "place-state", "{state.1}" }
                }
            }
        }
    };
    rsx! {
        nav { class: "rail", aria_label: "Servidores",
            button { class: "place brand", onclick: move |_| about.set(true), aria_label: "Acerca de Fogata",
                Spark { flame: Flame::Brasa }
                span { "Fogata" }
            }
            div { class: "rail-lists",
                if !snap.servers.is_empty() {
                    section {
                        h2 { "Tus servidores" }
                        ul {
                            for s in &snap.servers {
                                li { key: "{s.id}",
                                    {place(
                                        Page::Server(s.id.clone()),
                                        s.record.flame,
                                        !s.phase.alive(),
                                        &s.record.name,
                                        words::server_short(s),
                                    )}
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
                                    {place(
                                        Page::Guest(g.id),
                                        g.flame,
                                        g.phase != GuestPhase::Online || g.news.as_ref().is_some_and(|n| n.state != HostState::On),
                                        &g.name,
                                        words::guest(g, true),
                                    )}
                                }
                            }
                        }
                    }
                }
            }
            div { class: "rail-actions",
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
        if about() {
            Dialog { title: "Fogata {env!(\"CARGO_PKG_VERSION\")}", onclose: move |_| about.set(false),
                p { class: "muted", "Tus servidores, sus copias y tus ajustes están en una sola carpeta de este PC." }
                div { class: "row",
                    button { class: "btn", onclick: move |_| reveal(engine().folder()),
                        Icon { svg: icon::FOLDER }
                        "Abrir la carpeta"
                    }
                }
                details {
                    summary { class: "link", "Licencias de las letras y los iconos" }
                    pre { {include_str!("../assets/licencias.txt")} }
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
        div { class: "page", style: "flex:none;padding-bottom:var(--space-lg)",
            Notice { bad: true, title: "Algo no salió bien", text: warnings.join("\n"),
                button { class: "btn btn-s", onclick: move |_| engine().dismiss_warnings(), "Entendido" }
            }
        }
    }
}

#[component]
fn Welcome() -> Element {
    rsx! {
        Camp { flame: Flame::Brasa, light: Light::Out }
        div { class: "page",
            div { class: "welcome",
                div { class: "stack",
                    h1 { "Juega con tus amigos sin tocar el router." }
                    p { class: "lead",
                        "Fogata instala un servidor de Minecraft en este PC. Tus amigos entran con un código: sin abrir puertos, sin cuentas y sin pagar."
                    }
                    div { class: "row",
                        button { class: "btn btn-main", onclick: move |_| open(Page::Create), "Crear servidor" }
                        button { class: "btn", onclick: move |_| open(Page::Join), "Entrar con un código" }
                    }
                }
                ol { class: "steps",
                    li { "Creas el servidor. Fogata descarga lo que haga falta y lo enciende." }
                    li { "Invitas a cada amigo con su propio código. Se lo mandas por donde quieras." }
                    li { "Tu amigo abre Fogata en su PC, lo pega y entra a Minecraft como siempre." }
                    li { "Mientras este PC esté encendido, pueden seguir jugando." }
                }
            }
        }
    }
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
                window::leave().await;
            }
        }
    });
    if !asking() {
        return rsx! {};
    }
    let snap = SNAP.read();
    let on: Vec<&str> = snap.servers.iter().filter(|s| s.phase.alive()).map(|s| s.record.name.as_str()).collect();
    let off = if on.len() == 1 { "apaga" } else { "apagan" };
    let players: usize = snap.servers.iter().map(|s| s.players.len()).sum();
    let who = match players {
        0 => String::new(),
        1 => " Hay una persona jugando, y saldrá.".into(),
        n => format!(" Hay {n} personas jugando, y saldrán."),
    };
    rsx! {
        Confirm {
            title: "¿Cerrar Fogata?",
            text: "Antes se guarda el mundo y se {off} {words::names(&on, 3)}.{who}",
            action: "Apagar y cerrar",
            doing: "Guardando",
            busy: busy(),
            onaccept: move |_| {
                busy.set(true);
                spawn(window::leave());
            },
            onclose: move |_| asking.set(false),
        }
    }
}
