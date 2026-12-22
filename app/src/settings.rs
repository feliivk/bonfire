//! Los ajustes de un servidor: los del juego, que salen de su perfil, y los
//! de Fogata. Se guardan al tocarlos.

use crate::app::{Page, open};
use crate::ui::{
    Confirm, Flames, Icon, Memory, Segments, Setting, Stepper, Switch, Wait, attempt, check, go, icon, reveal, tell,
};
use crate::{engine, words};
use chrono::{Local, Timelike};
use dioxus::prelude::*;
use motor::profile::{Input, Setting as Rule, Value};
use motor::schedule::Schedule;
use motor::version::Version;
use motor::{Phase, ServerView};
use std::net::UdpSocket;

const GENERAL: &str = "general";
const SCHEDULE: &str = "horario";
const MORE: &str = "mas";

#[component]
pub fn Settings(view: ServerView) -> Element {
    let record = &view.record;
    let Ok(game) = engine().game(&record.game) else { return rsx! {} };
    let mut section = use_signal(|| game.groups.first().map_or(GENERAL.into(), |g| g.id.clone()));
    let sections = game.groups.iter().map(|g| (g.id.as_str(), g.name.as_str()));
    let sections = sections.chain([(GENERAL, "General"), (SCHEDULE, "Horario"), (MORE, "Carpeta y más")]);
    let id = view.id.clone();
    rsx! {
        div { class: "settings",
            nav { class: "sections", aria_label: "Grupos de ajustes",
                for (key, name) in sections {
                    button {
                        key: "{key}",
                        aria_current: if section() == key { "true" },
                        onclick: move |_| section.set(key.into()),
                        "{name}"
                    }
                }
            }
            match section().as_str() {
                GENERAL => rsx! { General { view: view.clone() } },
                SCHEDULE => rsx! { Timetable { id, schedule: record.schedule } },
                MORE => rsx! { More { view: view.clone() } },
                group => rsx! {
                    div {
                        for rule in game.settings.iter().filter(|s| s.group == group && s.target(&record.version).is_some()) {
                            Rules {
                                key: "{rule.key}",
                                rule: rule.clone(),
                                value: game.value(rule, &record.settings).clone(),
                                fixed: rule.creation,
                                onchange: {
                                    let (id, key) = (id.clone(), rule.key.clone());
                                    move |value| _ = check(engine().set(&id, &key, value))
                                },
                            }
                        }
                    }
                },
            }
        }
    }
}

/// Un ajuste del perfil con el control que le toca.
#[component]
pub fn Rules(rule: Rule, value: Value, #[props(default)] fixed: bool, onchange: EventHandler<Value>) -> Element {
    let (label, help) = (rule.label.clone(), rule.help.clone());
    if fixed {
        return rsx! {
            Setting { label, help, span { class: "chosen", {spoken(&rule.input, &value)} } }
        };
    }
    match (rule.input.clone(), value) {
        (Input::Toggle, Value::Bool(on)) => rsx! {
            Switch { label, help, on, onchange: move |on| onchange.call(Value::Bool(on)) }
        },
        (Input::Choice { options }, Value::Text(value)) => rsx! {
            Setting { label: label.clone(), help,
                Segments { label, options, value, onchange: move |v| onchange.call(Value::Text(v)) }
            }
        },
        (Input::Number { min, max, unit }, Value::Int(value)) => rsx! {
            Setting { label: label.clone(), help,
                Stepper { label, value, min, max, unit, onchange: move |v| onchange.call(Value::Int(v)) }
            }
        },
        (Input::Text { max }, Value::Text(value)) => rsx! {
            Line { label, help, value, max, onchange: move |v| onchange.call(Value::Text(v)) }
        },
        _ => rsx! {},
    }
}

