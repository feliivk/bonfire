//! A server's modpack: which one it is, how to move it to another version without losing the world
//! and how to go back to the previous one.

use crate::backups::{Anyway, or_why};
use crate::import::{EVERY, warning};
use crate::packs::{plays_on, upload_label};
use crate::shop::Picked;
use crate::ui::{Confirm, Dialog, Icon, Notice, Pic, Progress, Retry, Wait, again, attempt, browse, go, icon, say};
use crate::{engine, pick, pics, words};
use chrono::{Local, TimeDelta};
use dioxus::prelude::*;
use engine::providers::{Upload, best};
use engine::{Arrivals, Arrived, Before, Found, PackChange, PackFrom, PackInfo, ServerView, UNDO_DAYS, pack_order};
use i18n::t;
use std::cmp::Ordering;
use std::path::PathBuf;
use tokio::time::sleep;

/// A version that can be moved to.
#[derive(Clone, PartialEq)]
pub struct Next {
    version: String,
    /// Which Minecraft it is for, if known.
    game: String,
    /// Where it comes from.
    place: String,
    picture: String,
    pixels: bool,
    from: PackFrom,
    /// What is worth knowing from whoever made it.
    warning: Option<&'static str>,
}

impl Next {
    pub fn file(found: &Found, place: String) -> Next {
        Next {
            version: found.pack_version(),
            game: found.version.clone(),
            place,
            picture: found.icon.as_ref().map(|raw| pics::link("image/png", raw)).unwrap_or_default(),
            pixels: found.icon.as_deref().is_some_and(pics::tiny),
            from: PackFrom::File(found.path.clone()),
            warning: warning(found),
        }
    }

    fn upload(upload: Upload, pack: &PackInfo) -> Next {
        Next {
            version: upload.name.clone(),
            game: plays_on(&upload).cloned().unwrap_or_default(),
            place: upload.date.map(|d| t!("Published {day}", day = words::on_day(d))).unwrap_or_default(),
            picture: pack.icon.clone().unwrap_or_default(),
            pixels: false,
            from: PackFrom::Upload(upload),
            warning: None,
        }
    }
}

/// The instances on this PC that play with that modpack.
fn use_mine(game: String, pack: Option<PackInfo>) -> Resource<Vec<Found>> {
    use_resource(use_reactive!(|(game, pack)| async move {
        let Some(pack) = pack else { return vec![] };
        let mut all = engine().instances(&game).await;
        all.retain(|found| found.pack.as_ref().is_some_and(|other| other.is(&pack)));
        all
    }))
}

