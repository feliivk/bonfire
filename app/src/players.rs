//! Quién juega en un servidor: cuándo estuvo, cuánto lleva y qué se puede hacer
//! con cada cual.

use crate::create::Choice;
use crate::ui::{Confirm, Dialog, Person, Setting, Wait, attempt, go};
use crate::{engine, pics, words};
use chrono::{Local, NaiveDateTime};
use dioxus::prelude::*;
use engine::{Belongings, Keeper, Phase, Regular, ServerView, What};
use std::time::Duration;
use tokio::time::sleep;

/// Cada cuánto se vuelve a mirar: lo jugado va creciendo.
const EVERY: Duration = Duration::from_secs(2);

/// Qué se está preguntando, y sobre quién.
#[derive(Clone, PartialEq)]
enum Ask {
    Ban(String),
    GiveBack(String),
}

#[component]
pub fn Players(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let mut all = use_signal(|| None::<Vec<Regular>>);
    let mut open = use_signal(|| None::<String>);
    let mut asking = use_signal(|| None::<Ask>);
    let mut reading = use_future(move || {
        let id = id.clone();
        async move {
            loop {
                if let Ok(mut now) = engine().regulars(&id).await {
                    if let (Some(shown), true) = (&*all.peek(), open.peek().is_some()) {
                        settle(&mut now, shown);
                    }
                    if all.peek().as_ref() != Some(&now) {
                        all.set(Some(now));
                    }
                }
                sleep(EVERY).await;
            }
        }
    });
    // Lo que acaba de pasar se ve al momento.
    let last = view.events.first().cloned();
    use_effect(use_reactive!(|last| {
        let _ = last;
        reading.restart();
    }));
    let find = |name: &str| all.read().iter().flatten().find(|p| p.name == name).cloned();
    rsx! {
        div { class: "stack narrow",
            h2 { "Quién ha jugado" }
            if let Some(people) = all() {
                if people.is_empty() {
                    p { class: "lead", "Todavía nadie. Cuando alguien entre verás aquí cuánto juega, y podrás devolverle sus cosas si un día las pierde." }
                } else {
                    ul { class: "list",
                        for person in people {
                            li { key: "{person.name}",
                                Somebody {
                                    view: view.clone(),
                                    open: open().as_ref() == Some(&person.name),
                                    ontoggle: {
                                        let name = person.name.clone();
                                        move |_| {
                                            let next = (open().as_ref() != Some(&name)).then(|| name.clone());
                                            open.set(next);
                                        }
                                    },
                                    onask: move |what| asking.set(Some(what)),
                                    person,
                                }
                            }
                        }
                    }
                }
            }
        }
        match asking() {
            Some(Ask::Ban(name)) => rsx! {
                if let Some(person) = find(&name) {
                    Ban { id: view.id.clone(), person, onclose: move |_| asking.set(None) }
                }
            },
            Some(Ask::GiveBack(name)) => rsx! {
                if let Some(person) = find(&name) {
                    GiveBack { view: view.clone(), person, onclose: move |_| asking.set(None) }
                }
            },
            None => rsx! {},
        }
    }
}

/// Con una ficha abierta nadie cambia de sitio: si alguien entrara justo al ir a
/// pulsar «Vetar», debajo del ratón quedaría otra persona.
fn settle(now: &mut [Regular], shown: &[Regular]) {
    now.sort_by_key(|p| shown.iter().position(|s| s.name == p.name).unwrap_or(usize::MAX));
}

/// El nombre con el que el dueño conoce a esa persona.
fn known(person: &Regular) -> &str {
    person.friend.as_ref().unwrap_or(&person.name)
}

