//! A server's settings: the game's, which come from its profile, and bonfire's. Saved as soon as
//! they are touched.

use crate::advanced::{Launch, Properties};
use crate::allowlist::Allowed;
use crate::instance::{Ask, ask};
use crate::ui::{
    Confirm, Flames, Icon, Link, Memory, Segments, Setting, Stepper, Switch, Wait, again, attempt, check, go, icon, reveal, say,
    tell, turn,
};
use crate::{engine, words};
use chrono::{Local, Timelike};
use dioxus::prelude::*;
use engine::profile::{Input, Setting as Rule, Value};
use engine::schedule::Schedule;
use engine::version::Version;
use engine::{PackInfo, Phase, ServerView};
use i18n::{t, tr};
use std::net::UdpSocket;

const GENERAL: &str = "general";
const SCHEDULE: &str = "schedule";
const MORE: &str = "mas";
const LAUNCH: &str = "launch";
const PROPERTIES: &str = "propiedades";

#[component]
pub fn Settings(view: ServerView) -> Element {
    let record = &view.record;
    let Ok(game) = engine().game(&record.game) else { return rsx! {} };
    let mut section = use_signal(|| game.groups.first().map_or(GENERAL.into(), |g| g.id.clone()));
    let sections = game.groups.iter().map(|g| (g.id.as_str(), &*g.name));
    let sections = sections.chain([(GENERAL, t!("General")), (SCHEDULE, t!("Schedule")), (MORE, t!("Folder and more"))]);
    let mut advanced = vec![(LAUNCH, t!("Launch"))];
    if let Some(rules) = &game.properties {
        advanced.push((PROPERTIES, &rules.file));
    }
    let id = view.id.clone();
    let entry = move |key: &'static str, name: &'static str| {
        rsx! {
            button { key: "{key}", aria_current: if section() == key { "true" }, onclick: move |_| section.set(key.into()), "{name}" }
        }
    };
    rsx! {
        div { class: "settings",
            nav { class: "sections", aria_label: t!("Groups of settings"),
                for (key, name) in sections {
                    {entry(key, name)}
                }
                span { {t!("Advanced")} }
                for (key, name) in advanced {
                    {entry(key, name)}
                }
            }
            match section().as_str() {
                GENERAL => rsx! { General { view: view.clone() } },
                SCHEDULE => rsx! { Timetable { id, schedule: record.schedule, before: record.schedule_before } },
                MORE => rsx! { More { view: view.clone() } },
                LAUNCH => rsx! { Launch { view: view.clone() } },
                PROPERTIES => rsx! { Properties { view: view.clone() } },
                group => rsx! {
                    div {
                        for rule in game.settings.iter().filter(|s| s.group == group && s.target(&record.version).is_some()) {
                            Fragment { key: "{rule.key}",
                                Rules {
                                    rule: rule.clone(),
                                    value: game.value(rule, &record.settings).clone(),
                                    fixed: rule.creation,
                                    onchange: {
                                        let (id, key) = (id.clone(), rule.key.clone());
                                        move |value| _ = check(engine().set(&id, &key, value))
                                    },
                                }
                                if game.allowlist.as_ref().is_some_and(|l| l.setting == rule.key) && *game.value(rule, &record.settings) == Value::Bool(true) {
                                    Allowed { id: id.clone(), on: view.phase == Phase::On }
                                }
                            }
                        }
                    }
                },
            }
        }
    }
}

/// A profile setting with its matching control.
#[component]
pub fn Rules(rule: Rule, value: Value, #[props(default)] fixed: bool, onchange: EventHandler<Value>) -> Element {
    let (label, help) = (rule.label.to_string(), rule.help.to_string());
    if fixed {
        return rsx! {
            Setting { label, help, span { class: "chosen", {spoken(&rule.input, &value)} } }
        };
    }
    rsx! {
        Control { label, help, input: rule.input.clone(), value, onchange }
    }
}

/// More options than these do not fit in view.
const AT_SIGHT: usize = 4;
/// And the letters that fit in that row in the narrowest window.
const IN_A_ROW: usize = 30;

