//! Lo que dice el servidor, y dónde escribirle.

use crate::engine;
use crate::ui::{CopyButton, Segments, check};
use dioxus::prelude::*;
use engine::log::{Level, Line};
use std::time::Duration;
use tokio::time::sleep;

/// Las mismas que recuerda el motor.
const LINES: usize = 2000;

#[component]
pub fn Console(id: String, on: bool) -> Element {
    let id = use_hook(|| id);
    let mut lines = use_signal(Vec::<Line>::new);
    let mut only_trouble = use_signal(|| false);
    let mut order = use_signal(String::new);
    // Lo ya escrito, y por dónde se va al subir con las flechas.
    let mut past = use_signal(Vec::<String>::new);
    let mut at = use_signal(|| 0);
    // Lo que estaba a medio escribir al empezar a subir.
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
                    label: "Qué líneas se ven",
                    options: vec![("todo".into(), "Todo".into()), ("fallos".into(), "Avisos y errores".into())],
                    value: if only_trouble() { "fallos" } else { "todo" },
                    onchange: move |id: String| only_trouble.set(id == "fallos"),
                }
                CopyButton {
                    class: "btn-s",
                    label: "Copiar todo",
                    text: move |()| lines.read().iter().map(|l| format!("[{}] {}", l.time, l.text)).collect::<Vec<_>>().join("\n"),
                }
            }
            // En una caja con el orden al revés, el navegador se queda al final
            // mientras llegan líneas y no se mueve si se sube a leer.
            div { class: "log", tabindex: "0", role: "log", aria_label: "Consola del servidor",
                if nothing {
                    p { class: "log-empty",
                        if lines.read().is_empty() { "Aquí verás lo que dice el servidor cuando lo enciendas." } else { "Ningún aviso ni error." }
                    }
                } else {
                    div {
                        for line in lines.read().iter().filter(shown) {
                            // Con un párrafo por renglón, al copiar varios saldrían líneas en blanco.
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
                    aria_label: "Orden para el servidor",
                    placeholder: if on { "Escribe una orden, como «time set day»" } else { "Enciéndelo para escribirle" },
                    autocomplete: "off",
                    spellcheck: "false",
                    disabled: !on,
                    value: "{order}",
                    oninput: move |e| order.set(e.value()),
                    onkeydown: recall,
                }
                button { class: "btn", r#type: "submit", disabled: !on, "Enviar" }
            }
        }
    }
}
