//! Backups: when they are made, which ones there are and how to go back to one.

use crate::ui::{Confirm, Dialog, Icon, Notice, Setting, Stepper, Wait, check, go, icon, reveal};
use crate::{engine, words};
use chrono::{Local, NaiveDateTime};
use dioxus::prelude::*;
use engine::backup::{Backup, Reason};
use engine::{NotSaved, Phase, Record, ServerView};
use i18n::t;
use std::path::PathBuf;

#[derive(Clone, PartialEq)]
enum Ask {
    Restore(Backup),
    /// The current state could not be saved, and why.
    Anyway(Backup, String),
    /// It is done, and where the previous state went.
    Kept(PathBuf),
    Delete(Backup),
}

fn reason(reason: Reason) -> &'static str {
    match reason {
        Reason::Manual => t!("Made by you"),
        Reason::Automatic => t!("Automatic"),
        Reason::Safety => t!("Before a change"),
    }
}

/// What is explained before going back to a backup. It brings the world and the configuration, but
/// not the mods.
fn warning(one: &Backup, record: &Record, now: NaiveDateTime) -> String {
    let when = words::when(one.at, now);
    let Some(version) = record.pack_then(one.at) else {
        return t!(
            "It's the one from {when}. The world as it is now is saved in another one first, in case you change your mind."
        );
    };
    let undo = record.before.as_ref().is_some_and(|b| b.copy == one.file);
    let then = match version {
        "" => t!("It's the one from {when}, when the modpack had another version."),
        version => t!("It's the one from {when}, when the modpack was on {version}."),
    };
    words::phrases(&[
        &then,
        t!("With today's mods, that world can lose things."),
        if undo { t!("To get back the mods of that time as well, use “Go back” in Mods.") } else { "" },
        t!("The world as it is now is saved in another one first."),
    ])
}

/// What is explained before deleting it.
fn farewell(one: &Backup, record: &Record, now: NaiveDateTime) -> String {
    let undo = record.before.as_ref().is_some_and(|b| b.copy == one.file);
    words::phrases(&[
        &t!(
            "The one from {when}. It goes to the recycle bin of your PC, so you can get it back from there.",
            when = words::when(one.at, now)
        ),
        if undo {
            t!("It has the world from before changing the modpack: without it, “Go back” no longer works.")
        } else {
            ""
        },
    ])
}

/// If the current state could not be saved, it is not a failure but a question, with the reason.
pub fn or_why(done: anyhow::Result<Option<PathBuf>>) -> anyhow::Result<Result<Option<PathBuf>, String>> {
    match done {
        Ok(aside) => Ok(Ok(aside)),
        Err(e) => e.downcast::<NotSaved>().map(|why| Err(why.0)),
    }
}

/// Going back even without a backup of the current state.
#[component]
pub fn Anyway(why: String, busy: bool, onaccept: EventHandler<()>, onclose: EventHandler<()>) -> Element {
    rsx! {
        Confirm {
            title: t!("Go back anyway?"),
            text: t!("What is there now couldn't be backed up. {why} If you go on, it's not deleted: it's kept apart, in another folder."),
            action: t!("Go back anyway"),
            doing: t!("Going back"),
            busy,
            onaccept,
            onclose,
        }
    }
}

