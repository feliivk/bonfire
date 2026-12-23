//! What only needs touching now and then: the command it is turned on with and the lines of
//! `server.properties`.

use crate::settings::Control;
use crate::shop::SearchField;
use crate::ui::{CopyButton, Icon, Setting, check, icon};
use crate::{engine, pick};
use dioxus::prelude::*;
use engine::profile::Input;
use engine::{ServerView, Startup};
use i18n::t;

/// A change to the startup: `None` if it was not accepted.
type Save = Callback<Startup, bool>;

#[component]
pub fn Launch(view: ServerView) -> Element {
    let id = use_hook(|| Signal::new(view.id.clone()));
    let Ok(now) = engine().startup(&view.id) else { return rsx! {} };
    let usual = engine().usual_startup(&view.id).unwrap_or_default();
    let command = engine().command_line(&view.id).unwrap_or_default();
    let save: Save = use_callback(move |new: Startup| check(engine().set_startup(&id.peek(), &new)).is_some());
    let own = now != Startup::default();
    let browse = {
        let now = now.clone();
        move |_| {
            let now = now.clone();
            async move {
                let endings: &[&str] = if cfg!(windows) { &["exe"] } else { &[] };
                if let Some(path) = pick::file(t!("Choose the java program"), "Java", endings).await {
                    save.call(Startup { java: path.display().to_string(), ..now });
                }
            }
        }
    };
    rsx! {
        div {
            p { class: "small muted settings-lead", {t!("What you leave empty is decided by bonfire. Changes apply the next time it turns on.")} }
            Setting { label: "Java", help: t!("The program that opens the server."), r#for: "startup-java",
                div { class: "order",
                    Words { id: "startup-java", value: now.java.clone(), usual: usual.java, onsave: { let now = now.clone(); move |java| save.call(Startup { java, ..now.clone() }) } }
                    button { r#type: "button", class: "btn", onclick: browse, Icon { svg: icon::FOLDER } {t!("Choose")} }
                }
            }
            Setting { wide: true, label: t!("Java options"), help: t!("Memory doesn't go here: it's changed in General."), r#for: "startup-jvm",
                Words { id: "startup-jvm", tall: true, value: now.jvm.clone(), usual: usual.jvm, onsave: { let now = now.clone(); move |jvm| save.call(Startup { jvm, ..now.clone() }) } }
            }
            Setting { wide: true, label: t!("What is turned on"), help: t!("The .jar file, or the class and its option files."), r#for: "startup-what",
                Words { id: "startup-what", value: now.start.clone(), usual: usual.start, onsave: { let now = now.clone(); move |start| save.call(Startup { start, ..now.clone() }) } }
            }
            Setting { wide: true, label: t!("Server arguments"), help: t!("They go at the end of the command."), r#for: "startup-args",
                Words { id: "startup-args", value: now.args.clone(), usual: t!("None"), onsave: { let now = now.clone(); move |args| save.call(Startup { args, ..now.clone() }) } }
            }
            section { class: "stack command",
                h3 { {t!("The whole command")} }
                code { class: "code", "{command}" }
                div { class: "row",
                    CopyButton { label: t!("Copy"), text: move |()| command.clone() }
                    button { r#type: "button", class: "btn btn-quiet", disabled: !own, onclick: move |_| _ = save.call(Startup::default()),
                        Icon { svg: icon::UNDO }
                        {t!("Go back to the recommended")}
                    }
                }
            }
        }
    }
}

/// A piece of the command. Saved on leaving the field; if it is no good, the previous value comes
/// back.
#[component]
fn Words(
    id: String,
    value: ReadSignal<String>,
    usual: String,
    #[props(default)] tall: bool,
    onsave: Callback<String, bool>,
) -> Element {
    let mut draft = use_signal(|| value.cloned());
    use_effect(move || draft.set(value()));
    let mut leave = move || {
        let text = draft().trim().to_string();
        if text != value() && !onsave.call(text) {
            draft.set(value());
        }
    };
    rsx! {
        if tall {
            textarea {
                id: "{id}",
                class: "input mono",
                rows: "4",
                autocomplete: "off",
                spellcheck: "false",
                placeholder: "{usual}",
                value: "{draft}",
                oninput: move |e| draft.set(e.value()),
                onchange: move |_| leave(),
            }
        } else {
            input {
                id: "{id}",
                class: "input mono",
                autocomplete: "off",
                spellcheck: "false",
                placeholder: "{usual}",
                value: "{draft}",
                oninput: move |e| draft.set(e.value()),
                onchange: move |_| leave(),
            }
        }
    }
}

/// Switches first, which are what people are almost always after.
fn rank(input: &Input) -> usize {
    match input {
        Input::Toggle => 0,
        Input::Choice { .. } => 1,
        Input::Number { .. } => 2,
        Input::Text { .. } => 3,
    }
}

#[component]
pub fn Properties(view: ServerView) -> Element {
    let id = use_hook(|| Signal::new(view.id.clone()));
    let text = use_signal(String::new);
    let wanted = text().trim().to_lowercase();
    let mut list = engine().properties(&view.id).unwrap_or_default();
    let any = !list.is_empty();
    list.retain(|p| {
        [Some(p.key.as_str()), p.label.as_deref(), Some(p.help.as_str())]
            .iter()
            .flatten()
            .any(|t| t.to_lowercase().contains(&wanted))
    });
    list.sort_by_key(|p| rank(&p.input));
    rsx! {
        div {
            p { class: "small muted settings-lead", {t!("Everything in server.properties, without opening the file.")} }
            if any {
                SearchField { id: "filter", label: t!("Filter the properties"), placeholder: t!("Filter: flight, pvp, distance"), value: text }
            } else {
                p { class: "muted", {t!("They show up when the server finishes installing.")} }
            }
            if any && list.is_empty() {
                p { class: "muted settings-lead", {t!("No properties match “{text}”.")} }
            }
            for one in list {
                Control {
                    key: "{one.key}",
                    label: one.label.clone().unwrap_or_else(|| one.key.clone()),
                    code: if one.label.is_some() { one.key.clone() } else { String::new() },
                    help: one.help.clone(),
                    input: one.input.clone(),
                    value: one.value.clone(),
                    secret: one.secret,
                    onchange: { let key = one.key.clone(); move |value| _ = check(engine().set_property(&id.peek(), &key, value)) },
                }
            }
        }
    }
}
