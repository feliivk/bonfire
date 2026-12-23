//! Los amigos: a quién se invitó, qué puede hacer y cómo le va la conexión.

use crate::server::leads;
use crate::ui::{Confirm, CopyButton, Icon, Link, Notice, Person, Retry, Switch, Wait, again, attempt, check, go, icon, reveal};
use crate::{engine, pics, words};
use chrono::Local;
use dioxus::prelude::*;
use engine::{Access, FriendView, Phase, Record, ServerView, SideView};

const EVENTS: usize = 6;

#[component]
pub fn Friends(view: ServerView, open: Signal<Option<String>>) -> Element {
    rsx! {
        div { class: "columns",
            div { class: "stack",
                // Al invitar a alguien se abre su ficha, con el código a la vista.
                Invite { id: view.id.clone(), main: view.phase == Phase::On && view.friends.is_empty(), onadded: move |name| open.set(Some(name)) }
                if view.friends.is_empty() {
                    p { class: "lead", "Cuando invites a alguien aparecerá aquí. Podrás ver si está jugando, qué tal va su conexión y qué le dejas hacer." }
                } else {
                    ul { class: "list",
                        for friend in view.friends.clone() {
                            li { key: "{friend.name}",
                                Friend {
                                    server: view.clone(),
                                    open: open().as_ref() == Some(&friend.name),
                                    ontoggle: {
                                        let name = friend.name.clone();
                                        move |_| {
                                            let next = (open().as_ref() != Some(&name)).then(|| name.clone());
                                            open.set(next);
                                        }
                                    },
                                    friend,
                                }
                            }
                        }
                    }
                }
            }
            aside { class: "aside",
                Mine { view: view.clone() }
                Health { view: view.clone() }
                if !view.events.is_empty() {
                    section {
                        h2 { "Lo último" }
                        ul { class: "events",
                            for (i, event) in view.events.iter().take(EVENTS).enumerate() {
                                li { key: "{i}",
                                    span { {words::event(&event.what)} }
                                    time { {words::when(event.at, Local::now().naive_local())} }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Invite(id: String, main: bool, onadded: EventHandler<String>) -> Element {
    let mut name = use_signal(String::new);
    let mut empty = use_signal(|| false);
    let busy = use_signal(|| false);
    let submit = move |e: FormEvent| {
        e.prevent_default();
        let friend = name().split_whitespace().collect::<Vec<_>>().join(" ");
        empty.set(friend.is_empty());
        if friend.is_empty() {
            return;
        }
        let (id, wanted) = (id.clone(), friend.clone());
        go(busy, async move { engine().invite(&id, &wanted).await }, move |_| {
            name.set(String::new());
            onadded.call(friend);
        });
    };
    rsx! {
        form { class: "field", onsubmit: submit,
            label { r#for: "invitar", "Invita a un amigo" }
            div { class: "order",
                input {
                    id: "invitar",
                    class: "input",
                    maxlength: "32",
                    autocomplete: "off",
                    placeholder: "Su nombre o su apodo",
                    aria_describedby: "invitar-ayuda",
                    aria_invalid: empty(),
                    value: "{name}",
                    oninput: move |e| {
                        empty.set(false);
                        name.set(e.value());
                    },
                }
                button { class: if main { "btn btn-main" } else { "btn" }, r#type: "submit", aria_busy: busy(),
                    if busy() { "Invitando" Wait {} } else { "Invitar" }
                }
            }
            p { id: "invitar-ayuda", class: "help", "data-error": if empty() { "" },
                if empty() { "Escribe un nombre para saber de quién es el código." } else { "Cada amigo recibe su propio código, que solo sirve para un PC." }
            }
        }
    }
}

fn state(friend: &FriendView) -> String {
    match &friend.playing {
        Some(player) if *player == friend.name => "Jugando".into(),
        Some(player) => format!("Jugando como {player}"),
        None if friend.online => "Conectado, fuera del juego".into(),
        None if friend.joined_before => "Sin conexión".into(),
        None => "Todavía no usó su código".into(),
    }
}

#[component]
fn Friend(server: ServerView, friend: FriendView, open: bool, ontoggle: EventHandler<()>) -> Element {
    let light = (server.phase == Phase::On && friend.online).then_some(server.record.flame);
    rsx! {
        Person {
            picture: pics::camper(&friend.name, light),
            name: friend.name.clone(),
            state: state(&friend),
            side: friend.link.as_ref().map(words::link).unwrap_or_default(),
            away: !friend.online,
            open,
            ontoggle,
        }
        if open {
            More { server, friend: friend.clone() }
        }
    }
}

/// Quien es operador entró con otra cuenta, y puede que sea otra persona.
fn doubt(access: &Access) -> Option<(String, String)> {
    access.player.clone().zip(access.pending.clone()).filter(|_| access.operator)
}

fn message(server: &ServerView, code: &str) -> String {
    let record = &server.record;
    let game = engine().game(&record.game).map_or("", |g| &g.name);
    let what = match &record.pack {
        Some(pack) => format!("{}, para {game} {}", words::pack(&pack.title, &pack.version), record.version),
        None => format!("{game} {}", record.version),
    };
    format!(
        "Te invito a jugar en «{}» ({what}).\n\nAbre bonfire, elige «Entrar con un código» y pega esto:\n\n{code}",
        record.name
    )
}

#[component]
fn More(server: ServerView, friend: FriendView) -> Element {
    let id = use_hook(|| server.id.clone());
    let name = use_hook(|| friend.name.clone());
    let mut asking = use_signal(|| false);
    let busy = use_signal(|| false);
    let code = use_resource({
        let (id, name) = (id.clone(), name.clone());
        move || {
            let (id, name) = (id.clone(), name.clone());
            attempt(async move { engine().invite(&id, &name).await })
        }
    });
    let allow = {
        let (id, name) = (id.clone(), name.clone());
        move |change: fn(&mut Access, bool), on: bool| _ = check(engine().allow(&id, Some(&name), |a| change(a, on)))
    };
    let start = allow.clone();
    rsx! {
        div { class: "person-more",
            if friend.joined_before {
                p { class: "small muted", "Su código ya quedó unido a su PC y no le sirve a nadie más. Si cambia de PC, quítale el acceso y vuelve a invitarle." }
            } else if let Some(Some(code)) = code() {
                p { class: "small muted", "Mándale el mensaje por donde quieras. Si no tiene bonfire, pásale también el programa." }
                code { class: "code", "{code}" }
                div { class: "row",
                    CopyButton { class: if leads(&server.phase) { "" } else { "btn-main" }, label: "Copiar mensaje", text: { let text = message(&server, &code); move |()| text.clone() } }
                    CopyButton { label: "Copiar solo el código", text: { let code = code.clone(); move |()| code.clone() } }
                    button {
                        r#type: "button",
                        class: "btn btn-quiet",
                        onclick: move |_| if let Some(exe) = check(std::env::current_exe().map_err(Into::into)) { reveal(&exe) },
                        Icon { svg: icon::FOLDER }
                        "Mostrar el programa"
                    }
                }
            } else if code().is_some() {
                Retry { text: "No se pudo preparar su código.", onretry: move |()| again(code) }
            } else {
                p { class: "small muted", "Preparando su código " Wait {} }
            }
            if let Some((old, new)) = doubt(&friend.access) {
                Notice { text: "Ahora entra como «{new}», pero quien es operador sigue siendo «{old}».",
                    button { r#type: "button", class: "btn btn-s", onclick: { let id = id.clone(); let name = name.clone(); move |_| _ = check(engine().accept_account(&id, Some(&name))) },
                        "Pasar el permiso a «{new}»"
                    }
                }
            }
            div {
                Switch {
                    label: "Puede encender el servidor",
                    help: "Desde su bonfire, siempre que el tuyo esté abierto.",
                    on: friend.access.can_start,
                    onchange: move |on| start(|a, on| a.can_start = on, on),
                }
                Switch {
                    label: "Es operador",
                    help: "Puede usar órdenes dentro del juego, como cambiar de modo o echar a alguien.",
                    on: friend.access.operator,
                    onchange: move |on| allow(|a, on| a.operator = on, on),
                }
            }
            div { class: "row",
                button { r#type: "button", class: "btn btn-danger", onclick: move |_| asking.set(true), "Quitar acceso" }
            }
        }
        if asking() {
            Confirm {
                title: "¿Quitar el acceso a {name}?",
                text: if friend.playing.is_some() {
                    "Está jugando y saldrá en el acto. Para volver necesitará otro código."
                } else {
                    "Su código dejará de funcionar. Para volver necesitará otro."
                },
                action: "Quitar acceso",
                doing: "Quitando",
                danger: true,
                busy: busy(),
                onaccept: move |_| {
                    let (id, name) = (id.clone(), name.clone());
                    go(busy, async move { engine().revoke(&id, &name).await }, |()| ());
                },
                onclose: move |_| asking.set(false),
            }
        }
    }
}

/// Quien juega desde este PC usa una cuenta que ya entró con una invitación. Puede
/// ser quien lleva el servidor, desde su otro PC, o un amigo de visita.
fn guest(record: &Record) -> Option<(String, String)> {
    let new = record.owner.pending.clone().filter(|_| record.owner.player.is_none() && record.owner.operator)?;
    let friend = record.friends.iter().find(|(_, access)| access.player.as_ref() == Some(&new))?.0.clone();
    Some((new, friend))
}

/// Cómo entra el dueño, desde este mismo PC.
#[component]
fn Mine(view: ServerView) -> Element {
    let steps = engine().game(&view.record.game).map(|g| g.join_steps.clone()).unwrap_or_default();
    let address = view.address.clone();
    let (id, same) = (view.id.clone(), view.id.clone());
    rsx! {
        section {
            h2 { "Para entrar tú" }
            p { class: "address", "{view.address}" }
            div { class: "row",
                CopyButton { class: "btn-s", label: "Copiar dirección", text: move |()| address.clone() }
            }
            ol { class: "steps",
                for step in steps {
                    li { key: "{step}", span { {step.replace("{version}", &view.record.version)} } }
                }
            }
            if let Some((old, new)) = doubt(&view.record.owner) {
                Notice { text: "Desde este PC entró «{new}», y quien es operador es «{old}».",
                    button { r#type: "button", class: "btn btn-s", onclick: move |_| _ = check(engine().accept_account(&same, None)), "«{new}» también soy yo" }
                }
            } else if let Some((new, friend)) = guest(&view.record) {
                Notice { text: "Desde este PC entró «{new}», que también entra con la invitación de {friend}.",
                    button { r#type: "button", class: "btn btn-s", onclick: move |_| _ = check(engine().accept_account(&same, None)), "«{new}» soy yo" }
                }
            }
            Switch {
                label: "Soy operador",
                help: "Puedes usar órdenes dentro del juego.",
                on: view.record.owner.operator,
                onchange: move |on| _ = check(engine().allow(&id, None, |a| a.operator = on)),
            }
        }
    }
}

/// El chat de voz y el mapa, si los hay. Va dentro de una lista de datos.
#[component]
pub fn Sides(sides: Vec<SideView>, working: &'static str) -> Element {
    rsx! {
        for (i, side) in sides.into_iter().enumerate() {
            Fragment { key: "{i}",
                dt { "{side.name}" }
                dd {
                    if let Some(page) = side.page {
                        Link { page, "Abrir" }
                    } else if side.blocked {
                        "Ocupado en este PC"
                    } else {
                        "{working}"
                    }
                }
            }
        }
    }
}

#[component]
fn Health(view: ServerView) -> Element {
    let (Phase::On, Some(since)) = (&view.phase, view.since) else { return rsx! {} };
    rsx! {
        section {
            h2 { "Cómo va" }
            dl { class: "facts",
                dt { "Encendido" }
                dd { {words::lasting(since, Local::now().naive_local())} }
                if let Some(usage) = view.usage {
                    dt { "Memoria" }
                    dd { "{words::size(usage.memory)} de {words::memory(view.record.memory)}" }
                    dt { "Procesador" }
                    dd { "{usage.cpu:.0} %" }
                }
                Sides { sides: view.sides.clone(), working: "Les llega a tus amigos" }
            }
        }
    }
}
