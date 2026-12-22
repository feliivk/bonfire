//! Los ajustes del programa, que no son de ningún servidor. Se guardan al
//! tocarlos.

use crate::about;
use crate::app::{Page, open};
use crate::home::Scene;
use crate::ui::{Icon, Segments, Setting, Switch, Wait, check, icon, reveal};
use crate::{engine, program, window, words};
use dioxus::prelude::*;
use motor::prefs::{OnClose, Prefs as Values};
use motor::update::VERSION;

pub static PREFS: GlobalSignal<Values> = Signal::global(|| engine().prefs());

/// `false` si no se pudo guardar; entonces todo queda como estaba.
pub fn change(edit: impl FnOnce(&mut Values)) -> bool {
    let done = check(engine().set_prefs(edit)).is_some();
    *PREFS.write() = engine().prefs();
    done
}

const CLOSING: [(OnClose, &str, &str); 3] =
    [(OnClose::Ask, "preguntar", "Preguntar"), (OnClose::Hide, "esconder", "Esconder"), (OnClose::Leave, "apagar", "Apagar")];
/// A dónde va al minimizarla. La primera es la de siempre en Windows.
const PLACES: [(&str, &str); 2] = [("barra", "Barra de tareas"), ("reloj", "Junto al reloj")];
const SIZES: [u16; 4] = [90, 100, 125, 150];

/// El que lleva a los ajustes, arriba a la derecha.
#[component]
pub fn Gear() -> Element {
    rsx! {
        button { r#type: "button", class: "btn btn-icon", aria_label: "Ajustes", title: "Ajustes", onclick: move |_| open(Page::Prefs),
            Icon { svg: icon::GEAR }
        }
    }
}

#[component]
pub fn Prefs() -> Element {
    let now = PREFS();
    let mut with_pc = use_signal(|| engine().opens_with_pc());
    let closing = CLOSING.iter().find(|c| c.0 == now.on_close).map_or("", |c| c.1);
    rsx! {
        Scene {
            div { class: "camp-name", h1 { "Ajustes" } }
            // En el sitio del engranaje: el mismo gesto entra y sale.
            button { r#type: "button", class: "btn btn-icon", aria_label: "Cerrar los ajustes", title: "Cerrar", onclick: move |_| open(Page::Home),
                Icon { svg: icon::CLOSE }
            }
        }
        div { class: "page",
            div { class: "narrow",
                section {
                    h2 { "La ventana" }
                    Setting {
                        label: "Al cerrarla",
                        help: "Con un servidor encendido. Escondida, todo sigue en marcha y vuelve con su icono, junto al reloj.",
                        Segments {
                            label: "Al cerrar la ventana",
                            options: CLOSING.iter().map(|(_, id, name)| (id.to_string(), name.to_string())).collect::<Vec<_>>(),
                            value: closing,
                            onchange: move |id: String| {
                                if let Some(new) = CLOSING.iter().find(|c| c.1 == id) {
                                    change(|p| p.on_close = new.0);
                                }
                            },
                        }
                    }
                    if cfg!(windows) {
                        Setting {
                            label: "Al minimizarla",
                            help: "Junto al reloj no ocupa sitio en la barra. Vuelve con un clic en su icono.",
                            Segments {
                                label: "Al minimizar la ventana",
                                options: PLACES.iter().map(|(id, name)| (id.to_string(), name.to_string())).collect::<Vec<_>>(),
                                value: PLACES[usize::from(now.minimize_to_tray)].0,
                                onchange: move |id: String| _ = change(|p| p.minimize_to_tray = id == PLACES[1].0),
                            }
                        }
                    }
                    if let Some(on) = with_pc() {
                        Switch {
                            label: "Abrir al encender el PC",
                            help: "Queda escondida junto al reloj, y los horarios de tus servidores se cumplen sin que la abras.",
                            on,
                            onchange: move |on| {
                                check(engine().open_with_pc(on, program()));
                                with_pc.set(engine().opens_with_pc());
                            },
                        }
                    }
                    Setting { label: "Tamaño", help: "De las letras, los botones y el dibujo.",
                        Segments {
                            label: "Tamaño",
                            options: SIZES.iter().map(|n| (n.to_string(), format!("{n} %"))).collect::<Vec<_>>(),
                            value: now.zoom.to_string(),
                            onchange: move |n: String| {
                                let Ok(zoom) = n.parse() else { return };
                                if change(|p| p.zoom = zoom) {
                                    window::zoom(zoom);
                                }
                            },
                        }
                    }
                    Switch {
                        label: "Dibujos en movimiento",
                        help: "El fuego, la nieve y los pétalos. Quietos gastan un poco menos de batería.",
                        on: now.fire_moves,
                        onchange: move |on| _ = change(|p| p.fire_moves = on),
                    }
                }
                section {
                    h2 { "En este PC" }
                    if cfg!(windows) {
                        Switch {
                            label: "Que no se duerma",
                            help: "Mientras haya un servidor encendido. La pantalla se apaga igual, y puedes dormirlo tú cuando quieras.",
                            on: now.stay_awake,
                            onchange: move |on| _ = change(|p| p.stay_awake = on),
                        }
                    }
                    Setting { label: "Tu carpeta", help: "Los servidores, sus copias y estos ajustes.", code: engine().folder().display().to_string(),
                        button { r#type: "button", class: "btn", onclick: move |_| reveal(engine().folder()),
                            Icon { svg: icon::FOLDER }
                            "Abrir la carpeta"
                        }
                    }
                    Usage {}
                }
                section {
                    h2 { "Esta versión" }
                    Setting { label: "Versión {VERSION}", help: "Actualizar no toca tus servidores.",
                        button { r#type: "button", class: "btn", onclick: move |_| about::show(), "Buscar una nueva" }
                    }
                }
            }
        }
    }
}

/// Lo que ocupa cada cosa. Con mundos grandes tarda un momento en saberse.
#[component]
fn Usage() -> Element {
    let space = use_resource(|| engine().space());
    let told = |bytes: u64| if bytes == 0 { "nada".into() } else { words::size(bytes) };
    rsx! {
        Setting { label: "Lo que ocupa", help: "Si las copias pesan mucho, guarda menos desde la pestaña Copias de cada servidor.",
            match &*space.read() {
                None => rsx! { Wait {} },
                Some(Err(_)) => rsx! { span { class: "muted", "No se pudo calcular" } },
                Some(Ok(space)) => rsx! {
                    dl { class: "facts",
                        dt { "Servidores" }
                        dd { {told(space.servers)} }
                        dt { "Copias" }
                        dd { {told(space.backups)} }
                        dt { "Java y descargas" }
                        dd { {told(space.rest)} }
                        if let Some(free) = space.free {
                            dt { "Libre en el disco" }
                            dd { {told(free)} }
                        }
                    }
                },
            }
        }
    }
}
