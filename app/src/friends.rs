//! Friends: who was invited, what they can do and how their connection is doing.

use crate::server::leads;
use crate::ui::{Confirm, CopyButton, Icon, Link, Notice, Person, Retry, Switch, Wait, again, attempt, check, go, icon, reveal};
use crate::{engine, pics, words};
use chrono::Local;
use dioxus::prelude::*;
use engine::{Access, FriendView, Phase, Record, ServerView, SideView};
use i18n::t;

const EVENTS: usize = 6;

#[component]
pub fn Friends(view: ServerView, open: Signal<Option<String>>) -> Element {
    rsx! {
        div { class: "columns",
            div { class: "stack",
                // Inviting someone opens their card, with the code in view.
                Invite { id: view.id.clone(), main: view.phase == Phase::On && view.friends.is_empty(), onadded: move |name| open.set(Some(name)) }
                if view.friends.is_empty() {
                    p { class: "lead", {t!("When you invite someone they show up here. You can see if they are playing, how their connection is doing and what you let them do.")} }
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
                        h2 { {t!("Latest")} }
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
            label { r#for: "invite", {t!("Invite a friend")} }
            div { class: "order",
                input {
                    id: "invite",
                    class: "input",
                    maxlength: "32",
                    autocomplete: "off",
                    placeholder: t!("Their name or nickname"),
                    aria_describedby: "invite-help",
                    aria_invalid: empty(),
                    value: "{name}",
                    oninput: move |e| {
                        empty.set(false);
                        name.set(e.value());
                    },
                }
                button { class: if main { "btn btn-main" } else { "btn" }, r#type: "submit", aria_busy: busy(),
                    if busy() { {t!("Inviting")} Wait {} } else { {t!("Invite")} }
                }
            }
            p { id: "invite-help", class: "help", "data-error": if empty() { "" },
                if empty() { {t!("Type a name, to know whose code it is.")} } else { {t!("Each friend gets their own code, which only works on one PC.")} }
            }
        }
    }
}

fn state(friend: &FriendView) -> String {
    match &friend.playing {
        Some(player) if *player == friend.name => t!("Playing").into(),
        Some(player) => t!("Playing as {player}"),
        None if friend.online => t!("Connected, not in the game").into(),
        None if friend.joined_before => t!("Offline").into(),
        None => t!("Hasn't used their code yet").into(),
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

/// An operator came in with another account, and may be a different person.
fn doubt(access: &Access) -> Option<(String, String)> {
    access.player.clone().zip(access.pending.clone()).filter(|_| access.operator)
}

fn message(server: &ServerView, code: &str) -> String {
    let record = &server.record;
    let game = engine().game(&record.game).map_or("", |g| &g.name);
    let what = match &record.pack {
        Some(pack) => {
            t!("{pack}, for {game} {version}", pack = words::pack(&pack.title, &pack.version), version = record.version)
        }
        None => format!("{game} {}", record.version),
    };
    t!("Come play on “{name}” ({what}).\n\nOpen bonfire, choose “Join with a code” and paste this:\n\n{code}", name = record.name)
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
                p { class: "small muted", {t!("Their code is now tied to their PC and is no use to anyone else. If they change PC, remove their access and invite them again.")} }
            } else if let Some(Some(code)) = code() {
                p { class: "small muted", {t!("Send them the message any way you like. If they don't have bonfire, send them the program too.")} }
                code { class: "code", "{code}" }
                div { class: "row",
                    CopyButton { class: if leads(&server.phase) { "" } else { "btn-main" }, label: t!("Copy message"), text: { let text = message(&server, &code); move |()| text.clone() } }
                    CopyButton { label: t!("Copy only the code"), text: { let code = code.clone(); move |()| code.clone() } }
                    button {
                        r#type: "button",
                        class: "btn btn-quiet",
                        onclick: move |_| if let Some(exe) = check(std::env::current_exe().map_err(Into::into)) { reveal(&exe) },
                        Icon { svg: icon::FOLDER }
                        {t!("Show the program")}
                    }
                }
            } else if code().is_some() {
                Retry { text: t!("Couldn't get their code ready."), onretry: move |()| again(code) }
            } else {
                p { class: "small muted", {t!("Getting their code ready")} " " Wait {} }
            }
            if let Some((old, new)) = doubt(&friend.access) {
                Notice { text: t!("They now join as “{new}”, but “{old}” is still the operator."),
                    button { r#type: "button", class: "btn btn-s", onclick: { let id = id.clone(); let name = name.clone(); move |_| _ = check(engine().accept_account(&id, Some(&name))) },
                        {t!("Move the permission to “{new}”")}
                    }
                }
            }
            div {
                Switch {
                    label: t!("Can turn on the server"),
                    help: t!("From their bonfire, as long as yours is open."),
                    on: friend.access.can_start,
                    onchange: move |on| start(|a, on| a.can_start = on, on),
                }
                Switch {
                    label: t!("Is an operator"),
                    help: t!("Can use commands inside the game, such as changing the game mode or kicking someone."),
                    on: friend.access.operator,
                    onchange: move |on| allow(|a, on| a.operator = on, on),
                }
            }
            div { class: "row",
                button { r#type: "button", class: "btn btn-danger", onclick: move |_| asking.set(true), {t!("Remove access")} }
            }
        }
        if asking() {
            Confirm {
                title: t!("Remove {name}'s access?"),
                text: if friend.playing.is_some() {
                    t!("They are playing and will be disconnected at once. To come back they will need another code.")
                } else {
                    t!("Their code will stop working. To come back they will need another one.")
                },
                action: t!("Remove access"),
                doing: t!("Removing"),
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

/// Someone playing from this PC uses an account that already came in with an invitation. It may be
/// the owner, from their other PC, or a visiting friend.
fn guest(record: &Record) -> Option<(String, String)> {
    let new = record.owner.pending.clone().filter(|_| record.owner.player.is_none() && record.owner.operator)?;
    let friend = record.friends.iter().find(|(_, access)| access.player.as_ref() == Some(&new))?.0.clone();
    Some((new, friend))
}

/// How the owner gets in, from this same PC.
#[component]
fn Mine(view: ServerView) -> Element {
    let steps = engine().game(&view.record.game).map(|g| g.join_steps.clone()).unwrap_or_default();
    let address = view.address.clone();
    let (id, same) = (view.id.clone(), view.id.clone());
    rsx! {
        section {
            h2 { {t!("To join yourself")} }
            p { class: "address", "{view.address}" }
            div { class: "row",
                CopyButton { class: "btn-s", label: t!("Copy address"), text: move |()| address.clone() }
            }
            ol { class: "steps",
                for step in steps {
                    li { key: "{step}", span { {step.replace("{version}", &view.record.version)} } }
                }
            }
            if let Some((old, new)) = doubt(&view.record.owner) {
                Notice { text: t!("“{new}” joined from this PC, and the operator is “{old}”."),
                    button { r#type: "button", class: "btn btn-s", onclick: move |_| _ = check(engine().accept_account(&same, None)), {t!("“{new}” is me too")} }
                }
            } else if let Some((new, friend)) = guest(&view.record) {
                Notice { text: t!("“{new}” joined from this PC, and also joins with {friend}'s invitation."),
                    button { r#type: "button", class: "btn btn-s", onclick: move |_| _ = check(engine().accept_account(&same, None)), {t!("“{new}” is me")} }
                }
            }
            Switch {
                label: t!("I am an operator"),
                help: t!("You can use commands inside the game."),
                on: view.record.owner.operator,
                onchange: move |on| _ = check(engine().allow(&id, None, |a| a.operator = on)),
            }
        }
    }
}

/// Voice chat and the map, if any. Goes inside a list of details.
#[component]
pub fn Sides(sides: Vec<SideView>, working: &'static str) -> Element {
    rsx! {
        for (i, side) in sides.into_iter().enumerate() {
            Fragment { key: "{i}",
                dt { "{side.name}" }
                dd {
                    if let Some(page) = side.page {
                        Link { page, {t!("Open")} }
                    } else if side.blocked {
                        {t!("Taken on this PC")}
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
            h2 { {t!("How it's going")} }
            dl { class: "facts",
                dt { {t!("On")} }
                dd { {words::lasting(since, Local::now().naive_local())} }
                if let Some(usage) = view.usage {
                    dt { {t!("Memory")} }
                    dd { {t!("{size} of {memory}", size = words::size(usage.memory), memory = words::memory(view.record.memory))} }
                    dt { {t!("Processor")} }
                    dd { "{usage.cpu:.0} %" }
                }
                Sides { sides: view.sides.clone(), working: t!("Reaches your friends") }
            }
        }
    }
}
