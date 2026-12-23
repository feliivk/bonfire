//! Lo que sale al pulsar el nombre de bonfire: qué versión es y cómo ponerlo al
//! día sin volver a instalarlo.

use crate::app::{SNAP, any_on, turning_off};
use crate::ui::{Dialog, Icon, Link, Wait, attempt, icon, reveal};
use crate::{engine, program, window};
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use motor::update::{self, Fresh, VERSION};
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

const EVERY: Duration = Duration::from_secs(60 * 60);

const LICENCES: &str =
    concat!(include_str!("../assets/licencias.txt"), "\n\n\n", include_str!("../assets/licencias-librerias.txt"));

async fn look() {
    if *LOOK.peek() == Look::Installing {
        return;
    }
    let found = match engine().look_for_update(program()).await {
        Ok(Some(fresh)) => Look::Fresh(fresh),
        Ok(None) => Look::Current,
        // Sin internet, la novedad que ya se conocía sigue valiendo.
        Err(_) if matches!(*LOOK.peek(), Look::Fresh(_)) => return,
        Err(e) => Look::Failed(motor::explain(&e)),
    };
    if *LOOK.peek() != Look::Installing {
        *LOOK.write() = found;
    }
}

/// Mira al abrir y de vez en cuando, sin decir nada si no hay novedades.
pub fn use_updates() {
    use_future(|| async {
        // La ventana ya está abierta: esta versión funciona y la de antes sobra.
        update::tidy(program());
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
    let mut reading = use_signal(|| false);
    if !OPEN() {
        return rsx! {};
    }
    let busy = LOOK() == Look::Installing;
    let off = turning_off(&SNAP.read());
    let close = move |()| {
        if !busy {
            *OPEN.write() = false;
        }
    };
    rsx! {
        Dialog { title: "bonfire {VERSION}", onclose: close,
            div { class: "update", role: "status",
                match LOOK() {
                    Look::Searching => rsx! {
                        p { class: "muted", "Buscando una versión nueva" }
                        Wait {}
                    },
                    Look::Current => rsx! {
                        p { class: "muted", "No hay una versión más nueva." }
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
                                for (i, note) in fresh.notice.notes.clone().into_iter().enumerate() {
                                    li { key: "{i}", "{note}" }
                                }
                            }
                            if !off.is_empty() {
                                p { class: "small muted", "{off}" }
                            }
                        }
                        if cfg!(windows) {
                            // Sin esto, el foco se queda en la lista de novedades.
                            button { r#type: "button", class: "btn btn-main", autofocus: true, onclick: move |_| install(fresh.clone()),
                                if any_on(&SNAP.read()) { "Apagar y actualizar" } else { "Actualizar" }
                            }
                        } else {
                            // En Linux el programa es de un paquete, y se cambia con él.
                            Link { page: update::PAGE.to_string(), class: "btn btn-main", "Descargarla" }
                        }
                    },
                    Look::Installing => rsx! {
                        p { class: "muted", "Poniendo la versión nueva. La ventana se cierra y se vuelve a abrir sola." }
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
                }
                p { class: "small muted",
                    "Software libre (AGPL-3.0). "
                    Link { page: update::CODE.to_string(), class: "link link-whole", "Ver el código" }
                }
                details { ontoggle: move |_| reading.set(true),
                    summary { class: "link", "Licencias de letras, iconos y librerías" }
                    // Son miles de líneas: solo están si alguien las abre.
                    if reading() {
                        pre { {LICENCES} }
                    }
                }
                div { class: "row row-end",
                    button { r#type: "button", class: "btn btn-quiet", onclick: move |_| close(()), "Cerrar" }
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