/// El valor de algo que ya no se puede cambiar, en palabras.
fn spoken(input: &Input, value: &Value) -> String {
    match (input, value) {
        (_, Value::Bool(on)) => if *on { "Sí" } else { "No" }.into(),
        (Input::Choice { options }, Value::Text(v)) => {
            options.iter().find(|(id, _)| id == v).map_or(v.clone(), |(_, name)| name.clone())
        }
        (_, Value::Text(v)) if v.is_empty() => "Al azar".into(),
        _ => value.to_string(),
    }
}

/// Un texto de una línea, que se guarda al salir del campo o con Intro.
#[component]
fn Line(
    label: String,
    #[props(default)] help: String,
    value: ReadSignal<String>,
    max: usize,
    onchange: EventHandler<String>,
) -> Element {
    let id = use_hook(|| format!("texto-{}", crate::ui::next()));
    let mut draft = use_signal(|| value());
    use_effect(move || draft.set(value()));
    rsx! {
        Setting { label, help, r#for: id.clone(),
            input {
                id,
                class: "input",
                maxlength: "{max}",
                autocomplete: "off",
                value: "{draft}",
                oninput: move |e| draft.set(e.value()),
                onchange: move |_| {
                    let text = draft().trim().to_string();
                    if text != value() {
                        onchange.call(text);
                        // Si no se acepta, vuelve lo que había.
                        draft.set(value());
                    }
                },
            }
        }
    }
}

/// La dirección de este PC en la red de casa. No envía nada: solo pregunta al
/// sistema por dónde saldría.
fn home_address(port: u16) -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| format!("{ip}:{port}"))
}

#[component]
fn General(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let total = use_hook(motor::total_memory);
    let record = &view.record;
    let (name_id, flame_id, memory_id, lan_id, restart_id) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
    let lan = match home_address(record.port).filter(|_| record.lan) {
        Some(address) => {
            format!("Quien esté en tu red entra en {address} sin código. Windows puede pedirte permiso la primera vez.")
        }
        None => "Quien esté en tu misma red entra sin código ni Fogata.".into(),
    };
    rsx! {
        div {
            Line {
                label: "Nombre",
                value: record.name.clone(),
                max: 32,
                onchange: move |name: String| _ = check(engine().rename(&name_id, &name)),
            }
            Setting { label: "Color del fuego", help: "También es el del icono que se ve en Minecraft.",
                Flames { value: record.flame, onchange: move |flame| _ = check(engine().edit(&flame_id, |r| r.flame = flame)) }
            }
            Setting { label: "Memoria", help: "Lo que puede gastar como máximo. Deja sitio para tu propio juego.",
                Memory { value: record.memory, total, onchange: move |mb| _ = check(engine().edit(&memory_id, |r| r.memory = mb)) }
            }
            Switch {
                label: "Entrar desde la red de casa",
                help: lan,
                on: record.lan,
                onchange: move |on| _ = check(engine().edit(&lan_id, |r| r.lan = on)),
            }
            Switch {
                label: "Volver a encenderlo si se cae",
                help: "Si falla varias veces seguidas, se queda apagado y te lo cuenta.",
                on: record.restart,
                onchange: move |on| _ = check(engine().edit(&restart_id, |r| r.restart = on)),
            }
            Update { view: view.clone() }
        }
    }
}