/// Which modpack the mods are from, and whether it needs changing.
#[component]
pub fn Follow(view: ServerView, pack: PackInfo) -> Element {
    // Open with nothing chosen, or with one already chosen.
    let mut open = use_signal(|| None::<Option<Next>>);
    let mine = use_mine(view.record.game.clone(), Some(pack.clone()));
    let locked = view.phase.alive();
    let order = |found: &Found| pack_order(&found.pack_version(), &pack.version);
    let differs = |found: &Found| !found.pack_version().is_empty() && order(found) != Some(Ordering::Equal);
    let other = mine.read().as_ref().filter(|all| all.iter().all(differs)).and_then(|all| all.first().cloned());
    // Rolling the server back to match is almost never what is wanted.
    let behind = other.as_ref().and_then(order) == Some(Ordering::Less);
    let other = other.map(|found| Next::file(&found, words::shorten(&found.name, 32)));
    let both = |yours: &Next| {
        let (name, version, own) = (&yours.place, &yours.version, &pack.version);
        if own.is_empty() {
            t!("Your instance “{name}” has {version}, and it's not known which one this server has.")
        } else {
            t!("Your instance “{name}” has {version}, and this server has {own}.")
        }
    };
    let enter = if behind { t!("To join, update your instance.") } else { t!("To join they have to be the same.") };
    // CurseForge items come without a picture, but this PC's instance has one.
    let own = mine.read().as_ref().and_then(|all| all.first()?.icon.clone());
    let picture = pack.icon.clone().or(own.as_ref().map(|raw| pics::link("image/png", raw))).unwrap_or_default();
    rsx! {
        Picked {
            src: picture,
            pixels: pack.icon.is_none() && own.as_deref().is_some_and(pics::tiny),
            title: words::pack(&pack.title, &pack.version),
            about: t!("Modpack by {name}. Its author chooses the mods.", name = pack.provider.name()),
            button { r#type: "button", class: "btn", disabled: locked, title: if locked { t!("Turn off the server first") }, onclick: move |_| open.set(Some(None)),
                Icon { svg: icon::RELOAD }
                {t!("Change version")}
            }
        }
        if let Some(next) = other {
            Notice {
                title: if pack.version.is_empty() { t!("You may be playing with another version") } else { t!("You play with another version") },
                text: words::phrases(&[&both(&next), enter]),
                if !behind {
                    button { r#type: "button", class: "btn btn-s", disabled: locked, title: if locked { t!("Turn off the server first") },
                        onclick: { let next = next.clone(); move |_| open.set(Some(Some(next.clone()))) },
                        {t!("Change to {version}", version = next.version)}
                    }
                }
            }
        }
        if let Some(first) = open() {
            Versions { view: view.clone(), first, onclose: move |()| open.set(None) }
        }
    }
}

#[derive(Clone, PartialEq)]
enum Step {
    Ask,
    /// The current state could not be saved, and why.
    Anyway(String),
}

/// Going back to the previous version, while it is kept. Also works if it is not known which
/// modpack the mods are from.
#[component]
pub fn Undo(view: ServerView, before: Before) -> Element {
    let mut asking = use_signal(|| None::<Step>);
    let undoing = use_signal(|| false);
    let id = use_hook(|| Signal::new(view.id.clone()));
    let locked = view.phase.alive();
    // With the time in view, the change is recognized even if there were several.
    let when = words::when(before.at, Local::now().naive_local());
    let until = words::until(before.at + TimeDelta::days(UNDO_DAYS));
    let (had, title) = match before.version.as_str() {
        "" => (
            t!("It had another version before. You can go back {until}, with the world as it was then."),
            t!("Go back to the previous one?").to_string(),
        ),
        version => {
            (t!("It had {version} before. You can go back {until}, with the world as it was then."), t!("Go back to {version}?"))
        }
    };
    let text = t!(
        "The mods and the world go back to how they were before the change ({when}). The world as it is now is saved in a backup first."
    );
    let undo = use_callback(move |anyway: bool| {
        let id = id();
        let work = async move {
            let done = or_why(engine().undo_pack(&id, anyway).await)?;
            // Once finished there is nothing left to undo and this is taken out of view.
            if let Ok(Some(folder)) = &done {
                say(t!("What was there was not deleted: it's in “{file}”, in the server's folder.", file = words::file(folder)));
            }
            Ok(done)
        };
        go(undoing, work, move |done| asking.set(done.err().map(Step::Anyway)));
    });
    rsx! {
        Notice { text: had,
            button { r#type: "button", class: "btn btn-s", disabled: locked, title: if locked { t!("Turn off the server first") }, onclick: move |_| asking.set(Some(Step::Ask)),
                Icon { svg: icon::UNDO }
                {t!("Go back")}
            }
        }
        match asking() {
            None => rsx! {},
            Some(Step::Ask) => rsx! {
                Confirm {
                    title: title,
                    text,
                    action: t!("Go back"),
                    doing: t!("Going back"),
                    busy: undoing(),
                    onaccept: move |()| undo(false),
                    onclose: move |()| asking.set(None),
                }
            },
            Some(Step::Anyway(why)) => rsx! {
                Anyway { why, busy: undoing(), onaccept: move |()| undo(true), onclose: move |()| asking.set(None) }
            },
        }
    }
}

