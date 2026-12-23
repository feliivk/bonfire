//! The program's settings, which belong to no server. Saved as soon as they are touched.

use crate::about;
use crate::app::{Page, open};
use crate::home::Scene;
use crate::ui::{Icon, Segments, Setting, Switch, Wait, check, icon, reveal};
use crate::{engine, program, tray, window, words};
use dioxus::prelude::*;
use engine::prefs::{OnClose, Prefs as Values};
use engine::update::VERSION;
use i18n::{Language, mark, t, tr};
use std::sync::atomic::{AtomicBool, Ordering};

pub static PREFS: GlobalSignal<Values> = Signal::global(|| engine().prefs());

/// `false` if it could not be saved; then everything stays as it was.
pub fn change(edit: impl FnOnce(&mut Values)) -> bool {
    let done = check(engine().set_prefs(edit)).is_some();
    *PREFS.write() = engine().prefs();
    done
}

const CLOSING: [(OnClose, &str, &str); 3] =
    [(OnClose::Ask, "ask", mark!("Ask")), (OnClose::Hide, "hide", tray::HIDE), (OnClose::Leave, "leave", mark!("Turn off"))];
/// Where it goes when minimized. The first is the usual one on Windows.
const PLACES: [(&str, &str); 2] = [("taskbar", mark!("Taskbar")), ("clock", mark!("Next to the clock"))];
const SIZES: [u16; 4] = [90, 100, 125, 150];

/// The whole window is mounted again, and the focus has to come back to where it was.
static SPOKE: AtomicBool = AtomicBool::new(false);

fn speak(code: &str) {
    let Some(new) = Language::read(code) else { return };
    if change(|p| p.language = new.code().into()) {
        new.speak();
        SPOKE.store(true, Ordering::Relaxed);
        document::eval(&format!("document.documentElement.lang = '{}'", new.code()));
    }
}

/// The one that leads to settings, top right.
#[component]
pub fn Gear() -> Element {
    rsx! {
        button { r#type: "button", class: "btn btn-icon", aria_label: t!("Settings"), title: t!("Settings"), onclick: move |_| open(Page::Prefs),
            Icon { svg: icon::GEAR }
        }
    }
}

