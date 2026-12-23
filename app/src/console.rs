//! What the server says, and where to type to it.

use crate::engine;
use crate::ui::{CopyButton, Segments, check};
use dioxus::prelude::*;
use engine::log::{Level, Line};
use i18n::t;
use std::time::Duration;
use tokio::time::sleep;

/// The same ones the engine remembers.
const LINES: usize = 2000;

#[component]
pub fn Console(id: String, on: bool) -> Element {
    let id = use_hook(|| id);
    let mut lines = use_signal(Vec::<Line>::new);
    let mut only_trouble = use_signal(|| false);
    let mut order = use_signal(String::new);
    // What has been typed, and how far up the arrows have gone.
    let mut past = use_signal(Vec::<String>::new);
    let mut at = use_signal(|| 0);
    // What was half typed when going up started.
    let mut half = use_signal(String::new);
    let from = id.clone();
    use_future(move || {
        let id = from.clone();
        async move {
            let mut changes = engine().changes();
            loop {
                let last = lines.peek().last().map_or(0, |l| l.number);
                let fresh = engine().lines(&id, last);
                if !fresh.is_empty() {
                    let mut lines = lines.write();
                    lines.extend(fresh);
                    let extra = lines.len().saturating_sub(LINES);
                    lines.drain(..extra);
                }
                sleep(Duration::from_millis(100)).await;
                if changes.changed().await.is_err() {
                    return;
                }
            }
        }
    });
    let submit = move |e: FormEvent| {
        e.prevent_default();
        let text = order().trim().to_string();
        if !text.is_empty() && check(engine().command(&id, &text)).is_some() {
            past.write().push(text);
            at.set(past.len());
            order.set(String::new());
        }
    };
    let recall = move |e: KeyboardEvent| {
        let next = match e.key() {
            Key::ArrowUp => at().checked_sub(1),
            Key::ArrowDown => Some(at() + 1).filter(|next| *next <= past.len()),
            _ => return,
        };
        e.prevent_default();
        let Some(next) = next else { return };
        if at() == past.len() {
            half.set(order());
        }
        at.set(next);
        let known = past.get(next).map(|text| text.clone());
        order.set(known.unwrap_or_else(&*half));
    };
    let shown = |line: &&Line| !only_trouble() || matches!(line.level, Level::Warn | Level::Error);
    let nothing = !lines.read().iter().any(|l| shown(&l));
    rsx! {
        div { class: "console",
            div { class: "spread",
                Segments {
                    label: t!("Which lines are shown"),
                    options: vec![("all".into(), t!("Everything").into()), ("trouble".into(), t!("Warnings and errors").into())],
                    value: if only_trouble() { "trouble" } else { "all" },
                    onchange: move |id: String| only_trouble.set(id == "trouble"),
                }
                CopyButton {
                    class: "btn-s",
                    label: t!("Copy all"),
                    text: move |()| lines.read().iter().map(|l| format!("[{}] {}", l.time, l.text)).collect::<Vec<_>>().join("\n"),
                }
            }
            // In a box with reversed order, the browser stays at the end while lines arrive and
            // does not move if someone scrolls up to read.
            div { class: "log", tabindex: "0", role: "log", aria_label: t!("Server console"),
                if nothing {
                    p { class: "log-empty",
                        if lines.read().is_empty() { {t!("What the server says shows up here once you turn it on.")} } else { {t!("No warnings or errors.")} }
                    }
                } else {
                    div {
                        for line in lines.read().iter().filter(shown) {
                            // With one paragraph per line, copying several would give blank lines.
                            div {
                                key: "{line.number}",
                                "data-time": "{line.time}",
                                "data-level": match line.level { Level::Info => "info", Level::Warn => "warn", Level::Error => "error", Level::Typed => "typed" },
                                span { if line.level == Level::Typed { "> " } "{line.text}" }
                            }
                        }
                    }
                }
            }
            form { class: "order", onsubmit: submit,
                input {
                    class: "input",
                    aria_label: t!("Command for the server"),
                    placeholder: if on { t!("Type a command, such as “time set day”") } else { t!("Turn it on to write to it") },
                    autocomplete: "off",
                    spellcheck: "false",
                    disabled: !on,
                    value: "{order}",
                    oninput: move |e| order.set(e.value()),
                    onkeydown: recall,
                }
                button { class: "btn", r#type: "submit", disabled: !on, {t!("Send")} }
            }
        }
    }
}
