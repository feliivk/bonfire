//! Lo que solo hace falta tocar a veces: la orden con la que se enciende y las
//! líneas de `server.properties`.

use crate::settings::Control;
use crate::shop::SearchField;
use crate::ui::{CopyButton, Icon, Setting, check, icon};
use crate::{engine, pick};
use dioxus::prelude::*;
use engine::profile::Input;
use engine::{ServerView, Startup};

/// Un cambio en el arranque: `None` si no se aceptó.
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
                if let Some(path) = pick::file("Elige el programa java", "Java", endings).await {
                    save.call(Startup { java: path.display().to_string(), ..now });
                }
            }
        }
    };
    rsx! {
        div {
            p { class: "small muted settings-lead", "Lo que dejes vacío lo decide bonfire. Los cambios se aplican al volver a encender." }
            Setting { label: "Java", help: "El programa que abre el servidor.", r#for: "arranque-java",
                div { class: "order",
                    Words { id: "arranque-java", value: now.java.clone(), usual: usual.java, onsave: { let now = now.clone(); move |java| save.call(Startup { java, ..now.clone() }) } }
                    button { r#type: "button", class: "btn", onclick: browse, Icon { svg: icon::FOLDER } "Elegir" }
                }
            }
            Setting { wide: true, label: "Opciones de Java", help: "La memoria no va aquí: se cambia en General.", r#for: "arranque-jvm",
                Words { id: "arranque-jvm", tall: true, value: now.jvm.clone(), usual: usual.jvm, onsave: { let now = now.clone(); move |jvm| save.call(Startup { jvm, ..now.clone() }) } }
            }
            Setting { wide: true, label: "Qué se enciende", help: "El archivo .jar, o la clase y sus archivos de opciones.", r#for: "arranque-que",
                Words { id: "arranque-que", value: now.start.clone(), usual: usual.start, onsave: { let now = now.clone(); move |start| save.call(Startup { start, ..now.clone() }) } }
            }
            Setting { wide: true, label: "Argumentos del servidor", help: "Van al final de la orden.", r#for: "arranque-args",
                Words { id: "arranque-args", value: now.args.clone(), usual: "Ninguno", onsave: { let now = now.clone(); move |args| save.call(Startup { args, ..now.clone() }) } }
            }
            section { class: "stack command",
                h3 { "La orden completa" }
                code { class: "code", "{command}" }
                div { class: "row",
                    CopyButton { label: "Copiar", text: move |()| command.clone() }
                    button { r#type: "button", class: "btn btn-quiet", disabled: !own, onclick: move |_| _ = save.call(Startup::default()),
                        Icon { svg: icon::UNDO }
                        "Volver a lo recomendado"
                    }
                }
            }
        }
    }
}

/// Un trozo de la orden. Se guarda al salir del campo; si no sirve, vuelve lo
/// que había.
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

/// Primero los interruptores, que son lo que casi siempre se busca.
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
            p { class: "small muted settings-lead", "Todo lo que hay en server.properties, sin abrir el archivo." }
            if any {
                SearchField { id: "filtrar", label: "Filtrar las propiedades", placeholder: "Filtrar: vuelo, pvp, distancia", value: text }
            } else {
                p { class: "muted", "Aparecen cuando el servidor termina de instalarse." }
            }
            if any && list.is_empty() {
                p { class: "muted settings-lead", "Ninguna coincide con «{text}»." }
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