#[component]
pub fn Prefs() -> Element {
    let now = PREFS();
    let mut with_pc = use_signal(|| engine().opens_with_pc());
    let closing = CLOSING.iter().find(|c| c.0 == now.on_close).map_or("", |c| c.1);
    rsx! {
        Scene {
            div { class: "camp-name", h1 { {t!("Settings")} } }
            // Where the gear is: the same gesture goes in and out.
            button { r#type: "button", class: "btn btn-icon", aria_label: t!("Close the settings"), title: t!("Close"), onclick: move |_| open(Page::Home),
                Icon { svg: icon::CLOSE }
            }
        }
        div { class: "page",
            div { class: "narrow",
                section {
                    h2 { {t!("The window")} }
                    Setting { label: t!("Language"), r#for: "language",
                        select {
                            id: "language",
                            class: "select",
                            onchange: move |e| speak(&e.value()),
                            onmounted: move |e| async move {
                                if SPOKE.swap(false, Ordering::Relaxed) {
                                    let _ = e.set_focus(true).await;
                                }
                            },
                            for one in Language::ALL {
                                option { key: "{one.code()}", value: one.code(), lang: one.code(), selected: one == Language::current(), {one.name()} }
                            }
                        }
                    }
                    Setting {
                        label: t!("When you close it"),
                        help: t!("With a server on. {still_on}", still_on = tr(tray::STILL_ON)),
                        Segments {
                            label: t!("When you close the window"),
                            options: CLOSING.iter().map(|(_, id, name)| (id.to_string(), tr(name).to_string())).collect::<Vec<_>>(),
                            value: closing,
                            onchange: move |id: String| {
                                if let Some(new) = CLOSING.iter().find(|c| c.1 == id) {
                                    change(|p| p.on_close = new.0);
                                }
                            },
                        }
                    }
                    if cfg!(windows) {
                        Setting {
                            label: t!("When you minimize it"),
                            help: t!("Next to the clock it takes no room in the taskbar. It comes back with a click on its icon."),
                            Segments {
                                label: t!("When you minimize the window"),
                                options: PLACES.iter().map(|(id, name)| (id.to_string(), tr(name).to_string())).collect::<Vec<_>>(),
                                value: PLACES[usize::from(now.minimize_to_tray)].0,
                                onchange: move |id: String| _ = change(|p| p.minimize_to_tray = id == PLACES[1].0),
                            }
                        }
                    }
                    if let Some(on) = with_pc() {
                        Switch {
                            label: t!("Open when the PC turns on"),
                            help: t!("It stays hidden next to the clock, and the schedules of your servers are kept without you opening it."),
                            on,
                            onchange: move |on| {
                                check(engine().open_with_pc(on, program()));
                                with_pc.set(engine().opens_with_pc());
                            },
                        }
                    }
                    Setting { label: t!("Size"), help: t!("Of the letters, the buttons and the drawing."),
                        Segments {
                            label: t!("Size"),
                            options: SIZES.iter().map(|n| (n.to_string(), format!("{n} %"))).collect::<Vec<_>>(),
                            value: now.zoom.to_string(),
                            onchange: move |n: String| {
                                let Ok(zoom) = n.parse() else { return };
                                if change(|p| p.zoom = zoom) {
                                    window::zoom(zoom);
                                }
                            },
                        }
                    }
                    Switch {
                        label: t!("Moving drawings"),
                        help: t!("The fire, the snow and the petals. Still, they use a little less battery."),
                        on: now.fire_moves,
                        onchange: move |on| _ = change(|p| p.fire_moves = on),
                    }
                }
                section {
                    h2 { {t!("On this PC")} }
                    if cfg!(any(windows, target_os = "linux")) {
                        Switch {
                            label: t!("Keep it awake"),
                            help: t!("While a server is on. The screen still turns off, and you can put it to sleep whenever you want."),
                            on: now.stay_awake,
                            onchange: move |on| _ = change(|p| p.stay_awake = on),
                        }
                    }
                    Setting { label: t!("Your folder"), help: t!("The servers, their backups and these settings."), code: engine().folder().display().to_string(),
                        button { r#type: "button", class: "btn", onclick: move |_| reveal(engine().folder()),
                            Icon { svg: icon::FOLDER }
                            {t!("Open the folder")}
                        }
                    }
                    Usage {}
                }
                section {
                    h2 { {t!("This version")} }
                    Setting { label: t!("Version {it}", it = VERSION), help: t!("Updating doesn't touch your servers."),
                        button { r#type: "button", class: "btn", onclick: move |_| about::show(), {t!("Look for a new one")} }
                    }
                }
            }
        }
    }
}

/// What each thing takes up. With large worlds it takes a moment to know.
#[component]
fn Usage() -> Element {
    let space = use_resource(|| engine().space());
    let told = |bytes: u64| if bytes == 0 { t!("nothing").into() } else { words::size(bytes) };
    rsx! {
        Setting { label: t!("What it takes"), help: t!("If the backups take too much, keep fewer from the Backups tab of each server."),
            match &*space.read() {
                None => rsx! { Wait {} },
                Some(Err(_)) => rsx! { span { class: "muted", {t!("Couldn't work it out")} } },
                Some(Ok(space)) => rsx! {
                    dl { class: "facts",
                        dt { {t!("Servers")} }
                        dd { {told(space.servers)} }
                        dt { {t!("Backups")} }
                        dd { {told(space.backups)} }
                        dt { {t!("Java and downloads")} }
                        dd { {told(space.rest)} }
                        if let Some(free) = space.free {
                            dt { {t!("Free on the drive")} }
                            dd { {told(free)} }
                        }
                    }
                },
            }
        }
    }
}
