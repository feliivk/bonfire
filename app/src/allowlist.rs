//! The Minecraft allowlist: who was left out and who is in.

use crate::engine;
use crate::ui::{Icon, Notice, Setting, Wait, check, go, icon};
use dioxus::prelude::*;
use engine::{Player, Who};
use i18n::t;
use std::time::Duration;
use tokio::time::sleep;

/// How often it is read again: it also changes from inside the game.
const EVERY: Duration = Duration::from_secs(1);

/// Someone came to the door and the list did not let them in.
#[component]
pub fn Refused(id: String, player: Player) -> Element {
    let busy = use_signal(|| false);
    let name = player.name;
    let (title, text) = match player.who {
        Who::Owner => (t!("You couldn't join").into(), t!("Your player, {name}, is not in the allowlist.")),
        Who::Friend(friend) if friend != name => {
            (t!("{friend} couldn't join"), t!("They play as {name}, which is not in the allowlist."))
        }
        _ => (t!("{name} couldn't join"), t!("They are not in the allowlist.").to_string()),
    };
    let (server, wanted) = (id.clone(), name.clone());
    rsx! {
        Notice { title, text,
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-s btn-quiet", disabled: busy(), onclick: move |_| _ = check(engine().turn_away(&id, &name)), {t!("Not now")} }
                button {
                    r#type: "button",
                    class: "btn btn-s",
                    aria_busy: busy(),
                    onclick: move |_| {
                        let (id, name) = (server.clone(), wanted.clone());
                        go(busy, async move { engine().admit(&id, &name, true).await }, |()| ());
                    },
                    if busy() { {t!("Adding")} Wait {} } else { {t!("Let them in")} }
                }
            }
        }
    }
}

/// The names on the list, to remove or add.
#[component]
pub fn Allowed(id: String, on: bool) -> Element {
    let id = use_hook(|| id);
    let mut names = use_signal(|| engine().allowed(&id).unwrap_or_default());
    use_future({
        let id = id.clone();
        move || {
            let id = id.clone();
            async move {
                loop {
                    sleep(EVERY).await;
                    if let Ok(now) = engine().allowed(&id)
                        && now != *names.peek()
                    {
                        names.set(now);
                    }
                }
            }
        }
    });
    let mut wanted = use_signal(String::new);
    let busy = use_signal(|| false);
    let change = use_callback(move |(name, inside): (String, bool)| {
        let (id, again) = (id.clone(), id.clone());
        go(busy, async move { engine().admit(&id, &name, inside).await }, move |()| {
            names.set(engine().allowed(&again).unwrap_or_default());
            if inside {
                wanted.set(String::new());
            }
        });
    });
    let help = if on {
        t!("With their Minecraft name. Anyone left out also shows up above, so you can let them in.")
    } else {
        t!("To change it, turn on the server: it's Minecraft that looks up each account.")
    };
    rsx! {
        Setting { label: t!("Who is in the list"), help, wide: true, r#for: "list",
            div { class: "stack-s",
                if names().is_empty() {
                    p { class: "small muted", {t!("Nobody yet.")} }
                } else {
                    ul { class: "names",
                        for name in names() {
                            li { key: "{name}",
                                span { "{name}" }
                                if on {
                                    button {
                                        r#type: "button",
                                        class: "btn btn-quiet btn-s btn-icon",
                                        aria_label: t!("Remove {name} from the list"),
                                        title: t!("Remove"),
                                        disabled: busy(),
                                        onclick: move |_| change.call((name.clone(), false)),
                                        Icon { svg: icon::CLOSE }
                                    }
                                }
                            }
                        }
                    }
                }
                form {
                    class: "order",
                    onsubmit: move |e| {
                        e.prevent_default();
                        let name = wanted().trim().to_string();
                        if !name.is_empty() {
                            change.call((name, true));
                        }
                    },
                    input {
                        id: "list",
                        class: "input",
                        maxlength: "32",
                        autocomplete: "off",
                        spellcheck: "false",
                        placeholder: t!("Name in Minecraft"),
                        disabled: !on,
                        value: "{wanted}",
                        oninput: move |e| wanted.set(e.value()),
                    }
                    button { r#type: "submit", class: "btn", disabled: !on, aria_busy: busy(), {t!("Add")} }
                }
            }
        }
    }
}