#[component]
fn Update(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let busy = use_signal(|| false);
    let mut wanted = use_signal(|| None::<String>);
    let releases = use_resource({
        let (game, kind) = (view.record.game.clone(), view.record.kind.clone());
        move || {
            let (game, kind) = (game.clone(), kind.clone());
            attempt(async move { engine().releases(&game, &kind).await })
        }
    });
    let record = &view.record;
    let newer: Vec<_> = releases()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| Version::parse(&r.version) > Version::parse(&record.version))
        .collect();
    let kind = engine().game(&record.game).ok().and_then(|g| g.kind(&record.kind).ok());
    let place = kind.and_then(|k| k.addons.as_ref()).map(|a| a.title.clone()).unwrap_or_default();
    let kind = kind.map_or("", |k| &k.name);
    // De entrada, la más nueva que ya sea estable. Las de prueba hay que elegirlas.
    let chosen = wanted()
        .or_else(|| newer.iter().find(|r| !r.testing).map(|r| r.version.clone()))
        .filter(|v| newer.iter().any(|r| r.version == *v));
    let help = match (releases(), &chosen) {
        (None, _) => "Buscando si hay otra más nueva.",
        (Some(None), _) => "No se pudo mirar si hay otra más nueva.",
        (_, None) if newer.is_empty() => "Es la más nueva que hay.",
        (_, None) => "Las más nuevas todavía son de prueba y pueden fallar.",
        (_, Some(_)) => {
            "Antes de cambiar se guarda una copia, porque el mundo ya no podrá volver a la de ahora. Tus amigos también tendrán que usar la nueva."
        }
    };
    let ready = view.phase.idle() && view.job.is_none();
    rsx! {
        Setting { label: "Versión", help: "Usa {kind} {record.version}. {help}",
            if !newer.is_empty() {
                div { class: "stack-s",
                    select {
                        class: "select",
                        aria_label: "Versión nueva",
                        onchange: move |e| wanted.set(Some(e.value())),
                        option { value: "", selected: chosen.is_none(), "Seguir en la {record.version}" }
                        for r in newer {
                            option { key: "{r.version}", value: "{r.version}", selected: chosen.as_ref() == Some(&r.version),
                                "{r.version}"
                                if r.testing { " (de prueba)" }
                            }
                        }
                    }
                    button {
                        class: "btn",
                        aria_busy: busy(),
                        disabled: !busy() && (!ready || chosen.is_none()),
                        title: if !ready { "Apaga antes el servidor" },
                        onclick: move |_| {
                            let Some(version) = chosen.clone() else { return };
                            let (id, place) = (id.clone(), place.clone());
                            go(busy, async move {
                                let left_out = engine().update(&id, &version).await?;
                                if !left_out.is_empty() {
                                    let (off, again) = if left_out.len() == 1 {
                                        ("está apagado porque no se encontró", "buscarlo")
                                    } else {
                                        ("están apagados porque no se encontraron", "buscarlos")
                                    };
                                    let names = words::names(&left_out, 5);
                                    tell(format!("{names} {off} para la {version}. Vuelve a {again} en {place} dentro de unos días."));
                                }
                                Ok(())
                            }, |()| ());
                        },
                        if busy() { "Actualizando" Wait {} } else { "Actualizar" }
                    }
                }
            }
        }
    }
}

const DAYS: [(&str, &str); 7] =
    [("L", "Lunes"), ("M", "Martes"), ("X", "Miércoles"), ("J", "Jueves"), ("V", "Viernes"), ("S", "Sábado"), ("D", "Domingo")];

fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn minutes(text: &str) -> Option<u16> {
    let time = chrono::NaiveTime::parse_from_str(text.get(..5)?, "%H:%M").ok()?;
    Some((time.hour() * 60 + time.minute()) as u16)
}

