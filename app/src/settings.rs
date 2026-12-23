//! Los ajustes de un servidor: los del juego, que salen de su perfil, y los
//! de bonfire. Se guardan al tocarlos.

use crate::advanced::{Launch, Properties};
use crate::allowlist::Allowed;
use crate::instance::{Ask, ask};
use crate::ui::{
    Confirm, Flames, Icon, Link, Memory, Segments, Setting, Stepper, Switch, Wait, again, attempt, check, go, icon, reveal, say,
    tell, turn,
};
use crate::{engine, words};
use chrono::{Local, Timelike};
use dioxus::prelude::*;
use engine::profile::{Input, Setting as Rule, Value};
use engine::schedule::Schedule;
use engine::version::Version;
use engine::{PackInfo, Phase, ServerView};
use std::net::UdpSocket;

const GENERAL: &str = "general";
const SCHEDULE: &str = "horario";
const MORE: &str = "mas";
const LAUNCH: &str = "arranque";
const PROPERTIES: &str = "propiedades";

#[component]
pub fn Settings(view: ServerView) -> Element {
    let record = &view.record;
    let Ok(game) = engine().game(&record.game) else { return rsx! {} };
    let mut section = use_signal(|| game.groups.first().map_or(GENERAL.into(), |g| g.id.clone()));
    let sections = game.groups.iter().map(|g| (g.id.as_str(), g.name.as_str()));
    let sections = sections.chain([(GENERAL, "General"), (SCHEDULE, "Horario"), (MORE, "Carpeta y más")]);
    let mut advanced = vec![(LAUNCH, "Arranque")];
    if let Some(rules) = &game.properties {
        advanced.push((PROPERTIES, &rules.file));
    }
    let id = view.id.clone();
    let entry = move |key: &'static str, name: &'static str| {
        rsx! {
            button { key: "{key}", aria_current: if section() == key { "true" }, onclick: move |_| section.set(key.into()), "{name}" }
        }
    };
    rsx! {
        div { class: "settings",
            nav { class: "sections", aria_label: "Grupos de ajustes",
                for (key, name) in sections {
                    {entry(key, name)}
                }
                span { "Avanzado" }
                for (key, name) in advanced {
                    {entry(key, name)}
                }
            }
            match section().as_str() {
                GENERAL => rsx! { General { view: view.clone() } },
                SCHEDULE => rsx! { Timetable { id, schedule: record.schedule, before: record.schedule_before } },
                MORE => rsx! { More { view: view.clone() } },
                LAUNCH => rsx! { Launch { view: view.clone() } },
                PROPERTIES => rsx! { Properties { view: view.clone() } },
                group => rsx! {
                    div {
                        for rule in game.settings.iter().filter(|s| s.group == group && s.target(&record.version).is_some()) {
                            Fragment { key: "{rule.key}",
                                Rules {
                                    rule: rule.clone(),
                                    value: game.value(rule, &record.settings).clone(),
                                    fixed: rule.creation,
                                    onchange: {
                                        let (id, key) = (id.clone(), rule.key.clone());
                                        move |value| _ = check(engine().set(&id, &key, value))
                                    },
                                }
                                if game.allowlist.as_ref().is_some_and(|l| l.setting == rule.key) && *game.value(rule, &record.settings) == Value::Bool(true) {
                                    Allowed { id: id.clone(), on: view.phase == Phase::On }
                                }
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
    rsx! {
        Control { label, help, input: rule.input.clone(), value, onchange }
    }
}

/// Más opciones que estas no caben a la vista.
const AT_SIGHT: usize = 4;
/// Y las letras que caben en esa fila en la ventana más estrecha.
const IN_A_ROW: usize = 30;

/// El control que le toca a cada clase de valor. `code` es cómo se llama en su
/// archivo.
#[component]
pub fn Control(
    label: String,
    #[props(default)] help: String,
    #[props(default)] code: String,
    input: Input,
    value: Value,
    #[props(default)] secret: bool,
    onchange: EventHandler<Value>,
) -> Element {
    match (input, value) {
        (Input::Toggle, Value::Bool(on)) => rsx! {
            Switch { label, help, code, on, onchange: move |on| onchange.call(Value::Bool(on)) }
        },
        (Input::Choice { options }, Value::Text(value)) => rsx! {
            Setting { label: label.clone(), help, code,
                if options.len() <= AT_SIGHT && options.iter().map(|(_, name)| name.chars().count()).sum::<usize>() <= IN_A_ROW {
                    Segments { label, options, value, onchange: move |v| onchange.call(Value::Text(v)) }
                } else {
                    select { class: "select", aria_label: "{label}", onchange: move |e| onchange.call(Value::Text(e.value())),
                        for (id, name) in options {
                            option { key: "{id}", value: "{id}", selected: id == value, "{name}" }
                        }
                    }
                }
            }
        },
        (Input::Number { min, max, unit }, Value::Int(value)) => rsx! {
            Setting { label: label.clone(), help, code,
                Stepper { label, value, min, max, unit, onchange: move |v| onchange.call(Value::Int(v)) }
            }
        },
        (Input::Text { max }, Value::Text(value)) => rsx! {
            Line { label, help, code, value, max, secret, onchange: move |v| onchange.call(Value::Text(v)) }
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
    #[props(default)] code: String,
    value: ReadSignal<String>,
    max: usize,
    #[props(default)] secret: bool,
    onchange: EventHandler<String>,
) -> Element {
    let id = use_hook(|| format!("texto-{}", crate::ui::next()));
    let mut draft = use_signal(|| value.cloned());
    use_effect(move || draft.set(value()));
    rsx! {
        Setting { label, help, code, r#for: id.clone(),
            input {
                id,
                class: "input",
                r#type: if secret { "password" } else { "text" },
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
    let total = use_hook(engine::total_memory);
    let record = &view.record;
    // Solo algunos juegos enseñan una imagen junto al servidor.
    let shown = engine().game(&record.game).ok().filter(|g| g.icon.is_some());
    let shown = shown.map(|g| format!("El icono también es el que se ve en {}.", g.name)).unwrap_or_default();
    let (name_id, flame_id, memory_id, lan_id, restart_id) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
    let lan = match home_address(record.port).filter(|_| record.lan) {
        Some(address) => {
            format!("Quien esté en tu red entra en {address} sin código. Windows puede pedirte permiso la primera vez.")
        }
        None => "Quien esté en tu misma red entra sin código ni bonfire.".into(),
    };
    rsx! {
        div {
            Line {
                label: "Nombre",
                value: record.name.clone(),
                max: 32,
                onchange: move |name: String| _ = check(engine().rename(&name_id, &name)),
            }
            Setting { label: "Color del fuego",
                Flames { value: record.flame, onchange: move |flame| _ = check(engine().edit(&flame_id, |r| r.flame = flame)) }
            }
            Setting { label: "Icono, paisaje y grupo", help: shown,
                button { class: "btn", onclick: move |_| ask(Ask::Style(id.clone())), Icon { svg: icon::EDIT } "Cambiar" }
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

/// Qué versión usa y, si la elige bonfire, a cuál se puede pasar.
#[component]
fn Update(view: ServerView) -> Element {
    let record = &view.record;
    if let Some(pack) = &record.pack {
        return rsx! { Pack { id: view.id.clone(), about: words::flavour(record), pack: pack.clone(), locked: view.phase.alive() } };
    }
    if engine().game(&record.game).and_then(|g| g.kind(&record.kind)).is_ok_and(|k| k.hidden) {
        return rsx! {
            Setting { label: "Versión", help: "Usa la {record.version} con el programa que ya traía, así que no se actualiza desde aquí.",
                span { class: "chosen", "{record.version}" }
            }
        };
    }
    rsx! { Releases { view } }
}

/// Qué modpack sigue, y dejar de seguirlo.
#[component]
fn Pack(id: String, pack: PackInfo, about: String, locked: bool) -> Element {
    let mut asking = use_signal(|| false);
    let busy = use_signal(|| false);
    rsx! {
        Setting { label: "Modpack", help: "{words::pack(&pack.title, &pack.version)}, en {about}. Para pasar a otra versión, entra en Mods.",
            div { class: "row row-end",
                if let Some(page) = pack.provider.pack_page(&pack.slug) {
                    Link { class: "btn", page, Icon { svg: icon::LINK } "Ver su página" }
                }
                button { r#type: "button", class: "btn", disabled: locked, title: if locked { "Apaga antes el servidor" }, onclick: move |_| asking.set(true), "Dejar de seguirlo" }
            }
        }
        if asking() {
            Confirm {
                title: "¿Dejar de seguir el modpack?",
                text: "Los mods se quedan como están y pasas a cuidarlos tú, uno a uno. Ya no podrás cambiarlos todos a la vez por los de otra versión.",
                action: "Dejar de seguirlo",
                doing: "Un momento",
                busy: busy(),
                onaccept: move |()| {
                    let id = id.clone();
                    go(busy, async move { engine().leave_pack(&id).await }, move |()| asking.set(false));
                },
                onclose: move |()| asking.set(false),
            }
        }
    }
}

#[component]
fn Releases(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let busy = use_signal(|| false);
    let mut asking = use_signal(|| false);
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
        (_, Some(_)) => "Hay otra más nueva.",
    };
    let testing = newer.iter().any(|r| chosen.as_ref() == Some(&r.version) && r.testing);
    let ready = view.phase.idle() && view.job.is_none();
    let update = {
        let version = chosen.clone();
        move |()| {
            let Some(version) = version.clone() else { return };
            let (id, place) = (id.clone(), place.clone());
            // Lo que falta se ve arriba, con el progreso.
            asking.set(false);
            go(
                busy,
                async move {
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
                },
                |()| (),
            );
        }
    };
    rsx! {
        Setting { label: "Versión", help: "Usa {kind} {record.version}. {help}",
            if matches!(releases(), Some(None)) {
                button { r#type: "button", class: "btn", onclick: move |_| again(releases), "Reintentar" }
            }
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
                        onclick: move |_| if !busy() { asking.set(true) },
                        if busy() { "Actualizando" Wait {} } else { "Actualizar" }
                    }
                }
            }
        }
        if let Some(version) = chosen.filter(|_| asking()) {
            Confirm {
                title: "¿Pasar a la {version}?",
                text: format!(
                    "{}Antes se guarda una copia, porque el mundo ya no podrá volver a la {}. Tus amigos también tendrán que usar la {version}.",
                    if testing { "Es de prueba y puede fallar. " } else { "" },
                    record.version,
                ),
                action: "Actualizar",
                onaccept: update,
                onclose: move |()| asking.set(false),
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
fn Timetable(id: String, schedule: Option<Schedule>, before: Option<Schedule>) -> Element {
    let id = use_hook(|| id);
    // Al borrar una hora, o si no se pudo guardar, sigue la que había: dibujarla otra
    // vez la vuelve a escribir.
    let mut round = use_signal(|| 0);
    let _ = round();
    let set = use_callback(move |schedule| {
        if check(engine().set_schedule(&id, schedule)).is_none() {
            round += 1;
        }
    });
    let Some(plan) = schedule else {
        return rsx! {
            div {
                Switch {
                    label: "Encender y apagar solo",
                    help: "A las horas que elijas, si bonfire está abierto.",
                    on: false,
                    onchange: move |_| set(Some(before.unwrap_or(Schedule { days: [true; 7], on: 18 * 60, off: 0 }))),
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
                help: "A las horas que elijas, si bonfire está abierto.",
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
                                onclick: move |e| turn(&e, || {
                                    let mut plan = plan;
                                    plan.days[i] = !plan.days[i];
                                    set(Some(plan));
                                }),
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
                    onchange: move |e| match minutes(&e.value()) {
                        Some(on) => set(Some(Schedule { on, ..plan })),
                        None => round += 1,
                    },
                }
            }
            Setting { label: "Se apaga", help: "{late}Quien esté jugando recibe un aviso 5 minutos antes y otro 1 minuto antes.", r#for: "horario-off",
                input {
                    id: "horario-off",
                    class: "input",
                    r#type: "time",
                    value: clock(plan.off),
                    onchange: move |e| match minutes(&e.value()) {
                        Some(off) => set(Some(Schedule { off, ..plan })),
                        None => round += 1,
                    },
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
    // La plantilla que se perdería al guardar esta.
    let mut twin = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    let (for_template, for_folder, for_copy, for_export) = (id.clone(), id.clone(), id.clone(), id.clone());
    let for_program = id.clone();
    let own = engine().game(&view.record.game).and_then(|g| g.kind(&view.record.kind)).is_ok_and(|k| k.hidden);
    let save = use_callback(move |()| {
        twin.set(None);
        if check(engine().save_template(&for_template, &name())).is_some() {
            name.set(String::new());
            saved.set(true);
        }
    });
    let for_twin = id.clone();
    let ready = view.record.build.is_some() && view.phase != Phase::Installing;
    rsx! {
        div {
            Setting { label: "Hacer una copia o llevarlo a otro PC", help: "Con el mundo o sin él. Los amigos no pasan a la copia.",
                div { class: "row",
                    button { class: "btn", disabled: !ready, onclick: move |_| ask(Ask::Copy(for_copy.clone())), Icon { svg: icon::COPY } "Copiar" }
                    button { class: "btn", disabled: !ready, onclick: move |_| ask(Ask::Export(for_export.clone())), Icon { svg: icon::UPLOAD } "Exportar" }
                }
            }
            Setting {
                label: "Guardar como plantilla",
                help: "Podrás elegir estos mismos ajustes al crear otro servidor.",
                r#for: "plantilla",
                form {
                    class: "order",
                    onsubmit: move |e| {
                        e.prevent_default();
                        match engine().template_named(&for_twin, &name()) {
                            Some(old) => twin.set(Some(old)),
                            None => save(()),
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
            if ready && !own {
                Setting {
                    label: "Descargar otra vez el programa",
                    help: "Por si no enciende porque le falta un archivo o se dañó. El mundo, los mods y los ajustes no cambian.",
                    button {
                        class: "btn",
                        aria_busy: busy(),
                        disabled: !busy() && (!view.phase.idle() || view.job.is_some()),
                        title: if view.phase.alive() { "Apaga antes el servidor" },
                        onclick: move |_| {
                            let id = for_program.clone();
                            // En la ventana no cambia nada: si no se dice, no se sabe.
                            go(busy, async move { engine().reinstall(&id).await }, |()| say("El programa del servidor ya está otra vez en su sitio.".into()));
                        },
                        if busy() { "Descargando" Wait {} } else { Icon { svg: icon::DOWNLOAD } "Descargar" }
                    }
                }
            }
            Setting {
                label: "Borrar el servidor",
                help: if view.phase.alive() { "Apágalo antes." } else { "Va a la papelera de tu PC, con el mundo y las copias." },
                button {
                    class: "btn btn-danger",
                    disabled: view.phase.alive() || view.phase == Phase::Installing,
                    onclick: move |_| ask(Ask::Delete(id.clone())),
                    "Borrar"
                }
            }
        }
        if let Some(old) = twin() {
            Confirm {
                title: "¿Cambiar «{old}» por esta?",
                text: "Ya tienes una plantilla con ese nombre. Los servidores que hiciste con ella no cambian.",
                action: "Cambiarla",
                onaccept: move |()| save(()),
                onclose: move |()| twin.set(None),
            }
        }
    }
}
