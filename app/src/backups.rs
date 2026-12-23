//! Las copias de seguridad: cuándo se hacen, cuáles hay y cómo volver a una.

use crate::ui::{Confirm, Dialog, Icon, Notice, Setting, Stepper, Wait, check, go, icon, reveal};
use crate::{engine, words};
use chrono::{Local, NaiveDateTime};
use dioxus::prelude::*;
use engine::backup::{Backup, Reason};
use engine::{NotSaved, Phase, Record, ServerView};
use std::path::PathBuf;

#[derive(Clone, PartialEq)]
enum Ask {
    Restore(Backup),
    /// No se pudo guardar lo de ahora, y por qué.
    Anyway(Backup, String),
    /// Ya está hecho, y dónde quedó lo de antes.
    Kept(PathBuf),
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

/// Lo que se cuenta antes de borrarla.
fn farewell(one: &Backup, record: &Record, now: NaiveDateTime) -> String {
    let undo = record.before.as_ref().is_some_and(|b| b.copy == one.file);
    let undo = if undo { " Es la del mundo de antes de cambiar el modpack: sin ella, «Volver» ya no funciona." } else { "" };
    format!("La de {}. Va a la papelera de tu PC, así que la puedes recuperar desde ahí.{undo}", words::when(one.at, now))
}

/// Si no se pudo guardar lo de ahora, no es un fallo sino una pregunta, con el
/// motivo.
pub fn or_why(done: anyhow::Result<Option<PathBuf>>) -> anyhow::Result<Result<Option<PathBuf>, String>> {
    match done {
        Ok(aside) => Ok(Ok(aside)),
        Err(e) => e.downcast::<NotSaved>().map(|why| Err(why.0)),
    }
}

/// Volver atrás aunque no haya copia de lo de ahora.
#[component]
pub fn Anyway(why: String, busy: bool, onaccept: EventHandler<()>, onclose: EventHandler<()>) -> Element {
    rsx! {
        Confirm {
            title: "¿Volver igual?",
            text: "No se pudo guardar una copia de lo que hay ahora. {why} Si sigues, no se borra: queda aparte, en otra carpeta.",
            action: "Volver igual",
            doing: "Volviendo",
            busy,
            onaccept,
            onclose,
        }
    }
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
    let restore = {
        let id = id.clone();
        move |one: Backup, anyway: bool| {
            let (id, file) = (id.clone(), one.file.clone());
            let work = async move { or_why(engine().restore(&id, &file, anyway).await) };
            go(busy, work, move |done| {
                asking.set(match done {
                    Ok(aside) => aside.map(Ask::Kept),
                    Err(why) => Some(Ask::Anyway(one, why)),
                });
            });
        }
    };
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
                if let Some(why) = view.backup_trouble.clone() {
                    Notice { bad: true, title: "La última copia automática no salió", text: why }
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
                    p { class: "small muted", "Están en el mismo disco que el mundo. Para tener una fuera de este PC, usa «Exportar», en Ajustes." }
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
                        onaccept: move |_| restore(one.clone(), false),
                        onclose: move |_| asking.set(None),
                    }
                },
                Ask::Anyway(one, why) => rsx! {
                    Anyway { why, busy: busy(), onaccept: move |()| restore(one.clone(), true), onclose: move |()| asking.set(None) }
                },
                Ask::Kept(folder) => rsx! {
                    Dialog { title: "Ya volviste a esa copia", onclose: move |_| asking.set(None),
                        p { class: "muted",
                            "Lo que había antes quedó en «{words::file(&folder)}», dentro de la carpeta del servidor. Bórrala cuando no te haga falta."
                        }
                        div { class: "row row-end",
                            button { r#type: "button", class: "btn btn-quiet", onclick: move |_| asking.set(None), "Cerrar" }
                            button { r#type: "button", class: "btn", onclick: move |_| reveal(&folder), Icon { svg: icon::FOLDER } "Mostrar la carpeta" }
                        }
                    }
                },
                Ask::Delete(one) => rsx! {
                    Confirm {
                        title: "¿Borrar esta copia?",
                        text: farewell(&one, &view.record, now),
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
