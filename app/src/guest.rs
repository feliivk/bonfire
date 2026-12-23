//! El otro lado: entrar en el servidor de un amigo.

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

/// El servidor en el que se acaba de entrar por primera vez.
static NEW: GlobalSignal<Option<u64>> = Signal::global(|| None);

/// Solo el código, si lo que se pegó es el mensaje entero.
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
            error.set(Some("Pega aquí el código que te mandó tu amigo.".into()));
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
    rsx! {
        Camp { flame: Flame::Brasa, light: Light::Out }
        div { class: "page",
            form {
                class: "join",
                novalidate: true,
                onsubmit: move |e| {
                    e.prevent_default();
                    enter();
                },
                h1 { "Entrar con un código" }
                div { class: "field",
                    label { class: "hidden-text", r#for: "codigo", "El código de tu amigo" }
                    div { class: "order",
                        input {
                            id: "codigo",
                            class: "input mono",
                            autocomplete: "off",
                            spellcheck: "false",
                            placeholder: "Pega aquí el código",
                            aria_invalid: error().is_some(),
                            aria_describedby: "codigo-ayuda",
                            value: "{code}",
                            oninput: move |e| write(e.value()),
                        }
                        button { r#type: "button", class: "btn", onclick: move |_| if let Some(text) = paste() { write(text) }, "Pegar" }
                    }
                    p { id: "codigo-ayuda", class: "help", "data-error": "", role: "alert", {error().unwrap_or_default()} }
                }
                button { class: "btn btn-main", r#type: "submit", "Entrar" }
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
        // Al llegar la primera vez es cuando el código queda unido a este PC.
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
                        if busy() { "Pidiendo" Wait {} } else { Icon { svg: icon::POWER } span { "Encender" } }
                    }
                } else if matches!(view.phase, GuestPhase::Away(_)) {
                    button { class: "btn", onclick: move |_| _ = check(engine().retry_guest(id)),
                        Icon { svg: icon::RELOAD }
                        span { "Reintentar" }
                    }
                }
                MoreButton { target: Target::Guest(id), name: view.name.clone() }
            }
        }
        div { class: "page",
            match &view.phase {
                GuestPhase::Ended(why) => rsx! {
                    Notice { bad: true, title: "Ya no puedes entrar", text: "{why}",
                        button { class: "btn btn-s", onclick: move |_| ask(Ask::Forget(id)), "Quitar de la lista" }
                    }
                },
                GuestPhase::Away(_) => rsx! {
                    Notice {
                        title: "No se llega al PC de tu amigo",
                        text: "Puede que lo tenga apagado o con bonfire cerrado. Se vuelve a intentar solo cada poco.",
                    }
                },
                _ if host == Some(HostState::Off) && news.as_ref().is_some_and(|n| !n.can_start) => rsx! {
                    Notice { text: "El servidor está apagado. Pídele a tu amigo que lo encienda, o que te deje encenderlo a ti." }
                },
                _ => rsx! {},
            }
            if fresh() {
                Notice { text: "El código ya quedó unido a este PC: no le sirve a nadie más.",
                    button { class: "btn btn-s", onclick: move |_| fresh.set(false), "Entendido" }
                }
            }
            if online && view.sides.iter().any(|s| s.blocked && !s.web) {
                Notice { title: "No vas a oír el chat de voz", text: "Otro servidor o programa de este PC usa el puerto que necesita. En cuanto lo cierres, vuelve solo." }
            }
            if let Some(pack) = pack {
                Notice { title: "Antes de entrar, instala el modpack", text: "{words::pack(&pack.title, &pack.version)}, para Minecraft {view.version}.",
                    if let Some(page) = pack.page() {
                        Link { class: "btn btn-s", page, Icon { svg: icon::LINK } "Ver su página" }
                    }
                }
            } else if !mods.is_empty() {
                Needed { mods, count, version: view.version.clone(), kit }
            }
            if !ended {
                div { class: "columns",
                    div { class: "stack",
                        h2 { "Para entrar" }
                        if let Some(address) = view.address.clone() {
                            p { class: "address", "{address}" }
                            div { class: "row",
                                CopyButton { class: if host.is_none() && online { "btn-main" } else { "" }, label: "Copiar dirección", text: move |()| address.clone() }
                            }
                            ol { class: "steps",
                                for step in steps {
                                    li { key: "{step}", span { {step.replace("{version}", &view.version)} } }
                                }
                            }
                            p { class: "small muted", "Deja bonfire abierto mientras juegas: es el que te conecta." }
                        } else {
                            p { class: "muted", "La dirección aparecerá aquí cuando se complete la conexión." }
                        }
                    }
                    aside { class: "aside",
                        section {
                            h2 { "Tu conexión" }
                            dl { class: "facts",
                                dt { "Retraso" }
                                dd { {view.link.map_or("Sin conexión".into(), |l| format!("{} ms", l.rtt.as_millis()))} }
                                if let Some(link) = view.link {
                                    dt { "Camino" }
                                    dd { if link.direct { "Directo a su PC" } else { "Con un intermediario" } }
                                }
                                dt { "Versión" }
                                dd { "{view.version}" }
                                if online {
                                    Sides { sides: view.sides.clone(), working: "Te llega" }
                                }
                            }
                            if view.link.is_some_and(|l| !l.direct) {
                                p { class: "small muted", "No se pudo ir directo de un PC al otro, así que se nota más retraso. A veces mejora solo a los pocos segundos." }
                            }
                        }
                        section {
                            div { class: "row",
                                button { class: "btn btn-s btn-danger", onclick: move |_| ask(Ask::Forget(id)), "Quitar de la lista" }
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
    fn del_mensaje_entero_sale_solo_el_codigo() {
        let code = "juego-abcdefghijklmnopqrstuvwxyz234567";
        assert_eq!(only_code(code), code);
        assert_eq!(only_code(&format!("Te invito a «Isla».\n\n{code}\n\nNos vemos.")), code);
        assert_eq!(only_code("juego-corto"), "juego-corto");
        assert_eq!(only_code("hola"), "hola");
    }
}

/// Los mods que tiene que poner quien entra. Si son muchos, casi seguro que
/// vienen de un modpack, y la lista se queda plegada.
#[component]
fn Needed(mods: Vec<String>, count: usize, version: String, kit: Option<u64>) -> Element {
    if mods.len() <= 8 {
        return rsx! {
            Notice { title: "Antes de entrar, instala estos mods", text: "{mods.join(\", \")}. Tienen que ser para la versión {version}.",
                if let Some(id) = kit { KitButton { whose: Whose::Friend(id) } }
            }
        };
    }
    rsx! {
        Notice { title: "Antes de entrar, instala los mismos mods",
            text: "El servidor lleva {count.max(mods.len())}, para Minecraft {version}. Si son de un modpack, instala el modpack y ya los tendrás.",
            if let Some(id) = kit { KitButton { whose: Whose::Friend(id) } }
            details {
                summary { class: "link", "Ver los {mods.len()} que te hacen falta" }
                ul { class: "missing",
                    for (i, name) in mods.iter().enumerate() {
                        li { key: "{i}", "{name}" }
                    }
                }
            }
        }
    }
}
