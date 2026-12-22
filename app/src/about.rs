//! Lo que sale al pulsar el nombre de bonfire: qué versión es y cómo ponerlo al
//! día sin volver a instalarlo.

use crate::app::{SNAP, turning_off};
use crate::shop::{forget_key, has_key};
use crate::ui::{Dialog, Icon, Wait, attempt, icon, reveal};
use crate::{engine, program, window};
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use motor::update::{Fresh, NEWS, VERSION};
use std::time::Duration;
use tokio::time::sleep;

#[derive(Clone, PartialEq)]
enum Look {
    Searching,
    Current,
    Fresh(Fresh),
    Failed(String),
    /// Cambiando el programa. Al terminar se cierra y se abre el nuevo.
    Installing,
}

static LOOK: GlobalSignal<Look> = Signal::global(|| Look::Searching);
static OPEN: GlobalSignal<bool> = Signal::global(|| false);

const EVERY: Duration = Duration::from_secs(15 * 60);

async fn look() {
    if *LOOK.peek() == Look::Installing {
        return;
    }
    let found = match engine().look_for_update(program()).await {
        Ok(Some(fresh)) => Look::Fresh(fresh),
        Ok(None) => Look::Current,
        // Sin internet, la novedad que ya se conocía sigue valiendo.
        Err(_) if matches!(*LOOK.peek(), Look::Fresh(_)) => return,
        Err(e) => Look::Failed(format!("{e:#}")),
    };
    if *LOOK.peek() != Look::Installing {
        *LOOK.write() = found;
    }
}

/// Mira al abrir y de vez en cuando, sin decir nada si no hay novedades.
pub fn use_updates() {
    use_future(|| async {
        loop {
            look().await;
            sleep(EVERY).await;
        }
    });
}

fn install(fresh: Fresh) {
    *LOOK.write() = Look::Installing;
    spawn_forever(async move {
        let back = Look::Fresh(fresh.clone());
        let work = async move { engine().install_update(&fresh, program(), &|_, _| {}).await };
        match attempt(work).await {
            Some(()) => window::leave(Some(program())).await,
            // Puede que la publicaran a medias: se mira otra vez cómo está.
            None => {
                *LOOK.write() = back;
                look().await;
            }
        }
    });
}

/// Solo aparece cuando hay una versión nueva esperando.
#[component]
pub fn UpdateButton() -> Element {
    let Look::Fresh(fresh) = LOOK() else { return rsx! {} };
    rsx! {
        button { class: "btn btn-main", onclick: move |_| show(),
            Icon { svg: icon::DOWNLOAD }
            span { "Actualizar a la {fresh.notice.version}" }
        }
    }
}

#[component]
pub fn About() -> Element {
    let forgetting = use_signal(|| false);
    if !OPEN() {
        return rsx! {};
    }
    let busy = LOOK() == Look::Installing;
    let place = if NEWS.is_some() { "" } else { " en la carpeta del programa" };
    let off = turning_off(&SNAP.read());
    rsx! {
        Dialog { title: "bonfire {VERSION}", onclose: move |_| if !busy { *OPEN.write() = false },
            div { class: "update", role: "status",
                match LOOK() {
                    Look::Searching => rsx! {
                        p { class: "muted", "Buscando una versión nueva" }
                        Wait {}
                    },
                    Look::Current => rsx! {
                        p { class: "muted", "No hay una versión más nueva{place}." }
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| again(), "Buscar otra vez" }
                    },
                    Look::Failed(why) => rsx! {
                        p { class: "muted", "{why}" }
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| again(), "Reintentar" }
                    },
                    Look::Fresh(fresh) => rsx! {
                        div { class: "stack-s",
                            h3 { "Ya está la versión {fresh.notice.version}" }
                            ul { class: "news",
                                for note in fresh.notice.notes.clone() {
                                    li { key: "{note}", "{note}" }
                                }
                            }
                            if !off.is_empty() {
                                p { class: "small muted", "{off}" }
                            }
                        }
                        button { r#type: "button", class: "btn btn-main", onclick: move |_| install(fresh.clone()),
                            if off.is_empty() { "Actualizar" } else { "Apagar y actualizar" }
                        }
                    },
                    Look::Installing => rsx! {
                        p { class: "muted", "Poniendo la versión nueva. bonfire se cierra y se vuelve a abrir solo." }
                        Wait {}
                    },
                }
            }
            if !busy {
                p { class: "small muted", "Tus servidores, sus copias y tus ajustes están en una sola carpeta de este PC. Actualizar no los toca." }
                div { class: "row",
                    button { r#type: "button", class: "btn btn-s", onclick: move |_| reveal(engine().folder()),
                        Icon { svg: icon::FOLDER }
                        "Abrir la carpeta"
                    }
                    if has_key() {
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| forget_key(forgetting),
                            Icon { svg: icon::KEY }
                            "Borrar mi clave de CurseForge"
                        }
                    }
                }
                details {
                    summary { class: "link", "Licencias de letras e iconos" }
                    pre { {include_str!("../assets/licencias.txt")} }
                }
            }
        }
    }
}

/// Abre la ventana y vuelve a mirar.
pub fn show() {
    *OPEN.write() = true;
    again();
}

fn again() {
    // Con una novedad a la vista se mira sin quitarla.
    if matches!(*LOOK.peek(), Look::Current | Look::Failed(_)) {
        *LOOK.write() = Look::Searching;
    }
    spawn_forever(look());
}