/// Choosing another version, confirming it and seeing what changed.
#[component]
pub fn Versions(view: ServerView, #[props(default)] first: Option<Next>, onclose: EventHandler<()>) -> Element {
    let mut chosen = use_signal(|| first);
    let mut done = use_signal(|| None::<PackChange>);
    let busy = use_signal(|| false);
    let id = use_hook(|| view.id.clone());
    let name = view.record.pack.as_ref().map(|p| p.title.clone());
    // A function of its own, and the same one in all three: to Dioxus they are a single dialog, and
    // moving from one to another changes whom `onclose` calls. With the one passed in from outside
    // it would end up calling itself.
    let close = move |()| {
        if !busy() {
            onclose.call(());
        }
    };
    if let Some(change) = done() {
        let title = match change.version.as_str() {
            "" => t!("It now has the other version").into(),
            version => t!("It now has {version}"),
        };
        return rsx! { Dialog { title, onclose: close, Changed { change, onclose: close } } };
    }
    let Some(next) = chosen() else {
        let title = name.as_ref().map_or(t!("Another version of the mods").into(), |name| t!("Another version of {name}"));
        return rsx! {
            Dialog { title, onclose: close,
                Choices { view, onpick: move |next| chosen.set(Some(next)) }
                div { class: "row row-end",
                    button { r#type: "button", class: "btn btn-quiet", onclick: move |_| close(()), {t!("Cancel")} }
                }
            }
        };
    };
    let change = {
        let (id, from) = (id.clone(), next.from.clone());
        move |_| {
            let (id, from) = (id.clone(), from.clone());
            go(busy, async move { engine().change_pack(&id, from).await }, move |change| done.set(Some(change)));
        }
    };
    let (title, friends, action) = match next.version.as_str() {
        "" => (
            t!("Change to that version?").to_string(),
            t!("Your friends also have to change to that version to join.").to_string(),
            t!("Change to that version").to_string(),
        ),
        version => {
            (t!("Change to {version}?"), t!("Your friends also have to change to {version} to join."), t!("Change to {version}"))
        }
    };
    let moves = !next.game.is_empty() && next.game != view.record.version;
    rsx! {
        Dialog { title, onclose: close,
            Picked { src: next.picture.clone(), pixels: next.pixels, title: words::pack(name.as_deref().unwrap_or(t!("Modpack")), &next.version), about: next.place.clone(),
                button { r#type: "button", class: "btn btn-s", disabled: busy(), onclick: move |_| chosen.set(None), {t!("Choose another one")} }
            }
            ul { class: "news",
                li { {t!("The mods and their configuration change.")} }
                if moves {
                    li { {t!("It goes from Minecraft {version} to {game}. The mods you added are left turned off, because they are for the previous one.", version = view.record.version, game = next.game)} }
                    li { {t!("The world, the settings and your friends stay.")} }
                } else {
                    li { {t!("The world, the settings, your friends and the mods you added stay.")} }
                }
                li { {t!("A backup is made first, and you can go back for {days} days.", days = UNDO_DAYS)} }
            }
            p { class: "muted", "{friends}" }
            if let Some(warning) = next.warning {
                p { class: "muted", "{warning}" }
            }
            if let Some(job) = view.job.clone().filter(|_| busy()) {
                Progress { job }
            }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| close(()), {t!("Cancel")} }
                button { r#type: "button", class: "btn btn-main", aria_busy: busy(), onclick: change,
                    if busy() { {t!("Changing")} Wait {} } else { "{action}" }
                }
            }
        }
    }
}

