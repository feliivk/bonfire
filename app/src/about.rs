//! What comes up when the bonfire name is clicked: which version this is and how to update it
//! without installing it again.

use crate::app::{SNAP, any_on, turning_off};
use crate::ui::{Dialog, Icon, Link, Wait, attempt, icon, reveal};
use crate::{engine, program, window};
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use engine::update::{self, Fresh, VERSION};
use i18n::{Language, t};
use std::time::Duration;
use tokio::time::sleep;

#[derive(Clone, PartialEq)]
enum Look {
    Searching,
    Current,
    Fresh(Fresh),
    Failed(String),
    /// Swapping the program. When it is done, it closes and the new one opens.
    Installing,
}

static LOOK: GlobalSignal<Look> = Signal::global(|| Look::Searching);
static OPEN: GlobalSignal<bool> = Signal::global(|| false);

const EVERY: Duration = Duration::from_secs(60 * 60);

const LICENCES: &str = concat!(include_str!("../assets/licenses.txt"), "\n\n\n", include_str!("../assets/library-licenses.txt"));

async fn look() {
    if *LOOK.peek() == Look::Installing {
        return;
    }
    let found = match engine().look_for_update(program()).await {
        Ok(Some(fresh)) => Look::Fresh(fresh),
        Ok(None) => Look::Current,
        // Without internet, the news already known still holds.
        Err(_) if matches!(*LOOK.peek(), Look::Fresh(_)) => return,
        Err(e) => Look::Failed(engine::explain(&e)),
    };
    if *LOOK.peek() != Look::Installing {
        *LOOK.write() = found;
    }
}

/// Checks on opening and every now and then, saying nothing if there is no news.
pub fn use_updates() {
    use_future(|| async {
        // The window is already open: this version works and the previous one is not needed.
        update::tidy(program());
        loop {
            look().await;
            sleep(EVERY).await;
        }
    });
}

fn install(fresh: Fresh) {
    *LOOK.write() = Look::Installing;
    spawn_forever(async move {
        let back = Look::Fresh(fresh.clone());
        let work = async move { engine().install_update(&fresh, program(), &|_, _| {}).await };
        match attempt(work).await {
            Some(()) => window::leave(Some(program())).await,
            // It may have been published half done: check again how it stands.
            None => {
                *LOOK.write() = back;
                look().await;
            }
        }
    });
}

/// Only shows up when a new version is waiting.
#[component]
pub fn UpdateButton() -> Element {
    let Look::Fresh(fresh) = LOOK() else { return rsx! {} };
    rsx! {
        button { class: "btn btn-main", onclick: move |_| show(),
            Icon { svg: icon::DOWNLOAD }
            span { {t!("Update to {version}", version = fresh.notice.version)} }
        }
    }
}

#[component]
pub fn About() -> Element {
    let mut reading = use_signal(|| false);
    if !OPEN() {
        return rsx! {};
    }
    let busy = LOOK() == Look::Installing;
    let off = turning_off(&SNAP.read());
    let close = move |()| {
        if !busy {
            *OPEN.write() = false;
        }
    };
    rsx! {
        Dialog { title: format!("bonfire {VERSION}"), onclose: close,
            div { class: "update", role: "status",
                match LOOK() {
                    Look::Searching => rsx! {
                        p { class: "muted", {t!("Looking for a new version")} }
                        Wait {}
                    },
                    Look::Current => rsx! {
                        p { class: "muted", {t!("There is no newer version.")} }
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| again(), {t!("Check again")} }
                    },
                    Look::Failed(why) => rsx! {
                        p { class: "muted", "{why}" }
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| again(), {t!("Try again")} }
                    },
                    Look::Fresh(fresh) => rsx! {
                        div { class: "stack-s",
                            h3 { {t!("Version {version} is here", version = fresh.notice.version)} }
                            ul { class: "news",
                                for (i, note) in fresh.notice.told(Language::current()).to_vec().into_iter().enumerate() {
                                    li { key: "{i}", "{note}" }
                                }
                            }
                            // Elsewhere only the page opens, and nothing is turned off.
                            if cfg!(windows) && !off.is_empty() {
                                p { class: "small muted", "{off}" }
                            }
                        }
                        if cfg!(windows) {
                            // Without this, the focus stays on the list of changes.
                            button { r#type: "button", class: "btn btn-main", autofocus: true, onclick: move |_| install(fresh.clone()),
                                if any_on(&SNAP.read()) { {t!("Turn off and update")} } else { {t!("Update")} }
                            }
                        } else {
                            // On Linux the program belongs to a package, and is changed along with
                            // it.
                            Link { page: update::PAGE.to_string(), class: "btn btn-main", {t!("Download it")} }
                        }
                    },
                    Look::Installing => rsx! {
                        p { class: "muted", {t!("Installing the new version. The window closes and opens again by itself.")} }
                        Wait {}
                    },
                }
            }
            if !busy {
                p { class: "small muted", {t!("Your servers, their backups and your settings are in a single folder on this PC. Updating doesn't touch them.")} }
                div { class: "row",
                    button { r#type: "button", class: "btn btn-s", onclick: move |_| reveal(engine().folder()),
                        Icon { svg: icon::FOLDER }
                        {t!("Open the folder")}
                    }
                }
                p { class: "small muted",
                    {t!("Free software (AGPL-3.0).")} " "
                    Link { page: update::CODE.to_string(), class: "link link-whole", {t!("See the code")} }
                }
                details { ontoggle: move |_| reading.set(true),
                    summary { class: "link", {t!("Licenses of fonts, icons and libraries")} }
                    // Thousands of lines: they are only there if someone opens them.
                    if reading() {
                        pre { {LICENCES} }
                    }
                }
                div { class: "row row-end",
                    button { r#type: "button", class: "btn btn-quiet", onclick: move |_| close(()), {t!("Close")} }
                }
            }
        }
    }
}

/// Opens the window and checks again.
pub fn show() {
    *OPEN.write() = true;
    again();
}

fn again() {
    // With an update in view, it checks without removing it.
    if matches!(*LOOK.peek(), Look::Current | Look::Failed(_)) {
        *LOOK.write() = Look::Searching;
    }
    spawn_forever(look());
}
