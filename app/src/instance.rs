//! Lo que se hace con un servidor entero, esté donde esté: el menú de «…» y las
//! ventanas que abre.

use crate::app::{Page, SNAP, open};
use crate::camp::Spark;
use crate::play::{Choose, Entry};
use crate::power::{self, Do};
use crate::ui::{
    Confirm, Dialog, Flames, Icon, Lands, Menu, MenuItem, Progress, Switch, Wait, attempt, check, go, icon, reveal, say,
    under_button,
};
use crate::{engine, pick, pics, program, words};
use dioxus::prelude::*;
use engine::art::{self, Icon as Look};
use engine::drawings::DRAWINGS;
use engine::shortcut::file_name;
use engine::{GuestPhase, Phase, ServerView, Whose};
use std::path::PathBuf;

#[derive(Clone, PartialEq)]
pub enum Target {
    Server(String),
    Guest(u64),
}

/// Las ventanas que se pueden abrir desde el menú o desde los ajustes.
#[derive(Clone, PartialEq)]
pub enum Ask {
    Style(String),
    Copy(String),
    Export(String),
    Delete(String),
    Forget(u64),
    Play(Whose),
}

static MENU: GlobalSignal<Option<(Target, (f64, f64))>> = Signal::global(|| None);
static ASKED: GlobalSignal<Option<Ask>> = Signal::global(|| None);

pub fn ask(what: Ask) {
    *ASKED.write() = Some(what);
}

/// El menú con el botón derecho, donde esté el puntero.
pub fn menu_here(target: Target, e: &Event<MouseData>) {
    let at = e.client_coordinates();
    *MENU.write() = Some((target, (at.x, at.y)));
}

/// El mismo menú para quien no usa el botón derecho.
#[component]
pub fn MoreButton(target: Target, name: String, #[props(default)] class: String) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "btn btn-icon {class}",
            aria_haspopup: "menu",
            aria_label: "Opciones de {name}",
            title: "Opciones",
            onclick: move |_| {
                let target = target.clone();
                spawn(async move {
                    let at = under_button().await;
                    *MENU.write() = Some((target, at));
                });
            },
            Icon { svg: icon::MORE }
        }
    }
}

/// El menú y la ventana abiertos. Van una sola vez, en el armazón.
#[component]
pub fn Instances() -> Element {
    // Lo que se borra se lleva su ventana, y a otro con el mismo nombre no le
    // tiene que salir.
    use_effect(|| {
        let snap = SNAP.read();
        let server = |id: &str| snap.servers.iter().any(|s| s.id == id);
        let guest = |id: u64| snap.guests.iter().any(|g| g.id == id);
        let gone = match &*ASKED.read() {
            Some(Ask::Style(id) | Ask::Copy(id) | Ask::Export(id) | Ask::Delete(id)) => !server(id),
            Some(Ask::Forget(id)) => !guest(*id),
            Some(Ask::Play(whose)) => Entry::of(whose, &snap).is_none(),
            None => false,
        };
        if gone {
            close(());
        }
        let gone = match &*MENU.read() {
            Some((Target::Server(id), _)) => !server(id),
            Some((Target::Guest(id), _)) => !guest(*id),
            None => false,
        };
        if gone {
            close_menu(());
        }
    });
    let snap = SNAP.read();
    let server = |id: &str| snap.servers.iter().find(|s| s.id == id).cloned();
    let guest = |id: u64| snap.guests.iter().find(|g| g.id == id).cloned();
    let menu = MENU().and_then(|(target, at)| match target {
        Target::Server(id) => server(&id).map(|view| rsx! { ServerMenu { view, at } }),
        Target::Guest(id) => guest(id).map(|view| {
            rsx! {
                Menu { label: "Opciones de {view.name}", at, rows: 2usize, onclose: close_menu,
                    MenuItem {
                        svg: icon::PLAY,
                        label: WITH,
                        locked: Entry::of(&Whose::Friend(id), &snap).is_none(),
                        onpick: move |_| pick(Ask::Play(Whose::Friend(id))),
                    }
                    MenuItem { svg: icon::TRASH, label: "Quitar de la lista…", danger: true, onpick: move |_| pick(Ask::Forget(id)) }
                }
            }
        }),
    });
    let window = ASKED().and_then(|what| match what {
        Ask::Style(id) => server(&id).map(|view| rsx! { Style { view } }),
        Ask::Copy(id) => server(&id).map(|view| rsx! { Copy { view } }),
        Ask::Export(id) => server(&id).map(|view| rsx! { Export { view } }),
        Ask::Delete(id) => server(&id).map(|view| rsx! { Delete { view } }),
        Ask::Play(whose) => Entry::of(&whose, &snap).map(|about| rsx! { Choose { whose, about, onclose: close } }),
        Ask::Forget(id) => {
            guest(id).map(|view| rsx! { Forget { id, name: view.name, ended: matches!(view.phase, GuestPhase::Ended(_)) } })
        }
    });
    rsx! {
        {menu}
        {window}
    }
}

