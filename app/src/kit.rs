//! Los mods de un servidor, listos para el launcher de quien juega.

use crate::ui::{Dialog, Icon, Wait, go, icon, reveal};
use crate::{engine, words};
use dioxus::prelude::*;
use engine::{KitFile, Whose};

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
            if busy() { "Preparando" Wait {} } else { Icon { svg: icon::PACKAGE } "Preparar para mi launcher" }
        }
        if let Some(file) = ready() {
            Ready { file, own, onclose: move |()| ready.set(None) }
        }
    }
}

#[component]
fn Ready(file: KitFile, own: bool, onclose: EventHandler<()>) -> Element {
    let what = match &file.mods[..] {
        [one] => format!("un mod, {one},"),
        all => format!("{} mods", all.len()),
    };
    // Puede que alguno solo haga falta en el servidor: aquí no se sabe.
    let lacking = match (file.missing, own) {
        (1, true) => "Uno no está en Modrinth. Si hace falta para jugar, cópialo de la carpeta de mods del servidor.".to_string(),
        (n, true) => {
            format!("{n} no están en Modrinth. Los que hagan falta para jugar, cópialos de la carpeta de mods del servidor.")
        }
        (1, false) => "Uno no está en Modrinth. Pregunta a quien lleva el servidor si te hace falta.".to_string(),
        (n, false) => format!("{n} no están en Modrinth. Pregunta a quien lleva el servidor cuáles te hacen falta."),
    };
    let list = |names: &[String], more: usize| {
        rsx! {
            ul { class: "missing",
                for (i, name) in names.iter().enumerate() {
                    li { key: "{i}", "{name}" }
                }
                if more > 0 { li { "y {more} más" } }
            }
        }
    };
    let names = list(&file.others, file.missing.saturating_sub(file.others.len()));
    let busy = use_signal(|| false);
    let path = file.path.clone();
    let known = file.launchers.first().cloned();
    rsx! {
        Dialog { title: "Listo para tu launcher", onclose,
            p { class: "muted", "«{words::file(&file.path)}» lleva {what} y el servidor ya puesto en Multijugador." }
            if file.mods.len() > 1 {
                details {
                    summary { class: "link", "Ver los que lleva" }
                    {list(&file.mods, 0)}
                }
            }
            ol { class: "steps",
                if let Some(known) = &known {
                    li { "Ábrelo en {known} y acepta la instancia nueva." }
                    li { "Cuando termine de descargarla, vuelve aquí y pulsa Jugar." }
                } else {
                    li { "Abre tu launcher: Prism, MultiMC, ATLauncher o la app de Modrinth." }
                    li { "Importa el archivo. En algunos basta con arrastrarlo a la ventana." }
                    li { "Juega con la instancia nueva." }
                }
            }
            if file.missing > 0 {
                p { class: "muted", "{lacking}" }
                if file.missing <= 6 {
                    {names}
                } else {
                    details {
                        summary { class: "link", "Ver cuáles" }
                        {names}
                    }
                }
            }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", onclick: move |_| onclose.call(()), "Cerrar" }
                button {
                    r#type: "button",
                    class: if known.is_some() { "btn" } else { "btn btn-main" },
                    onclick: move |_| reveal(&path),
                    Icon { svg: icon::FOLDER }
                    "Ver el archivo"
                }
                for (i, name) in file.launchers.iter().cloned().enumerate() {
                    button {
                        key: "{name}",
                        r#type: "button",
                        class: if i == 0 { "btn btn-main" } else { "btn" },
                        aria_busy: busy(),
                        onclick: {
                            let file = file.clone();
                            move |_| {
                                let (file, name) = (file.clone(), name.clone());
                                go(busy, async move { engine().install_kit(&file, &name).await }, |()| ());
                            }
                        },
                        "Abrir en {name}"
                    }
                }
            }
        }
    }
}
