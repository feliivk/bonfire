//! El otro lado: entrar en el servidor de un amigo.

use crate::app::{Page, SNAP, open};
use crate::camp::{Camp, Light};
use crate::ui::{Confirm, CopyButton, Icon, Notice, Wait, check, go, icon};
use crate::{engine, words};
use dioxus::prelude::*;
use motor::art::Flame;
use motor::{GuestPhase, HostState};

#[component]
pub fn Join() -> Element {
    let mut code = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if code().trim().is_empty() {
            error.set(Some("Pega aquí el código que te mandó tu amigo.".into()));
            return;
        }
        match engine().join(&code()) {
            Ok(id) => open(Page::Guest(id)),
            Err(e) => error.set(Some(format!("{e:#}"))),
        }
    };
    rsx! {
        Camp { flame: Flame::Brasa, light: Light::Out }
        div { class: "page",
            form { class: "columns", onsubmit: submit, novalidate: true,
                div { class: "stack",
                    h1 { "Entrar con un código" }
                    div { class: "field",
                        label { r#for: "codigo", "El mensaje o el código que te mandó tu amigo" }
                        textarea {
                            id: "codigo",
                            class: "input mono",
                            rows: "5",
                            autocomplete: "off",
                            spellcheck: "false",
                            placeholder: "juego-…",
                            aria_invalid: error().is_some(),
                            aria_describedby: "codigo-ayuda",
                            value: "{code}",
                            oninput: move |e| {
                                error.set(None);
                                code.set(e.value());
                            },
                        }
                        p { id: "codigo-ayuda", class: "help", "data-error": if error().is_some() { "" }, role: "status",
                            {error().unwrap_or("Queda unido a este PC la primera vez que lo uses.".into())}
                        }
                    }
                    div { class: "row",
                        button { class: "btn btn-main", r#type: "submit", "Entrar" }
                    }
                }
            }
        }
    }
}

#[component]
pub fn GuestPage(id: u64) -> Element {
    let view = use_memo(move || SNAP.read().guests.iter().find(|g| g.id == id).cloned());
    let busy = use_signal(|| false);
    let mut leaving = use_signal(|| false);
    let going = use_signal(|| false);
    let Some(view) = view() else { return rsx! {} };

    let (tone, state) = words::guest(&view, false);
    let online = view.phase == GuestPhase::Online;
    let ended = matches!(view.phase, GuestPhase::Ended(_));
    let news = view.news.clone().filter(|_| online);
    let host = news.as_ref().map(|n| n.state);
    let steps = engine().game(&view.game).map(|g| g.join_steps.clone()).unwrap_or_default();
    let mods = news.as_ref().map(|n| n.mods.clone()).unwrap_or_default();
    let ask = move |_| go(busy, async move { engine().ask_to_start(id).await }, |()| ());
    rsx! {
        Camp {
            flame: view.flame,
            light: match host {
                Some(HostState::On) => Light::High,
                Some(HostState::Starting | HostState::Stopping) => Light::Low,
                None if online => Light::High,
                _ => Light::Out,
            },
            campers: news.as_ref().map(|n| n.players.clone()).unwrap_or_default(),
            div { class: "camp-name",
                h1 { "data-long": if view.name.chars().count() > 18 { "" }, "{view.name}" }
                p { class: "status", role: "status", "data-tone": tone.id(), i {} span { "{state}" } }
            }
            if host == Some(HostState::Off) && news.as_ref().is_some_and(|n| n.can_start) {
                button { class: "btn btn-main", aria_busy: busy(), onclick: ask,
                    if busy() { "Pidiendo" Wait {} } else { Icon { svg: icon::POWER } "Encender" }
                }
            } else if matches!(view.phase, GuestPhase::Away(_)) {
                button { class: "btn", onclick: move |_| _ = check(engine().retry_guest(id)),
                    Icon { svg: icon::RELOAD }
                    "Reintentar"
                }
            }
        }
        div { class: "page",
            match &view.phase {
                GuestPhase::Ended(why) => rsx! {
                    Notice { bad: true, title: "Ya no puedes entrar", text: "{why}",
                        button { class: "btn btn-s", onclick: move |_| leaving.set(true), "Quitar de la lista" }
                    }
                },
                GuestPhase::Away(_) => rsx! {
                    Notice {
                        title: "No se llega al PC de tu amigo",
                        text: "Puede que lo tenga apagado o con Fogata cerrada. Se vuelve a intentar solo cada poco.",
                    }
                },
                _ if host == Some(HostState::Off) && news.as_ref().is_some_and(|n| !n.can_start) => rsx! {
                    Notice { text: "El servidor está apagado. Pídele a tu amigo que lo encienda, o que te deje encenderlo a ti." }
                },
                _ => rsx! {},
            }
            if !mods.is_empty() {
                Notice { title: "Antes de entrar, instala estos mods", text: "{mods.join(\", \")}. Tienen que ser para la versión {view.version}." }
            }
            if !ended {
                div { class: "columns",
                    div { class: "stack",
                        h2 { "Para entrar" }
                        if let Some(address) = view.address.clone() {
                            p { class: "address", "{address}" }
                            div { class: "row",
                                CopyButton { class: if host != Some(HostState::Off) && online { "btn-main" } else { "" }, label: "Copiar dirección", text: move |()| address.clone() }
                            }
                            ol { class: "steps",
                                for step in steps {
                                    li { key: "{step}", span { {step.replace("{version}", &view.version)} } }
                                }
                            }
                            p { class: "small muted", "Deja Fogata abierta mientras juegas: es la que te conecta." }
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
                            }
                            if view.link.is_some_and(|l| !l.direct) {
                                p { class: "small muted", "No se pudo ir directo de un PC al otro, así que se nota más retraso. A veces mejora solo a los pocos segundos." }
                            }
                        }
                        section {
                            div { class: "row",
                                button { class: "btn btn-s btn-danger", onclick: move |_| leaving.set(true), "Quitar de la lista" }
                            }
                        }
                    }
                }
            }
        }
        if leaving() {
            Confirm {
                title: "¿Quitar «{view.name}»?",
                text: if ended { "Para volver, tu amigo te tendrá que dar otro código." } else { "Dejarás de estar conectado. Para volver, tu amigo te tendrá que dar otro código." },
                action: "Quitar",
                doing: "Quitando",
                danger: true,
                busy: going(),
                onaccept: move |_| go(going, async move { engine().forget(id).await }, |()| open(Page::Home)),
                onclose: move |_| leaving.set(false),
            }
        }
    }
}