/// Para cambiar lo que se eligió la primera vez.
const WITH: &str = "Elegir con qué jugar…";

fn close_menu(_: ()) {
    *MENU.write() = None;
}

/// Cierra el menú y abre lo elegido.
fn pick(what: Ask) {
    close_menu(());
    ask(what);
}

fn close(_: ()) {
    *ASKED.write() = None;
}

#[component]
fn ServerMenu(view: ServerView, at: (f64, f64)) -> Element {
    let id = view.id.clone();
    let ready = view.record.build.is_some() && view.record.todo.is_empty() && view.phase != Phase::Installing;
    let (svg, label, what) = match view.phase {
        Phase::NotInstalled(_) | Phase::Installing => (icon::RELOAD, "Volver a instalar", Do::Install),
        Phase::Off | Phase::Crashed(_) => (icon::POWER, "Encender", Do::Start),
        _ => (icon::POWER, "Apagar", Do::Stop),
    };
    let power_id = id.clone();
    let (style, copy, export, delete) = (id.clone(), id.clone(), id.clone(), id.clone());
    let (shortcut, folder, played) = (id.clone(), id.clone(), id);
    let name = view.record.name.clone();
    rsx! {
        Menu { label: "Opciones de {view.record.name}", at, rows: 8usize, onclose: close_menu,
            MenuItem {
                svg,
                label,
                locked: matches!(view.phase, Phase::Installing | Phase::Stopping) || view.job.is_some(),
                onpick: move |_| {
                    close_menu(());
                    power::ask(what, &power_id);
                },
            }
            MenuItem {
                svg: icon::PLAY,
                label: WITH,
                locked: view.phase != Phase::On,
                onpick: move |_| pick(Ask::Play(Whose::Own(played.clone()))),
            }
            div { class: "menu-line", role: "separator" }
            MenuItem { svg: icon::EDIT, label: "Nombre, aspecto y grupo…", onpick: move |_| pick(Ask::Style(style.clone())) }
            MenuItem { svg: icon::COPY, label: "Hacer una copia…", locked: !ready, onpick: move |_| pick(Ask::Copy(copy.clone())) }
            MenuItem { svg: icon::UPLOAD, label: "Exportar…", locked: !ready, onpick: move |_| pick(Ask::Export(export.clone())) }
            MenuItem {
                svg: icon::MONITOR,
                label: "Crear atajo en el escritorio",
                locked: !ready,
                onpick: move |_| {
                    close_menu(());
                    if check(engine().shortcut(&shortcut, program())).is_some() {
                        say(format!("En tu escritorio hay un atajo que enciende «{name}»."));
                    }
                },
            }
            MenuItem {
                svg: icon::FOLDER,
                label: "Abrir la carpeta",
                onpick: move |_| {
                    close_menu(());
                    if let Some(folder) = check(engine().server_folder(&folder)) {
                        reveal(&folder);
                    }
                },
            }
            div { class: "menu-line", role: "separator" }
            MenuItem {
                svg: icon::TRASH,
                label: "Borrar…",
                danger: true,
                locked: view.phase.alive() || view.phase == Phase::Installing,
                onpick: move |_| pick(Ask::Delete(delete.clone())),
            }
        }
    }
}

// ── Nombre, aspecto y grupo ───────────────────────────────────