#[component]
fn Timetable(id: String, schedule: Option<Schedule>) -> Element {
    let id = use_hook(|| id);
    let set = use_callback(move |schedule| _ = check(engine().set_schedule(&id, schedule)));
    let Some(plan) = schedule else {
        return rsx! {
            div {
                Switch {
                    label: "Encender y apagar solo",
                    help: "A las horas que elijas, si Fogata está abierta.",
                    on: false,
                    onchange: move |_| set(Some(Schedule { days: [true; 7], on: 18 * 60, off: 0 })),
                }
            }
        };
    };
    let now = Local::now().naive_local();
    let soon = plan.next(now).map_or("Elige al menos un día.".into(), |e| {
        format!("Lo próximo: se {} {}.", if e.on { "enciende" } else { "apaga" }, words::coming(e.at, now))
    });
    let late = if plan.off <= plan.on { "Es la hora del día siguiente. " } else { "" };
    rsx! {
        div {
            Switch {
                label: "Encender y apagar solo",
                help: "A las horas que elijas, si Fogata está abierta.",
                on: true,
                onchange: move |_| set(None),
            }
            Setting { label: "Días", help: soon,
                div { class: "days", role: "group", aria_label: "Días en que se enciende",
                    for (i, (letter, name)) in DAYS.into_iter().enumerate() {
                        label { key: "{name}", title: name,
                            input {
                                r#type: "checkbox",
                                aria_label: name,
                                checked: plan.days[i],
                                onchange: move |e| {
                                    let mut plan = plan;
                                    plan.days[i] = e.checked();
                                    set(Some(plan));
                                },
                            }
                            span { "{letter}" }
                        }
                    }
                }
            }
            Setting { label: "Se enciende", r#for: "horario-on",
                input {
                    id: "horario-on",
                    class: "input",
                    r#type: "time",
                    value: clock(plan.on),
                    onchange: move |e| if let Some(on) = minutes(&e.value()) { set(Some(Schedule { on, ..plan })) },
                }
            }
            Setting { label: "Se apaga", help: "{late}Quien esté jugando recibe un aviso 5 minutos antes y otro 1 minuto antes.", r#for: "horario-off",
                input {
                    id: "horario-off",
                    class: "input",
                    r#type: "time",
                    value: clock(plan.off),
                    onchange: move |e| if let Some(off) = minutes(&e.value()) { set(Some(Schedule { off, ..plan })) },
                }
            }
        }
    }
}

#[component]
fn More(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let mut name = use_signal(String::new);
    let mut saved = use_signal(|| false);
    let mut asking = use_signal(|| false);
    let busy = use_signal(|| false);
    let (for_template, for_folder) = (id.clone(), id.clone());
    let copies = match view.backups.len() {
        0 => String::new(),
        1 => " y su copia".into(),
        n => format!(" y sus {n} copias"),
    };
    let going = if view.backups.is_empty() { "irá" } else { "irán" };
    let installing = view.phase == Phase::Installing;
    rsx! {
        div {
            Setting {
                label: "Guardar como plantilla",
                help: "Podrás elegir estos mismos ajustes al crear otro servidor.",
                r#for: "plantilla",
                form {
                    class: "order",
                    onsubmit: move |e| {
                        e.prevent_default();
                        if check(engine().save_template(&for_template, &name())).is_some() {
                            name.set(String::new());
                            saved.set(true);
                        }
                    },
                    input {
                        id: "plantilla",
                        class: "input",
                        maxlength: "32",
                        autocomplete: "off",
                        placeholder: if saved() { "Guardada" } else { "Nombre" },
                        value: "{name}",
                        oninput: move |e| {
                            saved.set(false);
                            name.set(e.value());
                        },
                    }
                    button { class: "btn", r#type: "submit", disabled: name().trim().is_empty(), "Guardar" }
                }
            }
            Setting { label: "Archivos del servidor", help: "El mundo, la configuración y los registros.",
                button {
                    class: "btn",
                    onclick: move |_| if let Some(folder) = check(engine().server_folder(&for_folder)) { reveal(&folder) },
                    Icon { svg: icon::FOLDER }
                    "Abrir la carpeta"
                }
            }
            Setting {
                label: "Borrar el servidor",
                help: if view.phase.alive() { "Apágalo antes." } else { "Va a la papelera de tu PC, con el mundo y las copias." },
                button { class: "btn btn-danger", disabled: view.phase.alive() || installing, onclick: move |_| asking.set(true), "Borrar" }
            }
        }
        if asking() {
            Confirm {
                title: "¿Borrar «{view.record.name}»?",
                text: "El mundo{copies} {going} a la papelera de tu PC. Los códigos de tus amigos dejarán de funcionar.",
                action: "Borrar",
                doing: "Borrando",
                danger: true,
                busy: busy(),
                onaccept: move |_| {
                    let id = id.clone();
                    go(busy, async move { engine().delete(&id).await }, |()| open(Page::Home));
                },
                onclose: move |_| asking.set(false),
            }
        }
    }
}
