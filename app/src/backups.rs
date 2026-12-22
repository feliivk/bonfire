//! Las copias de seguridad: cuándo se hacen, cuáles hay y cómo volver a una.

use crate::ui::{Confirm, Icon, Setting, Stepper, Wait, check, go, icon};
use crate::{engine, words};
use chrono::{Local, NaiveDateTime};
use dioxus::prelude::*;
use motor::backup::{Backup, Reason};
use motor::{Phase, Record, ServerView};

#[derive(Clone, PartialEq)]
enum Ask {
    Restore(Backup),
    Delete(Backup),
}

fn reason(reason: Reason) -> &'static str {
    match reason {
        Reason::Manual => "La hiciste tú",
        Reason::Automatic => "Automática",
        Reason::Safety => "Antes de un cambio",
    }
}

/// Lo que se cuenta antes de volver a una copia. Trae el mundo y la configuración,
/// pero no los mods.
fn warning(one: &Backup, record: &Record, now: NaiveDateTime) -> String {
    let when = words::when(one.at, now);
    let Some(version) = record.pack_then(one.at) else {
        return format!("Es la de {when}. Antes se guarda otra del mundo como está ahora, por si te arrepientes.");
    };
    let then = if version.is_empty() { "tenía otra versión".into() } else { format!("estaba en la {version}") };
    let undo = record.before.as_ref().is_some_and(|b| b.copy == one.file);
    let both = if undo { " Para recuperar a la vez los mods de entonces, usa «Volver» en Mods." } else { "" };
    format!(
        "Es la de {when}, cuando el modpack {then}. Con los mods de ahora, ese mundo puede perder cosas.{both} Antes se guarda otra del mundo como está ahora."
    )
}

#[component]
pub fn Backups(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let making = use_signal(|| false);
    let busy = use_signal(|| false);
    let mut asking = use_signal(|| None::<Ask>);
    // A medio abrir o cerrar está escribiendo el mundo.
    let still = view.phase.idle() || view.phase == Phase::On;
    let plan = view.record.backups.clone();
    let (for_new, for_hours, for_keep) = (id.clone(), id.clone(), id.clone());
    let now = Local::now().naive_local();
    rsx! {
        div { class: "columns",
            div { class: "stack",
                div { class: "spread",
                    h2 { "Copias del mundo" }
                    button {
                        class: "btn",
                        aria_busy: making(),
                        disabled: !still,
                        onclick: move |_| {
                            let id = for_new.clone();
                            go(making, async move { engine().backup(&id).await }, |()| ());
                        },
                        if making() { "Copiando" Wait {} } else { Icon { svg: icon::PLUS } "Hacer una copia" }
                    }
                }
                if view.backups.is_empty() {
                    p { class: "lead", "Todavía no hay ninguna. Se puede copiar con el servidor encendido: nadie tiene que salir." }
                } else {
                    if view.phase.alive() {
                        p { class: "small muted", "Para volver a una copia, apaga antes el servidor." }
                    }
                    ul { class: "list",
                        for one in view.backups.clone() {
                            li { key: "{one.file}", class: "item",
                                div {
                                    h3 { class: "nums", {words::moment(one.at, now)} }
                                    p { class: "nums", "{reason(one.reason)}, versión {one.version}, {words::size(one.size)}" }
                                }
                                div { class: "row",
                                    button {
                                        class: "btn btn-s",
                                        disabled: !view.phase.idle() || view.job.is_some(),
                                        onclick: { let one = one.clone(); move |_| asking.set(Some(Ask::Restore(one.clone()))) },
                                        "Volver a esta"
                                    }
                                    button {
                                        class: "btn btn-quiet btn-s btn-icon",
                                        aria_label: "Borrar la copia de {words::when(one.at, now)}",
                                        title: "Borrar",
                                        onclick: move |_| asking.set(Some(Ask::Delete(one.clone()))),
                                        Icon { svg: icon::TRASH }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            aside { class: "aside",
                section {
                    h2 { class: "level", "Automáticas" }
                    div {
                        Setting { label: "Cada cuánto", help: "Solo si alguien ha jugado desde la última.", r#for: "copias-horas",
                            select {
                                id: "copias-horas",
                                class: "select",
                                onchange: move |e| _ = check(engine().edit(&for_hours, |r| r.backups.hours = e.value().parse().ok())),
                                for (hours, name) in [("1", "Cada hora"), ("3", "Cada 3 horas"), ("6", "Cada 6 horas"), ("12", "Cada 12 horas"), ("24", "Cada día"), ("", "Nunca")] {
                                    option { key: "{name}", value: hours, selected: plan.hours.map(|h| h.to_string()).unwrap_or_default() == hours, "{name}" }
                                }
                            }
                        }
                        Setting { label: "Cuántas se guardan", help: "Las que haces tú no se borran solas.",
                            Stepper {
                                label: "Cuántas copias automáticas se guardan",
                                value: plan.keep as i64,
                                min: 1,
                                max: 50,
                                onchange: move |n| _ = check(engine().edit(&for_keep, |r| r.backups.keep = n as usize)),
                            }
                        }
                    }
                }
            }
        }
        if let Some(what) = asking() {
            match what {
                Ask::Restore(one) => rsx! {
                    Confirm {
                        title: "¿Volver a esta copia?",
                        text: warning(&one, &view.record, now),
                        action: "Volver a esta copia",
                        doing: "Restaurando",
                        busy: busy(),
                        onaccept: {
                            let id = id.clone();
                            move |_| {
                                let (id, file) = (id.clone(), one.file.clone());
                                go(busy, async move { engine().restore(&id, &file).await }, move |()| asking.set(None));
                            }
                        },
                        onclose: move |_| asking.set(None),
                    }
                },
                Ask::Delete(one) => rsx! {
                    Confirm {
                        title: "¿Borrar esta copia?",
                        text: "La de {words::when(one.at, now)}. Va a la papelera de tu PC, así que la puedes recuperar desde ahí.",
                        action: "Borrar",
                        doing: "Borrando",
                        danger: true,
                        busy: busy(),
                        onaccept: {
                            let id = id.clone();
                            move |_| {
                                let (id, file) = (id.clone(), one.file.clone());
                                go(busy, async move { engine().delete_backup(&id, &file).await }, move |()| asking.set(None));
                            }
                        },
                        onclose: move |_| asking.set(None),
                    }
                },
            }
        }
    }
}