/// The control for each kind of value. `code` is what it is called in its file.
#[component]
pub fn Control(
    label: String,
    #[props(default)] help: String,
    #[props(default)] code: String,
    input: Input,
    value: Value,
    #[props(default)] secret: bool,
    onchange: EventHandler<Value>,
) -> Element {
    match (input, value) {
        (Input::Toggle, Value::Bool(on)) => rsx! {
            Switch { label, help, code, on, onchange: move |on| onchange.call(Value::Bool(on)) }
        },
        (Input::Choice { options }, Value::Text(value)) => rsx! {
            Setting { label: label.clone(), help, code,
                if options.len() <= AT_SIGHT && options.iter().map(|(_, name)| name.chars().count()).sum::<usize>() <= IN_A_ROW {
                    Segments {
                        label,
                        options: options.into_iter().map(|(id, name)| (id, name.to_string())).collect::<Vec<_>>(),
                        value,
                        onchange: move |v| onchange.call(Value::Text(v)),
                    }
                } else {
                    select { class: "select", aria_label: "{label}", onchange: move |e| onchange.call(Value::Text(e.value())),
                        for (id, name) in options {
                            option { key: "{id}", value: "{id}", selected: id == value, "{name}" }
                        }
                    }
                }
            }
        },
        (Input::Number { min, max, unit }, Value::Int(value)) => rsx! {
            Setting { label: label.clone(), help, code,
                Stepper { label, value, min, max, unit: unit.to_string(), onchange: move |v| onchange.call(Value::Int(v)) }
            }
        },
        (Input::Text { max }, Value::Text(value)) => rsx! {
            Line { label, help, code, value, max, secret, onchange: move |v| onchange.call(Value::Text(v)) }
        },
        _ => rsx! {},
    }
}

/// The value of something that can no longer be changed, in words.
fn spoken(input: &Input, value: &Value) -> String {
    match (input, value) {
        (_, Value::Bool(on)) => if *on { t!("Yes") } else { t!("No") }.into(),
        (Input::Choice { options }, Value::Text(v)) => {
            options.iter().find(|(id, _)| id == v).map_or(v.clone(), |(_, name)| name.to_string())
        }
        (_, Value::Text(v)) if v.is_empty() => t!("Random").into(),
        _ => value.to_string(),
    }
}

/// A single line of text, saved on leaving the field or with Enter.
#[component]
fn Line(
    label: String,
    #[props(default)] help: String,
    #[props(default)] code: String,
    value: ReadSignal<String>,
    max: usize,
    #[props(default)] secret: bool,
    onchange: EventHandler<String>,
) -> Element {
    let id = use_hook(|| format!("texto-{}", crate::ui::next()));
    let mut draft = use_signal(|| value.cloned());
    use_effect(move || draft.set(value()));
    rsx! {
        Setting { label, help, code, r#for: id.clone(),
            input {
                id,
                class: "input",
                r#type: if secret { "password" } else { "text" },
                maxlength: "{max}",
                autocomplete: "off",
                value: "{draft}",
                oninput: move |e| draft.set(e.value()),
                onchange: move |_| {
                    let text = draft().trim().to_string();
                    if text != value() {
                        onchange.call(text);
                        // If it is not accepted, the previous value comes back.
                        draft.set(value());
                    }
                },
            }
        }
    }
}

/// This PC's address on the home network. Sends nothing: it only asks the system which way it would
/// go out.
fn home_address(port: u16) -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| format!("{ip}:{port}"))
}

#[component]
fn General(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let total = use_hook(engine::total_memory);
    let record = &view.record;
    // Only some games show an image next to the server.
    let shown = engine().game(&record.game).ok().filter(|g| g.icon.is_some());
    let shown = shown.map(|g| t!("The icon is also the one seen in {name}.", name = g.name)).unwrap_or_default();
    let (name_id, flame_id, memory_id, lan_id, restart_id) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
    let lan = match home_address(record.port).filter(|_| record.lan) {
        Some(address) if !cfg!(windows) => t!("Anyone on your network joins at {address} without a code."),
        Some(address) => {
            t!("Anyone on your network joins at {address} without a code. Windows may ask for your permission the first time.")
        }
        None => t!("Anyone on your same network joins without a code or bonfire.").into(),
    };
    rsx! {
        div {
            Line {
                label: t!("Name"),
                value: record.name.clone(),
                max: 32,
                onchange: move |name: String| _ = check(engine().rename(&name_id, &name)),
            }
            Setting { label: t!("Color of the fire"),
                Flames { value: record.flame, onchange: move |flame| _ = check(engine().edit(&flame_id, |r| r.flame = flame)) }
            }
            Setting { label: t!("Icon, landscape and group"), help: shown,
                button { class: "btn", onclick: move |_| ask(Ask::Style(id.clone())), Icon { svg: icon::EDIT } {t!("Change")} }
            }
            Setting { label: t!("Memory"), help: t!("The most it can use. Leave room for your own game."),
                Memory { value: record.memory, total, onchange: move |mb| _ = check(engine().edit(&memory_id, |r| r.memory = mb)) }
            }
            Switch {
                label: t!("Join from the home network"),
                help: lan,
                on: record.lan,
                onchange: move |on| _ = check(engine().edit(&lan_id, |r| r.lan = on)),
            }
            Switch {
                label: t!("Turn it back on if it crashes"),
                help: t!("If it fails several times in a row, it stays off and you are told."),
                on: record.restart,
                onchange: move |on| _ = check(engine().edit(&restart_id, |r| r.restart = on)),
            }
            Update { view: view.clone() }
        }
    }
}