/// Los grupos que ya hay, para elegir uno sin escribirlo.
pub fn groups() -> Vec<String> {
    let mut all: Vec<String> = SNAP.read().servers.iter().map(|s| s.record.group.clone()).filter(|g| !g.is_empty()).collect();
    all.sort_by_key(|g| g.to_lowercase());
    all.dedup();
    all
}

/// Un grupo que ya existe, o uno nuevo.
#[component]
pub fn GroupField(mut value: Signal<String>) -> Element {
    let known = groups();
    rsx! {
        div { class: "field",
            label { r#for: "grupo", "Grupo" }
            input {
                id: "grupo",
                class: "input",
                maxlength: "32",
                autocomplete: "off",
                placeholder: "Sin grupo",
                value: "{value}",
                oninput: move |e| value.set(e.value()),
            }
            if !known.is_empty() {
                div { class: "chips",
                    for group in known {
                        button {
                            key: "{group}",
                            r#type: "button",
                            class: "chip",
                            aria_pressed: value() == group,
                            onclick: move |_| {
                                let same = *value.peek() == group;
                                value.set(if same { String::new() } else { group.clone() });
                            },
                            "{group}"
                        }
                    }
                }
            }
        }
    }
}

/// El fuego, un dibujo o una imagen propia.
#[component]
fn Looks(mut value: Signal<Look>, picture: Signal<Option<String>>, flame: art::Flame, onpicture: EventHandler<()>) -> Element {
    let cell = move |look: Look, label: String, shown: Element| {
        let chosen = look.clone();
        rsx! {
            label { key: "{label}", title: "{label}",
                input {
                    r#type: "radio",
                    name: "icono",
                    aria_label: "{label}",
                    checked: value() == look,
                    onchange: move |_| value.set(chosen.clone()),
                }
                {shown}
            }
        }
    };
    let own = match value() {
        Look::Picture(when) => Some(when),
        _ => None,
    };
    rsx! {
        div { class: "field",
            span { class: "label", "Icono" }
            div { class: "looks", role: "radiogroup", aria_label: "Icono",
                {cell(Look::Fire, "Fuego".into(), rsx! { Spark { flame } })}
                for one in DRAWINGS {
                    {cell(Look::Drawing(one.id.into()), one.label.into(), rsx! { img { src: pics::drawing(one.id, flame), alt: "" } })}
                }
                if let Some(shown) = picture() {
                    {cell(Look::Picture(own.unwrap_or_default()), "Tu imagen".into(), rsx! { img { class: "smooth", src: "{shown}", alt: "" } })}
                }
            }
            div { class: "row",
                button { r#type: "button", class: "btn btn-s", onclick: move |_| onpicture.call(()),
                    Icon { svg: icon::IMAGE }
                    "Usar una imagen"
                }
            }
        }
    }
}

#[component]
fn Style(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let record = view.record.clone();
    let mut name = use_signal(|| record.name.clone());
    let mut flame = use_signal(|| record.flame);
    let mut land = use_signal(|| record.land);
    let mut look = use_signal(|| record.icon.clone());
    let group = use_signal(|| record.group.clone());
    let mut error = use_signal(|| None::<String>);
    // La que se ve, y la que falta guardar.
    let mut picture = use_signal(|| matches!(record.icon, Look::Picture(_)).then(|| pics::server_icon(&view.id, &record)));
    let mut fresh = use_signal(|| None::<Vec<u8>>);

    let choose = move |_| {
        spawn(async move {
            let endings = ["png", "jpg", "jpeg", "gif", "webp"];
            let Some(path) = pick::file("Elige una imagen", "Imágenes", &endings).await else { return };
            let work = async move {
                let raw = tokio::fs::read(path).await?;
                tokio::task::spawn_blocking(move || art::square(&raw, 64)).await?
            };
            let Some(square) = attempt(work).await else { return };
            picture.set(Some(pics::link("image/png", &square)));
            fresh.set(Some(square));
            look.set(Look::Picture(0));
        });
    };
    let save = move |e: Event<FormData>| {
        e.prevent_default();
        let work = || -> anyhow::Result<()> {
            engine().rename(&id, &name())?;
            engine().set_group(&id, &group())?;
            match (look(), fresh()) {
                (Look::Picture(_), Some(raw)) => engine().set_picture(&id, &raw)?,
                (Look::Picture(_), None) => {}
                (other, _) => engine().set_icon(&id, other)?,
            }
            engine().edit(&id, |r| (r.flame, r.land) = (flame(), land()))
        };
        match work() {
            Ok(()) => close(()),
            Err(e) => error.set(Some(engine::explain(&e))),
        }
    };
    rsx! {
        Dialog { title: "Nombre, aspecto y grupo", wide: true, onclose: close,
            form { class: "stack", onsubmit: save,
                div { class: "field",
                    label { r#for: "nombre-nuevo", "Nombre" }
                    input {
                        id: "nombre-nuevo",
                        class: "input",
                        maxlength: "32",
                        autocomplete: "off",
                        aria_invalid: error().is_some(),
                        value: "{name}",
                        oninput: move |e| {
                            error.set(None);
                            name.set(e.value());
                        },
                    }
                    if let Some(error) = error() {
                        p { class: "help", "data-error": "", role: "alert", "{error}" }
                    }
                }
                Looks { value: look, picture, flame: flame(), onpicture: choose }
                div { class: "field",
                    span { class: "label", "Fuego" }
                    Flames { value: flame(), onchange: move |new| flame.set(new) }
                }
                div { class: "field",
                    span { class: "label", "Paisaje" }
                    Lands { value: land(), flame: flame(), onchange: move |new| land.set(new) }
                }
                GroupField { value: group }
                div { class: "row row-end",
                    button { r#type: "button", class: "btn btn-quiet", onclick: move |_| close(()), "Cancelar" }
                    button { r#type: "submit", class: "btn btn-main", "Guardar" }
                }
            }
        }
    }
}

// ── Copiar, exportar y borrar ─────────────────────────────────

/// Lo que se dice antes de algo que necesita el servidor apagado.
fn off_first(view: &ServerView) -> Option<String> {
    let names: Vec<&str> = view.players.iter().map(words::who).collect();
    let out = if names.len() == 1 { "saldrá" } else { "saldrán" };
    view.phase.alive().then(|| match names.is_empty() {
        true => "Antes se guarda el mundo y se apaga.".into(),
        false => format!("Antes se guarda el mundo y se apaga: {} {out} del juego.", words::names(&names, 3)),
    })
}

async fn stop_first(id: &str) -> anyhow::Result<()> {
    let alive = engine().snapshot().servers.iter().any(|s| s.id == id && s.phase.alive());
    if alive { engine().stop(id).await } else { Ok(()) }
}

/// «Isla» → «Isla (copia)», sin pasarse de lo que cabe en un nombre.
fn copy_name(name: &str) -> String {
    let short: String = name.chars().take(24).collect();
    format!("{} (copia)", short.trim())
}

#[component]
fn Copy(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let mut name = use_signal(|| copy_name(&view.record.name));
    let mut world = use_signal(|| true);
    let busy = use_signal(|| false);
    let first = off_first(&view);
    rsx! {
        Dialog { title: "Hacer una copia", onclose: move |_| if !busy() { close(()) },
            form {
                class: "stack",
                onsubmit: move |e| {
                    e.prevent_default();
                    let (id, name, world) = (id.clone(), name(), world());
                    let work = async move {
                        stop_first(&id).await?;
                        engine().duplicate(&id, &name, world)
                    };
                    go(busy, work, |copy| {
                        close(());
                        open(Page::Server(copy));
                    });
                },
                div { class: "field",
                    label { r#for: "nombre-copia", "Nombre" }
                    input {
                        id: "nombre-copia",
                        class: "input",
                        maxlength: "32",
                        autocomplete: "off",
                        value: "{name}",
                        oninput: move |e| name.set(e.value()),
                    }
                }
                Switch { label: "Con el mundo", help: "Si no, la copia empieza con un mundo nuevo.", on: world(), onchange: move |on| world.set(on) }
                p { class: "small muted", "No pasan los amigos, porque cada código vale para un solo servidor. El permiso de operador solo lo conservas tú." }
                if let Some(first) = first.clone() {
                    p { class: "small muted", "{first}" }
                }
                div { class: "row row-end",
                    button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| close(()), "Cancelar" }
                    button { r#type: "submit", class: "btn btn-main", aria_busy: busy(), disabled: name().trim().is_empty(),
                        if busy() { "Copiando" Wait {} } else if first.is_some() { "Apagar y copiar" } else { "Copiar" }
                    }
                }
            }
        }
    }
}

#[component]
fn Export(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let mut world = use_signal(|| true);
    let mut saved = use_signal(|| None::<PathBuf>);
    let busy = use_signal(|| false);
    let first = off_first(&view);
    let title = view.record.name.clone();
    if let Some(path) = saved() {
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        return rsx! {
            Dialog { title: "Exportado", onclose: close,
                p { class: "muted", "Todo quedó en «{file}». Se puede importar en cualquier otro bonfire." }
                div { class: "row row-end",
                    button { r#type: "button", class: "btn btn-quiet", onclick: move |_| close(()), "Cerrar" }
                    button { r#type: "button", class: "btn btn-main", onclick: move |_| reveal(&path), Icon { svg: icon::FOLDER } "Mostrar el archivo" }
                }
            }
        };
    }
    let export = move |_| {
        let (id, name) = (id.clone(), format!("{}.zip", file_name(&title)));
        spawn(async move {
            let Some(path) = pick::save("Guardar el servidor", &name, "Servidor de bonfire", &["zip"]).await else { return };
            let (to, world) = (path.clone(), world());
            let work = async move {
                stop_first(&id).await?;
                engine().export(&id, &to, world).await
            };
            go(busy, work, move |()| saved.set(Some(path)));
        });
    };
    rsx! {
        Dialog { title: "Exportar «{view.record.name}»", onclose: move |_| if !busy() { close(()) },
            p { class: "muted", "Se guarda en un archivo, con sus ajustes y sus mods. No lleva a tus amigos, las contraseñas ni las listas de operadores, permitidos y vetados." }
            Switch { label: "Con el mundo", on: world(), locked: busy(), onchange: move |on| world.set(on) }
            if let Some(first) = first.clone() {
                p { class: "small muted", "{first}" }
            }
            if let Some(job) = view.job.clone().filter(|_| busy()) {
                Progress { job }
            }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| close(()), "Cancelar" }
                button { r#type: "button", class: "btn btn-main", aria_busy: busy(), onclick: export,
                    if busy() { "Exportando" Wait {} } else if first.is_some() { "Apagar y exportar" } else { "Exportar" }
                }
            }
        }
    }
}

#[component]
fn Delete(view: ServerView) -> Element {
    let id = use_hook(|| view.id.clone());
    let busy = use_signal(|| false);
    let copies = match view.backups.len() {
        0 => String::new(),
        1 => " y su copia".into(),
        n => format!(" y sus {n} copias"),
    };
    let going = if view.backups.is_empty() { "irá" } else { "irán" };
    let friends = if view.friends.is_empty() { "" } else { " Los códigos de tus amigos dejarán de funcionar." };
    rsx! {
        Confirm {
            title: "¿Borrar «{view.record.name}»?",
            text: "El mundo{copies} {going} a la papelera de tu PC.{friends}",
            action: "Borrar",
            doing: "Borrando",
            danger: true,
            busy: busy(),
            onaccept: move |_| {
                let id = id.clone();
                go(busy, async move { engine().delete(&id).await }, |()| {
                    close(());
                    open(Page::Home);
                });
            },
            onclose: close,
        }
    }
}

#[component]
fn Forget(id: u64, name: String, ended: bool) -> Element {
    let busy = use_signal(|| false);
    let now = if ended { "" } else { "Dejarás de estar conectado. " };
    rsx! {
        Confirm {
            title: "¿Quitar «{name}»?",
            text: "{now}Para volver, tu amigo te tendrá que dar otro código.",
            action: "Quitar",
            doing: "Quitando",
            danger: true,
            busy: busy(),
            onaccept: move |_| go(busy, async move { engine().forget(id).await }, |()| {
                close(());
                open(Page::Home);
            }),
            onclose: close,
        }
    }
}
