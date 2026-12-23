//! La lista blanca de Minecraft: quién se quedó fuera y quién está dentro.

use crate::engine;
use crate::ui::{Icon, Notice, Setting, Wait, check, go, icon};
use dioxus::prelude::*;
use engine::{Player, Who};
use std::time::Duration;
use tokio::time::sleep;

/// Cada cuánto se vuelve a leer: también se cambia desde dentro del juego.
const EVERY: Duration = Duration::from_secs(1);

/// Alguien llegó a la puerta y la lista no lo dejó pasar.
#[component]
pub fn Refused(id: String, player: Player) -> Element {
    let busy = use_signal(|| false);
    let name = player.name;
    let (title, text) = match player.who {
        Who::Owner => ("No pudiste entrar".into(), format!("Tu jugador, {name}, no está en la lista blanca.")),
        Who::Friend(friend) if friend != name => {
            (format!("{friend} no pudo entrar"), format!("Juega como {name}, que no está en la lista blanca."))
        }
        _ => (format!("{name} no pudo entrar"), "No está en la lista blanca.".to_string()),
    };
    let (server, wanted) = (id.clone(), name.clone());
    rsx! {
        Notice { title, text,
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-s btn-quiet", disabled: busy(), onclick: move |_| _ = check(engine().turn_away(&id, &name)), "Ahora no" }
                button {
                    r#type: "button",
                    class: "btn btn-s",
                    aria_busy: busy(),
                    onclick: move |_| {
                        let (id, name) = (server.clone(), wanted.clone());
                        go(busy, async move { engine().admit(&id, &name, true).await }, |()| ());
                    },
                    if busy() { "Añadiendo" Wait {} } else { "Dejar entrar" }
                }
            }
        }
    }
}

/// Los nombres de la lista, para quitar o añadir.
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
        "Con su nombre de Minecraft. Quien se quede fuera también aparece arriba, para darle permiso."
    } else {
        "Para cambiarla, enciende el servidor: es Minecraft quien busca cada cuenta."
    };
    rsx! {
        Setting { label: "Quién está en la lista", help, wide: true, r#for: "lista",
            div { class: "stack-s",
                if names().is_empty() {
                    p { class: "small muted", "Todavía nadie." }
                } else {
                    ul { class: "names",
                        for name in names() {
                            li { key: "{name}",
                                span { "{name}" }
                                if on {
                                    button {
                                        r#type: "button",
                                        class: "btn btn-quiet btn-s btn-icon",
                                        aria_label: "Quitar a {name} de la lista",
                                        title: "Quitar",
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
                        id: "lista",
                        class: "input",
                        maxlength: "32",
                        autocomplete: "off",
                        spellcheck: "false",
                        placeholder: "Nombre en Minecraft",
                        disabled: !on,
                        value: "{wanted}",
                        oninput: move |e| wanted.set(e.value()),
                    }
                    button { r#type: "submit", class: "btn", disabled: !on, aria_busy: busy(), "Añadir" }
                }
            }
        }
    }
}