/// «Jugando como AnaMC desde hace 35 min», «Jugó ayer a las 21:40».
fn state(person: &Regular, now: NaiveDateTime) -> String {
    let alias = if known(person) == person.name { String::new() } else { format!(" como {}", person.name) };
    match (person.since, person.last) {
        (Some(since), _) => format!("Jugando{alias} desde hace {}", words::lasting(since, now)),
        _ if person.banned => format!("No puede entrar{alias}"),
        (None, Some(last)) => format!("{} {}{alias}", if person.owner { "Jugaste" } else { "Jugó" }, words::seen(last, now)),
        // El mundo es más antiguo que lo que apunta bonfire.
        (None, None) => format!("Ya {} en este mundo{alias}", if person.owner { "jugabas" } else { "jugaba" }),
    }
}

#[component]
fn Somebody(view: ServerView, person: Regular, open: bool, ontoggle: EventHandler<()>, onask: EventHandler<Ask>) -> Element {
    let name = known(&person);
    let light = person.since.map(|_| view.record.flame);
    rsx! {
        Person {
            picture: pics::camper(name, light),
            name: if person.owner { format!("{name} (tú)") } else { name.to_string() },
            state: state(&person, Local::now().naive_local()),
            side: words::played(person.played),
            away: person.since.is_none(),
            open,
            ontoggle,
        }
        if open {
            More { view, person: person.clone(), onask }
        }
    }
}

