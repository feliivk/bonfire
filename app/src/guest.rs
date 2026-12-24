//! The other side: joining a friend's server.

use crate::app::{Page, SNAP, open};
use crate::camp::{Camp, Light};
use crate::friends::Sides;
use crate::instance::{Ask, MoreButton, Target, ask};
use crate::kit::KitButton;
use crate::play::PlayButton;
use crate::ui::{CopyButton, Icon, Link, Notice, Wait, check, go, icon, paste};
use crate::{engine, words};
use dioxus::prelude::*;
use engine::art::Flame;
use engine::{GuestPhase, HostState, Whose};
use i18n::t;

/// The server just joined for the first time.
static NEW: GlobalSignal<Option<u64>> = Signal::global(|| None);

/// Just the code, if what was pasted is the whole message.
fn only_code(text: &str) -> String {
    let mut words = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
    words.find(|w| w.starts_with("juego-") && w.len() > 20).unwrap_or(text).to_string()
}

#[component]
pub fn Join() -> Element {
    let mut code = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let mut enter = move || {
        if code().trim().is_empty() {
            error.set(Some(t!("Paste here the code your friend sent you.").into()));
            return;
        }
        match engine().join(&code()) {
            Ok(id) => {
                *NEW.write() = Some(id);
                open(Page::Guest(id));
            }
            Err(e) => error.set(Some(engine::explain(&e))),
        }
    };
    let mut write = move |text: String| {
        error.set(None);
        code.set(only_code(&text));
    };
    let mut pasting = use_signal(|| false);
    let put = move |_| async move {
        if pasting() {
            return;
        }
        pasting.set(true);
        let text = paste().await;
        pasting.set(false);
        if let Some(text) = text {
            write(text);
        }
    };
    rsx! {
        Camp { flame: Flame::Ember, light: Light::Out }
        div { class: "page",
            form {
                class: "join",
                novalidate: true,
                onsubmit: move |e| {
                    e.prevent_default();
                    enter();
                },
                h1 { {t!("Join with a code")} }
                div { class: "field",
                    label { class: "hidden-text", r#for: "code", {t!("Your friend's code")} }
                    div { class: "order",
                        input {
                            id: "code",
                            class: "input mono",
                            autocomplete: "off",
                            spellcheck: "false",
                            placeholder: t!("Paste the code here"),
                            aria_invalid: error().is_some(),
                            aria_describedby: "code-help",
                            value: "{code}",
                            oninput: move |e| write(e.value()),
                        }
                        button { r#type: "button", class: "btn", aria_busy: pasting(), onclick: put, {t!("Paste")} }
                    }
                    p { id: "code-help", class: "help", "data-error": "", role: "alert", {error().unwrap_or_default()} }
                }
                button { class: "btn btn-main", r#type: "submit", {t!("Join")} }
            }
        }
    }
}

#[component]
pub fn GuestPage(id: u64) -> Element {
    let view = use_memo(move || SNAP.read().guests.iter().find(|g| g.id == id).cloned());
    let busy = use_signal(|| false);
    let mut fresh = use_signal(|| false);
    use_effect(move || {
        // The first arrival is when the code gets tied to this PC.
        let arrived = view.read().as_ref().is_some_and(|g| g.phase == GuestPhase::Online);
        if arrived && NEW() == Some(id) {
            *NEW.write() = None;
            fresh.set(true);
        }
    });
    let Some(view) = view() else { return rsx! {} };

    let (tone, state) = words::guest(&view, false);
    let online = view.phase == GuestPhase::Online;
    let ended = matches!(view.phase, GuestPhase::Ended(_));
    let news = view.news.clone().filter(|_| online);
    let host = news.as_ref().map(|n| n.state);
    let steps = engine().game(&view.game).map(|g| g.join_steps.clone()).unwrap_or_default();
    let (mods, count) = news.as_ref().map(|n| (n.mods.clone(), n.count)).unwrap_or_default();
    let pack = news.as_ref().and_then(|n| n.pack.clone());
    let kit = news.as_ref().is_some_and(|n| n.kit.is_some()).then_some(id);
    let turn_on = move |_| go(busy, async move { engine().ask_to_start(id).await }, |()| ());
    rsx! {
        Camp {
            land: view.land,
            flame: view.flame,
            light: match host {
                Some(HostState::On) => Light::High,
                Some(HostState::Starting | HostState::Stopping) => Light::Low,
                None if online => Light::High,
                _ => Light::Out,
            },
            campers: news.as_ref().map(|n| n.players.clone()).unwrap_or_default(),
            div { class: "camp-name",
                h1 { "data-long": words::length(&view.name), "{view.name}" }
                p { class: "status", role: "status", "data-tone": tone.id(), i {} span { "{state}" } }
            }
            div { class: "row",
                if host == Some(HostState::On) {
                    PlayButton { whose: Whose::Friend(id), main: !view.playing }
                } else if host == Some(HostState::Off) && news.as_ref().is_some_and(|n| n.can_start) {
                    button { class: "btn btn-main", aria_busy: busy(), onclick: turn_on,
                        if busy() { {t!("Asking")} Wait {} } else { Icon { svg: icon::POWER } span { {t!("Turn on")} } }
                    }
                } else if matches!(view.phase, GuestPhase::Away(_)) {
                    button { class: "btn", onclick: move |_| _ = check(engine().retry_guest(id)),
                        Icon { svg: icon::RELOAD }
                        span { {t!("Try again")} }
                    }
                }
                MoreButton { target: Target::Guest(id), name: view.name.clone() }
            }
        }
        div { class: "page",
            match &view.phase {
                GuestPhase::Ended(why) => rsx! {
                    Notice { bad: true, title: t!("You can no longer join"), text: "{why}",
                        button { class: "btn btn-s", onclick: move |_| ask(Ask::Forget(id)), {t!("Remove from the list")} }
                    }
                },
                GuestPhase::Away(Some(why)) => rsx! {
                    Notice {
                        title: t!("You can't join yet"),
                        text: format!("{why}\n{}", t!("It keeps trying by itself every little while.")),
                    }
                },
                GuestPhase::Away(None) => rsx! {
                    Notice {
                        title: t!("Your friend's PC can't be reached"),
                        text: t!("It may be off, or have bonfire closed. It keeps trying by itself every little while."),
                    }
                },
                _ if host == Some(HostState::Off) && news.as_ref().is_some_and(|n| !n.can_start) => rsx! {
                    Notice { text: t!("The server is off. Ask your friend to turn it on, or to let you turn it on.") }
                },
                _ => rsx! {},
            }
            if fresh() {
                Notice { text: t!("The code is now tied to this PC: it's no use to anyone else."),
                    button { class: "btn btn-s", onclick: move |_| fresh.set(false), {t!("Got it")} }
                }
            }
            if online && view.sides.iter().any(|s| s.blocked && !s.web) {
                Notice { title: t!("You won't hear the voice chat"), text: t!("Another server or program on this PC uses the port it needs. As soon as you close it, the voice chat comes back by itself.") }
            }
            if let Some(pack) = pack {
                Notice { title: t!("Before joining, install the modpack"), text: t!("{pack}, for Minecraft {version}.", pack = words::pack(&pack.title, &pack.version), version = view.version),
                    if let Some(page) = pack.page() {
                        Link { class: "btn btn-s", page, Icon { svg: icon::LINK } {t!("See its page")} }
                    }
                }
            } else if !mods.is_empty() {
                Needed { mods, count, version: view.version.clone(), kit }
            }
            if !ended {
                div { class: "columns",
                    div { class: "stack",
                        h2 { {t!("To join")} }
                        if let Some(address) = view.address.clone() {
                            p { class: "address", "{address}" }
                            div { class: "row",
                                CopyButton { class: if host.is_none() && online { "btn-main" } else { "" }, label: t!("Copy address"), text: move |()| address.clone() }
                            }
                            ol { class: "steps",
                                for step in steps {
                                    li { key: "{step}", span { {step.replace("{version}", &view.version)} } }
                                }
                            }
                            p { class: "small muted", {t!("Leave bonfire open while you play: it's what connects you.")} }
                        } else {
                            p { class: "muted", {t!("The address will show up here once you are connected.")} }
                        }
                    }
                    aside { class: "aside",
                        section {
                            h2 { {t!("Your connection")} }
                            dl { class: "facts",
                                dt { {t!("Delay")} }
                                dd { {view.link.map_or(t!("Offline").into(), |l| t!("{ms} ms", ms = l.rtt.as_millis()))} }
                                if let Some(link) = view.link {
                                    dt { {t!("Path")} }
                                    dd { if link.direct { {t!("Straight to their PC")} } else { {t!("Through a relay")} } }
                                }
                                dt { {t!("Version")} }
                                dd { "{view.version}" }
                                if online {
                                    Sides { sides: view.sides.clone(), working: t!("Reaches you") }
                                }
                            }
                            if view.link.is_some_and(|l| !l.direct) {
                                p { class: "small muted", {t!("The two PCs couldn't connect directly, so there is more delay. Sometimes it gets better by itself after a few seconds.")} }
                            }
                        }
                        section {
                            div { class: "row",
                                button { class: "btn btn-s btn-danger", onclick: move |_| ask(Ask::Forget(id)), {t!("Remove from the list")} }
                            }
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

    #[test]
    fn only_the_code_comes_out_of_the_whole_message() {
        let code = "juego-abcdefghijklmnopqrstuvwxyz234567";
        assert_eq!(only_code(code), code);
        assert_eq!(only_code(&format!("Come to “Island”.\n\n{code}\n\nSee you.")), code);
        assert_eq!(only_code("juego-short"), "juego-short");
        assert_eq!(only_code("hello"), "hello");
    }
}

/// The mods whoever joins has to install. If there are many, they almost surely come from a
/// modpack, and the list stays folded.
#[component]
fn Needed(mods: Vec<String>, count: usize, version: String, kit: Option<u64>) -> Element {
    if mods.len() <= 8 {
        return rsx! {
            Notice { title: t!("Before joining, install these mods"), text: t!("{mods}. They have to be for version {version}.", mods = mods.join(", ")),
                if let Some(id) = kit { KitButton { whose: Whose::Friend(id) } }
            }
        };
    }
    rsx! {
        Notice { title: t!("Before joining, install the same mods"),
            text: t!("The server has {n}, for Minecraft {version}. If they are from a modpack, install the modpack and you will have them.", n = count.max(mods.len())),
            if let Some(id) = kit { KitButton { whose: Whose::Friend(id) } }
            details {
                summary { class: "link", {t!("See the {n} you need", n = mods.len())} }
                ul { class: "missing",
                    for (i, name) in mods.iter().enumerate() {
                        li { key: "{i}", "{name}" }
                    }
                }
            }
        }
    }
}