#[component]
pub fn Backups(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let making = use_signal(|| false);
    let busy = use_signal(|| false);
    let mut asking = use_signal(|| None::<Ask>);
    // Halfway through turning on or off, it is writing the world.
    let still = view.phase.idle() || view.phase == Phase::On;
    let plan = view.record.backups.clone();
    let (for_new, for_hours, for_keep) = (id.clone(), id.clone(), id.clone());
    let now = Local::now().naive_local();
    let restore = {
        let id = id.clone();
        move |one: Backup, anyway: bool| {
            let (id, file) = (id.clone(), one.file.clone());
            let work = async move { or_why(engine().restore(&id, &file, anyway).await) };
            go(busy, work, move |done| {
                asking.set(match done {
                    Ok(aside) => aside.map(Ask::Kept),
                    Err(why) => Some(Ask::Anyway(one, why)),
                });
            });
        }
    };
    rsx! {
        div { class: "columns",
            div { class: "stack",
                div { class: "spread",
                    h2 { {t!("Backups of the world")} }
                    button {
                        class: "btn",
                        aria_busy: making(),
                        disabled: !still,
                        onclick: move |_| {
                            let id = for_new.clone();
                            go(making, async move { engine().backup(&id).await }, |()| ());
                        },
                        if making() { {t!("Copying")} Wait {} } else { Icon { svg: icon::PLUS } {t!("Make a backup")} }
                    }
                }
                if let Some(why) = view.backup_trouble.clone() {
                    Notice { bad: true, title: t!("The last automatic backup didn't work"), text: why }
                }
                if view.backups.is_empty() {
                    p { class: "lead", {t!("There are none yet. They can be made with the server on: nobody has to leave.")} }
                } else {
                    if view.phase.alive() {
                        p { class: "small muted", {t!("To go back to a backup, turn off the server first.")} }
                    }
                    ul { class: "list",
                        for one in view.backups.clone() {
                            li { key: "{one.file}", class: "item",
                                div {
                                    h3 { class: "nums", {words::moment(one.at, now)} }
                                    p { class: "nums", {t!("{reason}, version {version}, {size}", reason = reason(one.reason), version = one.version, size = words::size(one.size))} }
                                }
                                div { class: "row",
                                    button {
                                        class: "btn btn-s",
                                        disabled: !view.phase.idle() || view.job.is_some(),
                                        onclick: { let one = one.clone(); move |_| asking.set(Some(Ask::Restore(one.clone()))) },
                                        {t!("Go back to this one")}
                                    }
                                    button {
                                        class: "btn btn-quiet btn-s btn-icon",
                                        aria_label: t!("Delete the backup from {when}", when = words::when(one.at, now)),
                                        title: t!("Delete"),
                                        onclick: move |_| asking.set(Some(Ask::Delete(one.clone()))),
                                        Icon { svg: icon::TRASH }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            aside { class: "aside",
                section {
                    h2 { class: "level", {t!("Automatic backups")} }
                    div {
                        Setting { label: t!("How often"), help: t!("Only if someone has played since the last one."), r#for: "backup-hours",
                            select {
                                id: "backup-hours",
                                class: "select",
                                onchange: move |e| _ = check(engine().edit(&for_hours, |r| r.backups.hours = e.value().parse().ok())),
                                for (hours, name) in [("1", t!("Every hour")), ("3", t!("Every 3 hours")), ("6", t!("Every 6 hours")), ("12", t!("Every 12 hours")), ("24", t!("Every day")), ("", t!("Never"))] {
                                    option { key: "{name}", value: hours, selected: plan.hours.map(|h| h.to_string()).unwrap_or_default() == hours, "{name}" }
                                }
                            }
                        }
                        Setting { label: t!("How many are kept"), help: t!("The ones you make are not deleted by themselves."),
                            Stepper {
                                label: t!("How many automatic backups are kept"),
                                value: plan.keep as i64,
                                min: 1,
                                max: 50,
                                onchange: move |n| _ = check(engine().edit(&for_keep, |r| r.backups.keep = n as usize)),
                            }
                        }
                    }
                    p { class: "small muted", {t!("They are on the same drive as the world. To have one outside this PC, use “Export”, in Settings.")} }
                }
            }
        }
        if let Some(what) = asking() {
            match what {
                Ask::Restore(one) => rsx! {
                    Confirm {
                        title: t!("Go back to this backup?"),
                        text: warning(&one, &view.record, now),
                        action: t!("Go back to this backup"),
                        doing: t!("Restoring"),
                        busy: busy(),
                        onaccept: move |_| restore(one.clone(), false),
                        onclose: move |_| asking.set(None),
                    }
                },
                Ask::Anyway(one, why) => rsx! {
                    Anyway { why, busy: busy(), onaccept: move |()| restore(one.clone(), true), onclose: move |()| asking.set(None) }
                },
                Ask::Kept(folder) => rsx! {
                    Dialog { title: t!("You went back to that backup"), onclose: move |_| asking.set(None),
                        p { class: "muted",
                            {t!("What was there before is now in “{file}”, inside the server's folder. Delete it when you no longer need it.", file = words::file(&folder))}
                        }
                        div { class: "row row-end",
                            button { r#type: "button", class: "btn btn-quiet", onclick: move |_| asking.set(None), {t!("Close")} }
                            button { r#type: "button", class: "btn", onclick: move |_| reveal(&folder), Icon { svg: icon::FOLDER } {t!("Show the folder")} }
                        }
                    }
                },
                Ask::Delete(one) => rsx! {
                    Confirm {
                        title: t!("Delete this backup?"),
                        text: farewell(&one, &view.record, now),
                        action: t!("Delete"),
                        doing: t!("Deleting"),
                        danger: true,
                        busy: busy(),
                        onaccept: {
                            let id = id.clone();
                            move |_| {
                                let (id, file) = (id.clone(), one.file.clone());
                                go(busy, async move { engine().delete_backup(&id, &file).await }, move |()| asking.set(None));
                            }
                        },
                        onclose: move |_| asking.set(None),
                    }
                },
            }
        }
    }
}