#[component]
fn More(view: ServerView, person: Regular, onask: EventHandler<Ask>) -> Element {
    let id = use_hook(|| view.id.clone());
    let name = use_hook(|| person.name.clone());
    let busy = use_signal(|| false);
    let on = view.phase == Phase::On;
    let given = view.events.iter().find(|e| matches!(&e.what, What::GaveBack(who) if *who == name)).map(|e| e.at);
    let mine = person.owner;
    let about = match given {
        _ if !person.things => format!("El juego todavía no ha guardado nada {}.", if mine { "tuyo" } else { "suyo" }),
        Some(at) => {
            let when = words::seen(at, Local::now().naive_local());
            format!("{} {when}. Desde aquí también se deshace.", if mine { "Las recuperaste" } else { "Se las devolviste" })
        }
        None if mine => "Lo que llevabas encima y tu nivel, como están en una copia.".into(),
        None => "Lo que llevaba encima y su nivel, como están en una copia.".into(),
    };
    let (for_kick, for_pardon) = ((id.clone(), name.clone()), (id, name.clone()));
    let (for_ban, for_things) = (name.clone(), name.clone());
    rsx! {
        div { class: "person-more",
            div {
                if person.things || person.last.is_some() {
                    Setting { label: if mine { "Recuperar tus cosas" } else { "Devolverle sus cosas" }, help: about,
                        button {
                            r#type: "button",
                            class: "btn",
                            disabled: !person.things,
                            onclick: move |_| onask.call(Ask::GiveBack(for_things.clone())),
                            "Elegir copia"
                        }
                    }
                }
                if person.since.is_some() && !mine {
                    Setting { label: "Sacar del juego", help: "Podrá volver a entrar cuando quiera.",
                        button {
                            r#type: "button",
                            class: "btn",
                            aria_busy: busy(),
                            onclick: move |_| {
                                let (id, name) = for_kick.clone();
                                go(busy, async move { engine().kick(&id, &name).await }, |()| ());
                            },
                            if busy() { "Echando" Wait {} } else { "Echar" }
                        }
                    }
                }
                if !mine {
                    Setting {
                        label: if person.banned { "Tiene un veto" } else { "Que no vuelva a entrar" },
                        help: match (on, person.banned) {
                            (false, _) => "Lo hace el propio juego: enciende antes el servidor.".to_string(),
                            (true, true) => format!("Con la cuenta {name} no puede entrar."),
                            (true, false) => format!("Con la cuenta {name}, hasta que le quites el veto."),
                        },
                        if person.banned {
                            button {
                                r#type: "button",
                                class: "btn",
                                disabled: !on,
                                aria_busy: busy(),
                                onclick: move |_| {
                                    let (id, name) = for_pardon.clone();
                                    go(busy, async move { engine().ban(&id, &name, false).await }, |()| ());
                                },
                                if busy() { "Quitando" Wait {} } else { "Quitar el veto" }
                            }
                        } else {
                            button {
                                r#type: "button",
                                class: "btn btn-danger",
                                disabled: !on,
                                onclick: move |_| onask.call(Ask::Ban(for_ban.clone())),
                                "Vetar"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Ban(id: String, person: Regular, onclose: EventHandler<()>) -> Element {
    let busy = use_signal(|| false);
    let now = if person.since.is_some() { "Está jugando y saldrá en el acto. " } else { "" };
    let code = match person.friend {
        Some(_) => " Su código seguirá sirviendo: para quitárselo también, hazlo en Amigos.",
        None => "",
    };
    rsx! {
        Confirm {
            title: "¿Vetar a {known(&person)}?",
            text: "{now}No podrá entrar con la cuenta {person.name} hasta que le quites el veto.{code}",
            action: "Vetar",
            doing: "Vetando",
            danger: true,
            busy: busy(),
            onaccept: move |_| {
                let (id, name) = (id.clone(), person.name.clone());
                go(busy, async move { engine().ban(&id, &name, true).await }, move |()| onclose.call(()));
            },
            onclose,
        }
    }
}

/// Elegir de qué momento es lo que se le devuelve.
#[component]
fn GiveBack(view: ServerView, person: Regular, onclose: EventHandler<()>) -> Element {
    let busy = use_signal(|| false);
    let mut picked = use_signal(|| 0usize);
    let whose = use_hook(|| (view.id.clone(), person.name.clone()));
    let found = use_resource({
        let whose = whose.clone();
        move || {
            let (id, name) = whose.clone();
            attempt(async move { engine().belongings(&id, &name).await })
        }
    });
    let (mine, inside) = (person.owner, person.since.is_some());
    let looking = found().is_none();
    let Belongings { now, kept, foreign } = found().flatten().unwrap_or_default();
    let choice = kept.get(picked()).cloned();
    let today = Local::now().naive_local();
    // Un plugin no guarda nada en el archivo de cada persona; un mod, sí.
    let kind = engine().game(&view.record.game).ok().and_then(|g| g.kind(&view.record.kind).ok());
    let modded = kind.and_then(|k| k.addons.as_ref()).is_some_and(|rules| rules.project_type == "mod");
    rsx! {
        Dialog {
            title: if mine { "Recuperar tus cosas".to_string() } else { format!("Devolverle sus cosas a {}", known(&person)) },
            onclose: move |_| if !busy() { onclose.call(()) },
            if looking {
                p { class: "muted", role: "status", "Mirando las copias " Wait {} }
            } else if kept.is_empty() {
                p { class: "muted",
                    if view.backups.is_empty() {
                        "Todavía no hay ninguna copia de este servidor. Se hacen solas mientras se juega, y también desde Copias."
                    } else if foreign > 0 {
                        "Las copias son de otra versión de Minecraft, y de ellas no se puede sacar lo de una sola persona. Para volver a una entera, ve a Copias."
                    } else {
                        "En las copias no hay nada distinto de lo que lleva ahora."
                    }
                }
            } else {
                if let Some(now) = now {
                    p { class: "muted", "Ahora: {words::lower(&words::things(&now))}." }
                }
                div { class: "options capped", role: "radiogroup", aria_label: "De qué momento",
                    for (at, one) in kept.iter().enumerate() {
                        Choice {
                            key: "{at}",
                            group: "momento",
                            title: words::moment(one.at, today),
                            about: match one.from {
                                Keeper::Backup(_) => words::things(&one.things),
                                Keeper::Before(_) => format!("Antes de la última devolución. {}", words::things(&one.things)),
                            },
                            on: picked() == at,
                            locked: busy(),
                            onpick: move |_| picked.set(at),
                        }
                    }
                }
                if let Some(one) = choice.as_ref().filter(|one| !one.things.items.is_empty()) {
                    details { key: "{picked}",
                        summary { class: "link", if mine { "Ver todo lo que llevabas" } else { "Ver todo lo que llevaba" } }
                        ul { class: "missing",
                            for (name, many) in one.things.items.iter() {
                                li { key: "{name}", "{name}" if *many > 1 { " ×{many}" } }
                            }
                        }
                    }
                }
                p { class: "small muted",
                    if mine {
                        "Tu cofre de ender y tu cama no cambian."
                    } else {
                        "Su cofre de ender y su cama no cambian."
                    }
                    if modded { " Lo que los mods apuntan de cada persona también vuelve a ese momento." }
                    match (inside, mine) {
                        (true, true) => " Estás jugando: saldrás un momento y podrás volver a entrar.",
                        (true, false) => " Está jugando: saldrá un momento y podrá volver a entrar.",
                        (false, _) => "",
                    }
                }
            }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| onclose.call(()),
                    if choice.is_some() { "Cancelar" } else { "Cerrar" }
                }
                if let Some(one) = choice {
                    button {
                        r#type: "button",
                        class: "btn btn-main",
                        aria_busy: busy(),
                        onclick: move |_| {
                            let ((id, name), from) = (whose.clone(), one.from.clone());
                            go(busy, async move { engine().give_back(&id, &name, &from).await }, move |()| onclose.call(()));
                        },
                        match (busy(), mine, inside) {
                            (true, true, _) => rsx! { "Recuperando" Wait {} },
                            (true, false, _) => rsx! { "Devolviendo" Wait {} },
                            (_, true, true) => rsx! { "Salir y recuperar" },
                            (_, true, false) => rsx! { "Recuperar" },
                            (_, false, true) => rsx! { "Sacar y devolver" },
                            (_, false, false) => rsx! { "Devolver" },
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn someone(name: &str) -> Regular {
        Regular {
            name: name.into(),
            friend: None,
            owner: false,
            since: None,
            last: None,
            played: Duration::ZERO,
            banned: false,
            things: true,
        }
    }

    #[test]
    fn dice_como_le_va_a_cada_cual() {
        let at = |hour, minute| NaiveDate::from_ymd_opt(2026, 12, 21).unwrap().and_hms_opt(hour, minute, 0).unwrap();
        let now = at(21, 46);
        let told = |change: fn(&mut Regular)| {
            let mut one = someone("AnaMC");
            (one.last, one.friend) = (Some(at(18, 20)), Some("Ana".into()));
            change(&mut one);
            (known(&one).to_string(), state(&one, now))
        };
        assert_eq!(told(|_| ()), ("Ana".into(), "Jugó hoy a las 18:20 como AnaMC".into()));
        assert_eq!(told(|p| p.since = p.last).1, "Jugando como AnaMC desde hace 3 h 26 min");
        assert_eq!(told(|p| p.banned = true).1, "No puede entrar como AnaMC");
        assert_eq!(told(|p| p.friend = Some("AnaMC".into())).1, "Jugó hoy a las 18:20");
        assert_eq!(told(|p| (p.friend, p.owner) = (None, true)), ("AnaMC".into(), "Jugaste hoy a las 18:20".into()));
        assert_eq!(told(|p| (p.friend, p.last) = (None, None)).1, "Ya jugaba en este mundo");
    }

    #[test]
    fn nadie_cambia_de_sitio_con_una_ficha_abierta() {
        let list = |names: &[&str]| names.iter().map(|n| someone(n)).collect::<Vec<_>>();
        let mut now = list(&["Nueva", "Nico", "Ana", "Luis"]);
        settle(&mut now, &list(&["Ana", "Luis", "Nico"]));
        assert_eq!(now, list(&["Ana", "Luis", "Nico", "Nueva"]));
    }
}