/// The versions already on this PC and those its page publishes.
#[component]
fn Choices(view: ServerView, onpick: EventHandler<Next>) -> Element {
    let game = use_hook(|| view.record.game.clone());
    let pack = view.record.pack.clone();
    let mine = use_mine(game.clone(), pack.clone());
    let looking = use_signal(|| false);
    let mut seen = use_signal(Arrivals::default);
    use_future({
        let game = game.clone();
        move || {
            let game = game.clone();
            async move {
                loop {
                    let now = engine().arrivals(&game).await;
                    if *seen.peek() != now {
                        seen.set(now);
                    }
                    sleep(EVERY).await;
                }
            }
        }
    });
    let same = |found: &Found| found.pack.as_ref().is_none_or(|p| pack.as_ref().is_none_or(|own| own.is(p)));
    let arrived: Vec<Next> = seen()
        .list
        .iter()
        .filter_map(|one| match &one.what {
            Arrived::Server(found) if found.mods > 0 && same(found) => Some(Next::file(found, words::file(&one.path))),
            _ => None,
        })
        .collect();
    let mine: Vec<Next> =
        mine.read().iter().flatten().map(|found| Next::file(found, t!("Your instance “{name}”", name = found.name))).collect();
    let look = move |_| {
        let game = game.clone();
        async move {
            let Some(path) = pick::file(t!("Choose the file"), t!("Modpacks and server packs"), &["zip", "mrpack"]).await else {
                return;
            };
            let name = words::file(&path);
            go(looking, look_at(game, path), move |found| onpick.call(Next::file(&found, name)));
        }
    };
    let now = pack.as_ref().map(|p| p.version.clone()).unwrap_or_default();
    let page = pack.as_ref().and_then(|p| p.provider.pack_page(&p.slug));
    let outside = pack.as_ref().is_none_or(|p| !p.provider.inside());
    rsx! {
        if let Some(pack) = pack.clone().filter(|p| p.provider.inside()) {
            Published { pack, onpick }
        }
        if !mine.is_empty() || !arrived.is_empty() {
            ul { class: "list hits",
                for next in mine.into_iter().chain(arrived) {
                    li { key: "{next.place}", Row { current: !now.is_empty() && next.version == now, next, onpick } }
                }
            }
        }
        if outside {
            p { class: "muted",
                {t!("On the modpack's page go to Files, scroll down to Additional Files and download its “Server Pack”: it will show up here.")}
                if seen().busy { " " {t!("Your browser is downloading something")} " " Wait {} }
            }
        }
        div { class: "row",
            if let Some(page) = page.filter(|_| outside) {
                button { r#type: "button", class: "btn", onclick: move |_| browse(&page), Icon { svg: icon::LINK } {t!("Open its page")} }
            }
            button { r#type: "button", class: "btn", aria_busy: looking(), onclick: look,
                if looking() { {t!("Looking")} Wait {} } else { Icon { svg: icon::FOLDER } {t!("Choose a file")} }
            }
        }
    }
}

async fn look_at(game: String, path: PathBuf) -> anyhow::Result<Found> {
    engine().look(&game, &path).await
}

#[component]
fn Row(next: Next, current: bool, onpick: EventHandler<Next>) -> Element {
    let title = if next.version.is_empty() { t!("Version not given").to_string() } else { next.version.clone() };
    rsx! {
        button { r#type: "button", class: "hit", onclick: { let next = next.clone(); move |_| onpick.call(next.clone()) },
            Pic { src: next.picture.clone(), pixels: next.pixels, svg: icon::ARCHIVE }
            span { class: "hit-text",
                strong { "{title}" }
                span { class: "hit-facts", title: "{next.place}", "{next.place}" }
            }
            if current {
                span { class: "hit-side", span { {t!("The current one")} } }
            }
        }
    }
}

/// Those that can be downloaded from here.
#[component]
fn Published(pack: PackInfo, onpick: EventHandler<Next>) -> Element {
    let mut picked = use_signal(|| None::<String>);
    let site = pack.provider.name();
    let now = pack.upload.clone();
    let uploads = use_resource({
        let pack = pack.clone();
        move || {
            let pack = pack.clone();
            attempt(async move { engine().pack_versions(&pack).await })
        }
    });
    let list = uploads().flatten().unwrap_or_default();
    let failed = matches!(uploads(), Some(None));
    let chosen = list.iter().find(|u| Some(&u.id) == picked().as_ref()).or(best(&list)).cloned();
    let id = chosen.as_ref().map(|u| u.id.clone());
    let same = id.as_ref() == Some(&now);
    rsx! {
        div { class: "field",
            label { r#for: "modpack-version", {t!("Published on {site}")} }
            div { class: "toolbar",
                select {
                    id: "modpack-version",
                    class: "select",
                    disabled: list.is_empty(),
                    onchange: move |e| picked.set(Some(e.value())),
                    if list.is_empty() {
                        option {
                            if failed {
                                {t!("Couldn't look them up")}
                            } else if uploads().is_none() {
                                {t!("Looking for versions")}
                            } else {
                                {t!("There are none")}
                            }
                        }
                    }
                    for one in &list {
                        option { key: "{one.id}", value: "{one.id}", selected: Some(&one.id) == id.as_ref(),
                            {upload_label(one)}
                            if one.id == now { ", " {t!("the current one")} }
                        }
                    }
                }
                button { r#type: "button", class: "btn btn-main", disabled: chosen.is_none() || same,
                    onclick: move |_| if let Some(upload) = chosen.clone() { onpick.call(Next::upload(upload, &pack)) },
                    {t!("Choose")}
                }
            }
            if same {
                p { class: "help", {t!("It's the one it already has.")} }
            }
            if failed {
                Retry { text: t!("Check your internet connection."), onretry: move |()| again(uploads) }
            }
        }
    }
}

/// "12 updated, 3 new and 1 fewer".
fn counted(change: &PackChange) -> String {
    let updated = match change.updated.len() {
        1 => t!("1 updated").into(),
        n => t!("{n} updated"),
    };
    let added = match change.added.len() {
        1 => t!("1 new").into(),
        n => t!("{n} new"),
    };
    let all = [(&change.updated, updated), (&change.added, added), (&change.removed, t!("{n} fewer", n = change.removed.len()))];
    let all: Vec<String> = all.into_iter().filter(|(mods, _)| !mods.is_empty()).map(|(_, text)| text).collect();
    if all.is_empty() {
        t!("The mods are the same. Only their configuration was updated.").into()
    } else {
        t!("Mods: {names}.", names = words::names(&all, 3))
    }
}

#[component]
fn Changed(change: PackChange, onclose: EventHandler<()>) -> Element {
    let lists = [(t!("Updated"), &change.updated), (t!("New"), &change.added), (t!("No longer there"), &change.removed)];
    rsx! {
        p { {counted(&change)} }
        for (name, mods) in lists {
            if !mods.is_empty() {
                details { key: "{name}",
                    summary { "{name}" }
                    ul { class: "missing",
                        for (at, one) in mods.iter().enumerate() {
                            li { key: "{at}", "{one}" }
                        }
                    }
                }
            }
        }
        if !change.kept.is_empty() {
            p { class: "muted",
                {t!("The ones you added are still there: {names}.", names = words::names(&change.kept, 4))}
                if change.waiting { " " {t!("They are off, because they are for the previous Minecraft.")} }
            }
        }
        div { class: "row row-end",
            button { r#type: "button", class: "btn btn-main", onclick: move |_| onclose.call(()), {t!("Got it")} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_changes() {
        let list = |n: usize| (0..n).map(|i| i.to_string()).collect::<Vec<_>>();
        let change = |updated, added, removed| PackChange {
            updated: list(updated),
            added: list(added),
            removed: list(removed),
            ..PackChange::default()
        };
        assert_eq!(counted(&change(12, 3, 1)), "Mods: 12 updated, 3 new and 1 fewer.");
        assert_eq!(counted(&change(1, 0, 0)), "Mods: 1 updated.");
        assert!(counted(&change(0, 0, 0)).contains("the same"));
    }
}