/// Which version it uses and, if bonfire picks it, which one it can move to.
#[component]
fn Update(view: ServerView) -> Element {
    let record = &view.record;
    if let Some(pack) = &record.pack {
        return rsx! { Pack { id: view.id.clone(), about: words::flavour(record), pack: pack.clone(), locked: view.phase.alive() } };
    }
    if engine().game(&record.game).and_then(|g| g.kind(&record.kind)).is_ok_and(|k| k.hidden) {
        return rsx! {
            Setting { label: t!("Version"), help: t!("It uses {version} with the program it came with, so it's not updated from here.", version = record.version),
                span { class: "chosen", "{record.version}" }
            }
        };
    }
    rsx! { Releases { view } }
}

/// Which modpack it follows, and stopping following it.
#[component]
fn Pack(id: String, pack: PackInfo, about: String, locked: bool) -> Element {
    let mut asking = use_signal(|| false);
    let busy = use_signal(|| false);
    rsx! {
        Setting { label: t!("Modpack"), help: t!("{pack}, on {about}. To change to another version, go to Mods.", pack = words::pack(&pack.title, &pack.version)),
            div { class: "row row-end",
                if let Some(page) = pack.provider.pack_page(&pack.slug) {
                    Link { class: "btn", page, Icon { svg: icon::LINK } {t!("See its page")} }
                }
                button { r#type: "button", class: "btn", disabled: locked, title: if locked { t!("Turn off the server first") }, onclick: move |_| asking.set(true), {t!("Stop following it")} }
            }
        }
        if asking() {
            Confirm {
                title: t!("Stop following the modpack?"),
                text: t!("The mods stay as they are and you look after them yourself, one by one. You will no longer be able to change them all at once for those of another version."),
                action: t!("Stop following it"),
                doing: t!("One moment"),
                busy: busy(),
                onaccept: move |()| {
                    let id = id.clone();
                    go(busy, async move { engine().leave_pack(&id).await }, move |()| asking.set(false));
                },
                onclose: move |()| asking.set(false),
            }
        }
    }
}

#[component]
fn Releases(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let busy = use_signal(|| false);
    let mut asking = use_signal(|| false);
    let mut wanted = use_signal(|| None::<String>);
    let releases = use_resource({
        let (game, kind) = (view.record.game.clone(), view.record.kind.clone());
        move || {
            let (game, kind) = (game.clone(), kind.clone());
            attempt(async move { engine().releases(&game, &kind).await })
        }
    });
    let record = &view.record;
    let newer: Vec<_> = releases()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| Version::parse(&r.version) > Version::parse(&record.version))
        .collect();
    let kind = engine().game(&record.game).ok().and_then(|g| g.kind(&record.kind).ok());
    let place = kind.and_then(|k| k.addons.as_ref()).map(|a| a.title.clone()).unwrap_or_default();
    let kind = kind.map_or("", |k| &k.name);
    // To start with, the newest one that is already stable. Test versions have to be picked.
    let chosen = wanted()
        .or_else(|| newer.iter().find(|r| !r.testing).map(|r| r.version.clone()))
        .filter(|v| newer.iter().any(|r| r.version == *v));
    let help = match (releases(), &chosen) {
        (None, _) => t!("Checking if there is a newer one."),
        (Some(None), _) => t!("Couldn't check if there is a newer one."),
        (_, None) if newer.is_empty() => t!("It's the newest there is."),
        (_, None) => t!("The newest ones are still for testing and may fail."),
        (_, Some(_)) => t!("There is a newer one."),
    };
    let testing = newer.iter().any(|r| chosen.as_ref() == Some(&r.version) && r.testing);
    let ready = view.phase.idle() && view.job.is_none();
    let update = {
        let version = chosen.clone();
        move |()| {
            let Some(version) = version.clone() else { return };
            let (id, place) = (id.clone(), place.clone());
            // What is missing shows above, with the progress.
            asking.set(false);
            go(
                busy,
                async move {
                    let left_out = engine().update(&id, &version).await?;
                    if !left_out.is_empty() {
                        let names = words::names(&left_out, 5);
                        tell(match left_out.len() {
                            1 => t!(
                                "{names} is off because it was not found for {version}. Look for it again in {place} in a few days."
                            ),
                            _ => t!(
                                "{names} are off because they were not found for {version}. Look for them again in {place} in a few days."
                            ),
                        });
                    }
                    Ok(())
                },
                |()| (),
            );
        }
    };
    rsx! {
        Setting { label: t!("Version"), help: t!("It uses {kind} {version}. {help}", version = record.version),
            if matches!(releases(), Some(None)) {
                button { r#type: "button", class: "btn", onclick: move |_| again(releases), {t!("Try again")} }
            }
            if !newer.is_empty() {
                div { class: "stack-s",
                    select {
                        class: "select",
                        aria_label: t!("New version"),
                        onchange: move |e| wanted.set(Some(e.value())),
                        option { value: "", selected: chosen.is_none(), {t!("Stay on {version}", version = record.version)} }
                        for r in newer {
                            option { key: "{r.version}", value: "{r.version}", selected: chosen.as_ref() == Some(&r.version),
                                if r.testing { {words::testing(&r.version)} } else { "{r.version}" }
                            }
                        }
                    }
                    button {
                        class: "btn",
                        aria_busy: busy(),
                        disabled: !busy() && (!ready || chosen.is_none()),
                        title: if !ready { t!("Turn off the server first") },
                        onclick: move |_| if !busy() { asking.set(true) },
                        if busy() { {t!("Updating")} Wait {} } else { {t!("Update")} }
                    }
                }
            }
        }
        if let Some(version) = chosen.filter(|_| asking()) {
            Confirm {
                title: t!("Change to {version}?"),
                text: words::phrases(&[
                    if testing { t!("It's for testing and may fail.") } else { "" },
                    &t!("A backup is made first, because the world can no longer go back to {version}.", version = record.version),
                    &t!("Your friends will also have to use {version}."),
                ]),
                action: t!("Update"),
                onaccept: update,
                onclose: move |()| asking.set(false),
            }
        }
    }
}

fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn minutes(text: &str) -> Option<u16> {
    let time = chrono::NaiveTime::parse_from_str(text.get(..5)?, "%H:%M").ok()?;
    Some((time.hour() * 60 + time.minute()) as u16)
}

#[component]
fn Timetable(id: String, schedule: Option<Schedule>, before: Option<Schedule>) -> Element {
    let id = use_hook(|| id);
    // On clearing a time, or if it could not be saved, the previous one stays: drawing it again
    // writes it back.
    let mut round = use_signal(|| 0);
    let _ = round();
    let set = use_callback(move |schedule| {
        if check(engine().set_schedule(&id, schedule)).is_none() {
            round += 1;
        }
    });
    let Some(plan) = schedule else {
        return rsx! {
            div {
                Switch {
                    label: t!("Turn on and off by itself"),
                    help: t!("At the hours you choose, if bonfire is open."),
                    on: false,
                    onchange: move |_| set(Some(before.unwrap_or(Schedule { days: [true; 7], on: 18 * 60, off: 0 }))),
                }
            }
        };
    };
    let now = Local::now().naive_local();
    let soon = plan.next(now).map_or(t!("Choose at least one day.").into(), |e| {
        let when = words::coming(e.at, now);
        if e.on { t!("Next: it turns on {when}.") } else { t!("Next: it turns off {when}.") }
    });
    let late = if plan.off <= plan.on { t!("It's that hour of the next day.") } else { "" };
    let warned = t!("Anyone playing gets a warning 5 minutes before and another 1 minute before.");
    // "M T W T F S S", in one text: each language shortens its days in its own way.
    let letters = t!("M T W T F S S").split_whitespace().zip(words::DAYS);
    rsx! {
        div {
            Switch {
                label: t!("Turn on and off by itself"),
                help: t!("At the hours you choose, if bonfire is open."),
                on: true,
                onchange: move |_| set(None),
            }
            Setting { label: t!("Days"), help: soon,
                div { class: "days", role: "group", aria_label: t!("Days it turns on"),
                    for (i, (letter, name)) in letters.enumerate() {
                        label { key: "{name}", title: tr(name),
                            input {
                                r#type: "checkbox",
                                aria_label: tr(name),
                                checked: plan.days[i],
                                onclick: move |e| turn(&e, || {
                                    let mut plan = plan;
                                    plan.days[i] = !plan.days[i];
                                    set(Some(plan));
                                }),
                            }
                            span { "{letter}" }
                        }
                    }
                }
            }
            Setting { label: t!("Turns on"), r#for: "schedule-on",
                input {
                    id: "schedule-on",
                    class: "input",
                    r#type: "time",
                    value: clock(plan.on),
                    onchange: move |e| match minutes(&e.value()) {
                        Some(on) => set(Some(Schedule { on, ..plan })),
                        None => round += 1,
                    },
                }
            }
            Setting { label: t!("Turns off"), help: words::phrases(&[late, warned]), r#for: "schedule-off",
                input {
                    id: "schedule-off",
                    class: "input",
                    r#type: "time",
                    value: clock(plan.off),
                    onchange: move |e| match minutes(&e.value()) {
                        Some(off) => set(Some(Schedule { off, ..plan })),
                        None => round += 1,
                    },
                }
            }
        }
    }
}

#[component]
fn More(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let mut name = use_signal(String::new);
    let mut saved = use_signal(|| false);
    // The template that would be lost by saving this one.
    let mut twin = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    let (for_template, for_folder, for_copy, for_export) = (id.clone(), id.clone(), id.clone(), id.clone());
    let for_program = id.clone();
    let own = engine().game(&view.record.game).and_then(|g| g.kind(&view.record.kind)).is_ok_and(|k| k.hidden);
    let save = use_callback(move |()| {
        twin.set(None);
        if check(engine().save_template(&for_template, &name())).is_some() {
            name.set(String::new());
            saved.set(true);
        }
    });
    let for_twin = id.clone();
    let ready = view.record.build.is_some() && view.phase != Phase::Installing;
    rsx! {
        div {
            Setting { label: t!("Duplicate it or take it to another PC"), help: t!("With the world or without it. Friends don't go to the copy."),
                div { class: "row",
                    button { class: "btn", disabled: !ready, onclick: move |_| ask(Ask::Copy(for_copy.clone())), Icon { svg: icon::COPY } {t!("Duplicate")} }
                    button { class: "btn", disabled: !ready, onclick: move |_| ask(Ask::Export(for_export.clone())), Icon { svg: icon::UPLOAD } {t!("Export")} }
                }
            }
            Setting {
                label: t!("Save as a template"),
                help: t!("You will be able to choose these same settings when you create another server."),
                r#for: "template",
                form {
                    class: "order",
                    onsubmit: move |e| {
                        e.prevent_default();
                        match engine().template_named(&for_twin, &name()) {
                            Some(old) => twin.set(Some(old)),
                            None => save(()),
                        }
                    },
                    input {
                        id: "template",
                        class: "input",
                        maxlength: "32",
                        autocomplete: "off",
                        placeholder: if saved() { t!("Saved") } else { t!("Name") },
                        value: "{name}",
                        oninput: move |e| {
                            saved.set(false);
                            name.set(e.value());
                        },
                    }
                    button { class: "btn", r#type: "submit", disabled: name().trim().is_empty(), {t!("Save")} }
                }
            }
            Setting { label: t!("Server files"), help: t!("The world, the configuration and the logs."),
                button {
                    class: "btn",
                    onclick: move |_| if let Some(folder) = check(engine().server_folder(&for_folder)) { reveal(&folder) },
                    Icon { svg: icon::FOLDER }
                    {t!("Open the folder")}
                }
            }
            if ready && !own {
                Setting {
                    label: t!("Download the program again"),
                    help: t!("In case it doesn't turn on because a file is missing or damaged. The world, the mods and the settings don't change."),
                    button {
                        class: "btn",
                        aria_busy: busy(),
                        disabled: !busy() && (!view.phase.idle() || view.job.is_some()),
                        title: if view.phase.alive() { t!("Turn off the server first") },
                        onclick: move |_| {
                            let id = for_program.clone();
                            // Nothing changes in the window: if it is not said, nobody knows.
                            go(busy, async move { engine().reinstall(&id).await }, |()| say(t!("The server's program is back in its place.").into()));
                        },
                        if busy() { {t!("Downloading")} Wait {} } else { Icon { svg: icon::DOWNLOAD } {t!("Download it again")} }
                    }
                }
            }
            Setting {
                label: t!("Delete the server"),
                help: if view.phase.alive() { t!("Turn it off first.") } else { t!("It goes to the recycle bin of your PC, with the world and the backups.") },
                button {
                    class: "btn btn-danger",
                    disabled: view.phase.alive() || view.phase == Phase::Installing,
                    onclick: move |_| ask(Ask::Delete(id.clone())),
                    {t!("Delete")}
                }
            }
        }
        if let Some(old) = twin() {
            Confirm {
                title: t!("Replace “{old}” with this one?"),
                text: t!("You already have a template with that name. The servers you made with it don't change."),
                action: t!("Replace it"),
                onaccept: move |()| save(()),
                onclose: move |()| twin.set(None),
            }
        }
    }
}
