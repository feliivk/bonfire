//! A server's mods, ready for the player's launcher.

use crate::ui::{Dialog, Icon, Wait, go, icon, reveal};
use crate::{engine, words};
use dioxus::prelude::*;
use engine::{KitFile, Whose};
use i18n::t;

#[component]
pub fn KitButton(whose: Whose) -> Element {
    let busy = use_signal(|| false);
    let mut ready = use_signal(|| None::<KitFile>);
    let own = matches!(whose, Whose::Own(_));
    let make = move |_| {
        let whose = whose.clone();
        let work = async move {
            match whose {
                Whose::Own(id) => engine().kit(&id).await,
                Whose::Friend(id) => engine().guest_kit(id).await,
            }
        };
        go(busy, work, move |file| ready.set(Some(file)));
    };
    rsx! {
        button { r#type: "button", class: "btn btn-s", aria_busy: busy(), onclick: make,
            if busy() { {t!("Getting ready")} Wait {} } else { Icon { svg: icon::PACKAGE } {t!("Prepare for my launcher")} }
        }
        if let Some(file) = ready() {
            Ready { file, own, onclose: move |()| ready.set(None) }
        }
    }
}

#[component]
fn Ready(file: KitFile, own: bool, onclose: EventHandler<()>) -> Element {
    let name = words::file(&file.path);
    let what = match &file.mods[..] {
        [one] => t!("“{name}” has the mod {one} and the server already in Multiplayer."),
        all => t!("“{name}” has {n} mods and the server already in Multiplayer.", n = all.len()),
    };
    // Some may only be needed on the server: there is no telling here.
    let lacking = match (file.missing, own) {
        (1, true) => t!("One is not on Modrinth. If it's needed to play, copy it from the server's mods folder.").to_string(),
        (n, true) => {
            t!("{n} are not on Modrinth. If any are needed to play, copy them from the server's mods folder.")
        }
        (1, false) => t!("One is not on Modrinth. Ask whoever runs the server if you need it.").to_string(),
        (n, false) => t!("{n} are not on Modrinth. Ask whoever runs the server which ones you need."),
    };
    let list = |names: &[String], more: usize| {
        rsx! {
            ul { class: "missing",
                for (i, name) in names.iter().enumerate() {
                    li { key: "{i}", "{name}" }
                }
                if more > 0 { li { {t!("and {n} more", n = more)} } }
            }
        }
    };
    let names = list(&file.others, file.missing.saturating_sub(file.others.len()));
    let busy = use_signal(|| false);
    let path = file.path.clone();
    let known = file.launchers.first().map(|(_, name)| name.clone());
    rsx! {
        Dialog { title: t!("Ready for your launcher"), onclose,
            p { class: "muted", "{what}" }
            if file.mods.len() > 1 {
                details {
                    summary { class: "link", {t!("See what it has")} }
                    {list(&file.mods, 0)}
                }
            }
            ol { class: "steps",
                if let Some(known) = &known {
                    li { {t!("Open it in {known} and accept the new instance.")} }
                    li { {t!("When it finishes downloading, come back here and press Play.")} }
                } else {
                    li { {t!("Open your launcher: Prism, MultiMC, ATLauncher or the Modrinth app.")} }
                    li { {t!("Import the file. In some of them you can just drag it to the window.")} }
                    li { {t!("Play with the new instance.")} }
                }
            }
            if file.missing > 0 {
                p { class: "muted", "{lacking}" }
                if file.missing <= 6 {
                    {names}
                } else {
                    details {
                        summary { class: "link", {t!("See which ones")} }
                        {names}
                    }
                }
            }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", onclick: move |_| onclose.call(()), {t!("Close")} }
                button {
                    r#type: "button",
                    class: if known.is_some() { "btn" } else { "btn btn-main" },
                    onclick: move |_| reveal(&path),
                    Icon { svg: icon::FOLDER }
                    {t!("See the file")}
                }
                for (i, (id, name)) in file.launchers.iter().cloned().enumerate() {
                    button {
                        key: "{id}",
                        r#type: "button",
                        class: if i == 0 { "btn btn-main" } else { "btn" },
                        aria_busy: busy(),
                        onclick: {
                            let file = file.clone();
                            move |_| {
                                let (file, id) = (file.clone(), id.clone());
                                go(busy, async move { engine().install_kit(&file, &id).await }, |()| ());
                            }
                        },
                        {t!("Open in {name}")}
                    }
                }
            }
        }
    }
}
