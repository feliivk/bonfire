//! Who plays on a server: when they were there, how long they have played and what can be done with
//! each one.

use crate::create::Choice;
use crate::ui::{Confirm, Dialog, Person, Setting, Wait, attempt, go};
use crate::{engine, pics, words};
use chrono::{Local, NaiveDateTime};
use dioxus::prelude::*;
use engine::{Belongings, Keeper, Phase, Regular, ServerView, What};
use i18n::t;
use std::time::Duration;
use tokio::time::sleep;

/// How often to look again: playtime keeps growing.
const EVERY: Duration = Duration::from_secs(2);

/// What is being asked, and about whom.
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
    // What just happened shows right away.
    let last = view.events.first().cloned();
    use_effect(use_reactive!(|last| {
        let _ = last;
        reading.restart();
    }));
    let find = |name: &str| all.read().iter().flatten().find(|p| p.name == name).cloned();
    rsx! {
        div { class: "stack narrow",
            h2 { {t!("Who has played")} }
            if let Some(people) = all() {
                if people.is_empty() {
                    p { class: "lead", {t!("Nobody yet. When someone joins you will see here how much they play, and you can give them back their things if they ever lose them.")} }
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

/// With a card open nobody changes place: if someone joined just as "Ban" was about to be clicked,
/// another person would end up under the mouse.
fn settle(now: &mut [Regular], shown: &[Regular]) {
    now.sort_by_key(|p| shown.iter().position(|s| s.name == p.name).unwrap_or(usize::MAX));
}

/// The name the owner knows that person by.
fn known(person: &Regular) -> &str {
    person.friend.as_ref().unwrap_or(&person.name)
}

/// "Playing as AnaMC for 35 min", "Played yesterday at 21:40".
fn state(person: &Regular, now: NaiveDateTime) -> String {
    // The name in the game, when it is not the one the owner knows them by.
    let alias = Some(&person.name).filter(|name| known(person) != *name);
    match (person.since.map(|at| words::lasting(at, now)), person.last.map(|at| words::seen(at, now)), alias) {
        (Some(time), _, None) => t!("Playing for {time}"),
        (Some(time), _, Some(name)) => t!("Playing as {name} for {time}"),
        (None, _, None) if person.banned => t!("Can't join").into(),
        (None, _, Some(name)) if person.banned => t!("Can't join as {name}"),
        (None, Some(when), _) if person.owner => t!("You played {when}"),
        (None, Some(when), None) => t!("Played {when}"),
        (None, Some(when), Some(name)) => t!("Played {when}, as {name}"),
        // The world is older than what bonfire has recorded.
        (None, None, _) if person.owner => t!("You had already played in this world").into(),
        (None, None, None) => t!("Had already played in this world").into(),
        (None, None, Some(name)) => t!("Had already played in this world, as {name}"),
    }
}

#[component]
fn Somebody(view: ServerView, person: Regular, open: bool, ontoggle: EventHandler<()>, onask: EventHandler<Ask>) -> Element {
    let name = known(&person);
    let light = person.since.map(|_| view.record.flame);
    rsx! {
        Person {
            picture: pics::camper(name, light),
            name: if person.owner { t!("{name} (you)") } else { name.to_string() },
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
        _ if !person.things && mine => t!("The game hasn't saved anything of yours yet.").into(),
        _ if !person.things => t!("The game hasn't saved anything of theirs yet.").into(),
        Some(at) => {
            let when = words::seen(at, Local::now().naive_local());
            if mine {
                t!("You got them back {when}. It can also be undone from here.")
            } else {
                t!("You gave them back {when}. It can also be undone from here.")
            }
        }
        None if mine => t!("What you were carrying and your level, as they are in a backup.").into(),
        None => t!("What they were carrying and their level, as they are in a backup.").into(),
    };
    let (for_kick, for_pardon) = ((id.clone(), name.clone()), (id, name.clone()));
    let (for_ban, for_things) = (name.clone(), name.clone());
    rsx! {
        div { class: "person-more",
            div {
                if person.things || person.last.is_some() {
                    Setting { label: if mine { t!("Get your things back") } else { t!("Give them their things back") }, help: about,
                        button {
                            r#type: "button",
                            class: "btn",
                            disabled: !person.things,
                            onclick: move |_| onask.call(Ask::GiveBack(for_things.clone())),
                            {t!("Choose a backup")}
                        }
                    }
                }
                if person.since.is_some() && !mine {
                    Setting { label: t!("Take out of the game"), help: t!("They can come back whenever they want."),
                        button {
                            r#type: "button",
                            class: "btn",
                            aria_busy: busy(),
                            onclick: move |_| {
                                let (id, name) = for_kick.clone();
                                go(busy, async move { engine().kick(&id, &name).await }, |()| ());
                            },
                            if busy() { {t!("Kicking")} Wait {} } else { {t!("Kick")} }
                        }
                    }
                }
                if !mine {
                    Setting {
                        label: if person.banned { t!("They are banned") } else { t!("Keep them from coming back") },
                        help: match (on, person.banned) {
                            (false, _) => t!("It's the game that does it: turn on the server first.").to_string(),
                            (true, true) => t!("They can't join with the account {name}."),
                            (true, false) => t!("With the account {name}, until you lift the ban."),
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
                                if busy() { {t!("Removing")} Wait {} } else { {t!("Lift the ban")} }
                            }
                        } else {
                            button {
                                r#type: "button",
                                class: "btn btn-danger",
                                disabled: !on,
                                onclick: move |_| onask.call(Ask::Ban(for_ban.clone())),
                                {t!("Ban")}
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
    let now = if person.since.is_some() { t!("They are playing and will be disconnected at once.") } else { "" };
    let code = match person.friend {
        Some(_) => t!("Their code will still work: to remove it too, do it in Friends."),
        None => "",
    };
    rsx! {
        Confirm {
            title: t!("Ban {name}?", name = known(&person)),
            text: words::phrases(&[now, &t!("They won't be able to join with the account {name} until you lift the ban.", name = person.name), code]),
            action: t!("Ban"),
            doing: t!("Banning"),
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

/// Choosing which moment what they get back is from.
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
    // A plugin saves nothing in each person's file; a mod does.
    let kind = engine().game(&view.record.game).ok().and_then(|g| g.kind(&view.record.kind).ok());
    let modded = kind.and_then(|k| k.addons.as_ref()).is_some_and(|rules| rules.mods());
    rsx! {
        Dialog {
            title: if mine { t!("Get your things back").to_string() } else { t!("Give {name} their things back", name = known(&person)) },
            onclose: move |_| if !busy() { onclose.call(()) },
            if looking {
                p { class: "muted", role: "status", {t!("Looking at the backups")} " " Wait {} }
            } else if kept.is_empty() {
                p { class: "muted",
                    if view.backups.is_empty() {
                        {t!("There are no backups of this server yet. They are made by themselves while people play, and also from Backups.")}
                    } else if foreign > 0 {
                        {t!("The backups are from another version of Minecraft, and one person's things can't be taken out of them. To go back to a whole one, go to Backups.")}
                    } else {
                        {t!("There is nothing in the backups that is different from what they have now.")}
                    }
                }
            } else {
                if let Some(now) = now {
                    p { class: "muted", {t!("Now: {what}.", what = words::lower(&words::things(&now)))} }
                }
                div { class: "options capped", role: "radiogroup", aria_label: t!("From which moment"),
                    for (at, one) in kept.iter().enumerate() {
                        Choice {
                            key: "{at}",
                            group: "momento",
                            title: words::moment(one.at, today),
                            about: match one.from {
                                Keeper::Backup(_) => words::things(&one.things),
                                Keeper::Before(_) => t!("Before the last time they were given back. {things}", things = words::things(&one.things)),
                            },
                            on: picked() == at,
                            locked: busy(),
                            onpick: move |_| picked.set(at),
                        }
                    }
                }
                if let Some(one) = choice.as_ref().filter(|one| !one.things.items.is_empty()) {
                    details { key: "{picked}",
                        summary { class: "link", if mine { {t!("See everything you were carrying")} } else { {t!("See everything they were carrying")} } }
                        ul { class: "missing",
                            for (name, many) in one.things.items.iter() {
                                li { key: "{name}", "{name}" if *many > 1 { " ×{many}" } }
                            }
                        }
                    }
                }
                p { class: "small muted",
                    if mine {
                        {t!("Your ender chest and your bed don't change.")}
                    } else {
                        {t!("Their ender chest and their bed don't change.")}
                    }
                    if modded { " " {t!("What mods write down about each person also goes back to that moment.")} }
                    if inside {
                        " "
                        if mine {
                            {t!("You are playing: you will leave for a moment and can then come back.")}
                        } else {
                            {t!("They are playing: they will leave for a moment and can then come back.")}
                        }
                    }
                }
            }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| onclose.call(()),
                    if choice.is_some() { {t!("Cancel")} } else { {t!("Close")} }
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
                            (true, true, _) => rsx! { {t!("Getting them back")} Wait {} },
                            (true, false, _) => rsx! { {t!("Giving them back")} Wait {} },
                            (_, true, true) => rsx! { {t!("Leave and get them back")} },
                            (_, true, false) => rsx! { {t!("Get them back")} },
                            (_, false, true) => rsx! { {t!("Take out and give back")} },
                            (_, false, false) => rsx! { {t!("Give back")} },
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
    fn says_how_each_one_is_doing() {
        let at = |hour, minute| NaiveDate::from_ymd_opt(2026, 12, 21).unwrap().and_hms_opt(hour, minute, 0).unwrap();
        let now = at(21, 46);
        let told = |change: fn(&mut Regular)| {
            let mut one = someone("AnaMC");
            (one.last, one.friend) = (Some(at(18, 20)), Some("Ana".into()));
            change(&mut one);
            (known(&one).to_string(), state(&one, now))
        };
        assert_eq!(told(|_| ()), ("Ana".into(), "Played today at 6:20 PM, as AnaMC".into()));
        assert_eq!(told(|p| p.since = p.last).1, "Playing as AnaMC for 3 h 26 min");
        assert_eq!(told(|p| p.banned = true).1, "Can't join as AnaMC");
        assert_eq!(told(|p| p.friend = Some("AnaMC".into())).1, "Played today at 6:20 PM");
        assert_eq!(told(|p| (p.friend, p.owner) = (None, true)), ("AnaMC".into(), "You played today at 6:20 PM".into()));
        assert_eq!(told(|p| (p.friend, p.last) = (None, None)).1, "Had already played in this world");
    }

    #[test]
    fn nobody_changes_place_with_a_card_open() {
        let list = |names: &[&str]| names.iter().map(|n| someone(n)).collect::<Vec<_>>();
        let mut now = list(&["New", "Nico", "Ana", "Luis"]);
        settle(&mut now, &list(&["Ana", "Luis", "Nico"]));
        assert_eq!(now, list(&["Ana", "Luis", "Nico", "New"]));
    }
}
