//! Los mods y plugins de un servidor: la lista de los que hay y la búsqueda de
//! otros nuevos.

use crate::shop::{About, Answer, Hits, KeyCard, Picked, SearchField, Sites, has_key, use_finding};
use crate::ui::{Dialog, Icon, Notice, Pic, Segments, Wait, attempt, check, go, icon, say};
use crate::{engine, pick, pics, words};
use dioxus::prelude::*;
use motor::addons::Addon;
use motor::profile::Addons as Rules;
use motor::providers::{Project, Provider, Upload, best};
use motor::{Phase, Results, ServerView};
use std::cmp::Reverse;

/// «mod» o «mods».
fn count(n: usize, rules: &Rules) -> String {
    format!("{n} {}{}", rules.one, if n == 1 { "" } else { "s" })
}

#[component]
pub fn Addons(view: ServerView) -> Element {
    let mut adding = use_signal(|| view.addons.is_empty());
    let record = &view.record;
    let rules = engine().game(&record.game).ok().and_then(|g| g.kind(&record.kind).ok()?.addons.clone());
    let Some(rules) = rules else { return rsx! {} };
    let have = if view.addons.is_empty() { "Instalados".into() } else { format!("Instalados ({})", view.addons.len()) };
    rsx! {
        Segments {
            label: rules.title.clone(),
            options: vec![("instalados".to_string(), have), ("otros".to_string(), "Añadir".to_string())],
            value: if adding() { "otros" } else { "instalados" },
            onchange: move |id: String| adding.set(id == "otros"),
        }
        if adding() {
            Search { view: view.clone(), rules }
        } else {
            Installed { view: view.clone(), rules, onadd: move |_| adding.set(true) }
        }
    }
}

// ── Los que hay ───────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Order {
    Name,
    Date,
    Site,
}

/// De quién es la página de un añadido, si se conoce.
fn site(addon: &Addon) -> &'static str {
    addon.record.as_ref().map_or("Sin reconocer", |r| r.provider.name())
}

fn sorted(mut list: Vec<Addon>, order: Order, text: &str) -> Vec<Addon> {
    let text = text.trim().to_lowercase();
    list.retain(|a| [a.title(), a.file.as_str(), a.author()].iter().any(|t| t.to_lowercase().contains(&text)));
    list.sort_by_cached_key(|a| a.title().to_lowercase());
    match order {
        Order::Name => {}
        Order::Date => list.sort_by_key(|a| Reverse(a.date())),
        Order::Site => list.sort_by_key(|a| (a.record.is_none(), site(a))),
    }
    list
}

#[component]
fn Installed(view: ServerView, rules: Rules, onadd: EventHandler<()>) -> Element {
    let id = use_hook(|| view.id.clone());
    let text = use_signal(String::new);
    let mut order = use_signal(|| Order::Name);
    let mut open = use_signal(|| None::<String>);
    let renewing = use_signal(|| false);
    let naming = use_signal(|| false);
    let mut renewed = use_signal(|| None::<Vec<String>>);
    if view.addons.is_empty() {
        return rsx! {
            div { class: "stack narrow",
                p { class: "muted", "Todavía no hay ninguno. Lo que añadas aparece aquí con su versión y su página." }
                div { class: "row",
                    button { class: "btn btn-main", onclick: move |_| onadd.call(()), Icon { svg: icon::PLUS } "Añadir {rules.title.to_lowercase()}" }
                }
            }
        };
    }
    let record = &view.record;
    let locked = view.phase.alive();
    let pack = record.pack.as_ref();
    let missing = engine().missing(&id);
    let unnamed = engine().unnamed(&id);
    let shared: Vec<&str> = record.addons.iter().filter(|a| a.friends).map(|a| a.title.as_str()).collect();
    let list = sorted(view.addons.to_vec(), order(), &text.read());
    let shown = open().and_then(|file| view.addons.iter().find(|a| a.file == file).cloned());
    let from_file = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            async move {
                let Some(path) = pick::file("Elige el archivo", "Archivos .jar", &["jar"]).await else { return };
                attempt(async move { engine().add_addon_file(&id, &path).await }).await;
            }
        }
    };
    let head = move |one: Order, label: &'static str, class: &'static str| {
        rsx! {
            th { class, scope: "col", aria_sort: if order() == one { if one == Order::Date { "descending" } else { "ascending" } },
                button { r#type: "button", onclick: move |_| order.set(one), "{label}" Icon { svg: icon::CHEVRON } }
            }
        }
    };
    let renew = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            renewed.set(None);
            go(renewing, async move { engine().update_addons(&id).await }, move |fresh| renewed.set(Some(fresh)));
        }
    };
    let name_them = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            go(naming, async move { engine().identify(&id).await }, |found| {
                if found == 0 {
                    say("Ninguno está publicado en los sitios que conozco.".into());
                }
            });
        }
    };
    rsx! {
        if !missing.is_empty() {
            Notice {
                bad: true,
                title: if missing.len() == 1 { format!("Falta un {} del modpack", rules.one) } else { format!("Faltan {} del modpack", count(missing.len(), &rules)) },
                text: if missing.len() == 1 {
                    "Su autor solo deja descargarlo desde su página. Cuando lo tengas, añádelo con «Desde un archivo»."
                } else {
                    "Sus autores solo dejan descargarlos desde su página. Cuando los tengas, añádelos con «Desde un archivo»."
                },
                ul { class: "missing",
                    for (name, page) in missing {
                        li { key: "{page}", a { class: "link", href: "{page}", "{name}" } }
                    }
                }
            }
        }
        if unnamed > 0 {
            Notice { text: "De {count(unnamed, &rules)} no se sabe de qué página salieron. Se puede averiguar por el contenido del archivo.",
                button { class: "btn btn-s", aria_busy: naming(), onclick: name_them,
                    if naming() { "Buscando" Wait {} } else { "Reconocerlos" }
                }
            }
        }
        if pack.is_none() && !shared.is_empty() {
            Notice { text: "Tus amigos también tienen que instalar {words::names(&shared, 4)}. Lo verán en su bonfire." }
        }
        div { class: "stack",
            div { class: "toolbar",
                SearchField { id: "filtrar", label: "Filtrar los instalados", placeholder: "Filtrar por nombre o autor", value: text }
                div { class: "row",
                    if pack.is_none() {
                        button { class: "btn", aria_busy: renewing(), disabled: locked, onclick: renew,
                            if renewing() { "Buscando" Wait {} } else { Icon { svg: icon::RELOAD } "Buscar versiones nuevas" }
                        }
                    }
                    button { class: "btn", onclick: from_file, Icon { svg: icon::FOLDER } "Desde un archivo" }
                }
            }
            p { class: "small muted", role: "status",
                if locked {
                    "Para cambiarlos, apaga antes el servidor."
                } else if let Some(pack) = pack {
                    "Son los de {words::pack(&pack.title, &pack.version)}. Las versiones las elige el autor del modpack."
                } else {
                    match renewed().as_deref() {
                        Some([]) => "No hay nada nuevo por ahora.".to_string(),
                        Some([one]) => format!("Se actualizó {one}."),
                        Some(all) => format!("Se actualizaron {}.", words::names(all, 3)),
                        None => String::new(),
                    }
                }
            }
            if list.is_empty() {
                p { class: "muted", "Ninguno coincide con «{text}»." }
            } else {
                table { class: "mods",
                    thead {
                        tr {
                            {head(Order::Name, "Nombre", "mod-name")}
                            th { class: "mod-version", scope: "col", "Versión" }
                            {head(Order::Date, "Última modificación", "mod-date")}
                            {head(Order::Site, "Proveedor", "mod-site")}
                            th { class: "mod-use", scope: "col", span { class: "hidden-text", "En uso" } }
                        }
                    }
                    tbody {
                        for addon in list {
                            Row { key: "{addon.file}", id: id.clone(), locked, version: record.version.clone(), addon, onopen: move |file| open.set(Some(file)) }
                        }
                    }
                }
            }
        }
        if let Some(addon) = shown {
            Sheet {
                id: id.clone(),
                addon: Some(addon.clone()),
                project: addon.record.as_ref().map(|r| r.project()),
                locked,
                fixed: pack.is_some(),
                rules: rules.clone(),
                onclose: move |_| open.set(None),
            }
        }
    }
}

/// El dibujo que trae el archivo o, si no trae, el de su página.
fn picture(server: &str, addon: &Addon) -> String {
    match &addon.info.icon {
        Some(_) => pics::addon(server, &addon.file),
        None => addon.record.as_ref().and_then(|r| r.icon.clone()).unwrap_or_default(),
    }
}

#[component]
fn Row(id: String, addon: Addon, locked: bool, version: String, onopen: EventHandler<String>) -> Element {
    let waiting = addon.record.as_ref().is_some_and(|r| r.waiting);
    let (title, file, other) = (addon.title().to_string(), addon.file.clone(), addon.file.clone());
    let src = picture(&id, &addon);
    rsx! {
        tr { "data-off": if !addon.enabled { "" },
            td { class: "mod-name",
                button { r#type: "button", class: "mod-open", onclick: move |_| onopen.call(file.clone()),
                    Pic { src }
                    strong { "{title}" }
                    span { if waiting { "Apagado: no se encontró para la {version}" } else { "{addon.summary()}" } }
                }
            }
            td { class: "mod-version nums", title: addon.version().unwrap_or_default(), {addon.version().unwrap_or("Sin indicar")} }
            td { class: "mod-date nums", {addon.date().map(words::date).unwrap_or_default()} }
            td { class: "mod-site", {site(&addon)} }
            td { class: "mod-use",
                input {
                    class: "switch",
                    r#type: "checkbox",
                    role: "switch",
                    aria_label: "Usar {title}",
                    title: if addon.enabled { "Apagarlo sin quitarlo" } else { "Volver a usarlo" },
                    checked: addon.enabled,
                    disabled: locked,
                    onchange: move |e| _ = check(engine().enable_addon(&id, &other, e.checked())),
                }
            }
        }
    }
}

// ── La ficha de uno ───────────────────────────────────────────

/// Lo que cuenta su página y qué versión poner. Sirve para los que ya están,
/// con `addon`, y para los que se encuentran al buscar.
#[component]
fn Sheet(
    id: String,
    addon: Option<Addon>,
    project: Option<Project>,
    locked: bool,
    /// Las versiones las manda el modpack.
    #[props(default)]
    fixed: bool,
    rules: Rules,
    onclose: EventHandler<()>,
) -> Element {
    let server = use_hook(|| Signal::new(id.clone()));
    let page = use_hook(|| Signal::new(project.clone()));
    let mut picked = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    let uploads = use_resource(move || async move {
        let (server, project) = (server(), page()?);
        attempt(async move { engine().uploads(&server, &project).await }).await
    });
    let current = addon.as_ref().and_then(|a| a.record.as_ref()).map(|r| r.upload.clone()).unwrap_or_default();
    let list = uploads().flatten().unwrap_or_default();
    let now = {
        let wanted = picked().unwrap_or_else(|| current.clone());
        list.iter().find(|u| u.id == wanted).or(best(&list)).cloned()
    };
    let title = addon.as_ref().map(|a| a.title().to_string()).or(project.as_ref().map(|p| p.title.clone())).unwrap_or_default();
    let author =
        addon.as_ref().map(|a| a.author().to_string()).or(project.as_ref().map(|p| p.author.clone())).unwrap_or_default();
    let from = project.as_ref().map_or("Sin reconocer", |p| p.provider.name());
    let about = if author.is_empty() { from.to_string() } else { format!("De {author}, en {from}") };
    let src = match (&addon, &project) {
        (Some(a), _) => picture(&id, a),
        (None, Some(p)) => p.icon.clone().unwrap_or_default(),
        _ => String::new(),
    };
    let same = now.as_ref().is_some_and(|u| u.id == current);
    let by_hand = now.as_ref().is_some_and(|u| u.file.is_none());
    let file = addon.as_ref().map(|a| a.file.clone());
    let put = {
        let (now, file) = (now.clone(), file.clone());
        move |_| {
            let (Some(upload), Some(project)) = (now.clone(), page()) else { return };
            let (title, id) = (project.title.clone(), server());
            match file.clone() {
                Some(file) => {
                    go(busy, async move { engine().switch_addon(&id, &file, &upload).await }, move |()| onclose.call(()))
                }
                None => go(busy, async move { engine().add_addon(&id, &project, Some(&upload)).await }, move |more| {
                    onclose.call(());
                    // Que ya está se ve en la lista. Que trajo compañía, no.
                    match more {
                        0 => {}
                        1 => say(format!("{title} ya está en tu servidor, con otro que necesita.")),
                        n => say(format!("{title} ya está en tu servidor, con otros {n} que necesita.")),
                    }
                }),
            }
        }
    };
    let remove = {
        let file = file.clone().unwrap_or_default();
        move |_| {
            if check(engine().remove_addon(&server(), &file)).is_some() {
                onclose.call(());
            }
        }
    };
    let needed = addon.as_ref().and_then(|a| a.record.as_ref()).is_some_and(|r| r.dependency);
    let friends = project.as_ref().is_some_and(|p| p.friends);
    rsx! {
        Dialog { title, wide: true, onclose: move |_| if !busy() { onclose.call(()) },
            Picked { src, title: about, about: match (needed, friends) {
                (true, _) => format!("Lo necesita otro {}.", rules.one),
                (_, true) => "Tus amigos también tienen que instalarlo.".into(),
                _ => "Basta con tenerlo en el servidor.".to_string(),
            } }
            div { class: "sheet-page", tabindex: "0", role: "region", aria_label: "Descripción",
                if let Some(project) = page() {
                    About { project }
                } else if let Some(addon) = &addon {
                    div { class: "prose selectable",
                        p { if addon.summary().is_empty() { "Su archivo no trae descripción." } else { "{addon.summary()}" } }
                        p { class: "small muted", "{addon.file}" }
                    }
                }
            }
            if project.is_some() && !fixed {
                div { class: "field",
                    label { r#for: "version-mod", "Versión" }
                    select {
                        id: "version-mod",
                        class: "select",
                        aria_describedby: "version-mod-ayuda",
                        disabled: list.is_empty() || busy(),
                        onchange: move |e| picked.set(Some(e.value())),
                        if list.is_empty() {
                            option { if uploads().is_none() { "Buscando versiones" } else { "No hay ninguna para este servidor" } }
                        }
                        for one in &list {
                            option { key: "{one.id}", value: "{one.id}", selected: Some(&one.id) == now.as_ref().map(|u| &u.id),
                                {upload_label(one, &current)}
                            }
                        }
                    }
                    p { id: "version-mod-ayuda", class: "help",
                        if by_hand {
                            "Su autor solo deja descargarla desde su página. Después, añádela con «Desde un archivo»."
                        } else if locked && file.is_some() {
                            "Para cambiarla, apaga antes el servidor."
                        }
                    }
                }
            }
            div { class: "row row-end",
                if file.is_some() {
                    button { r#type: "button", class: "btn btn-danger", disabled: locked || busy(), onclick: remove, Icon { svg: icon::TRASH } "Quitar" }
                }
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| onclose.call(()), "Cerrar" }
                if project.is_some() && !fixed {
                    button {
                        r#type: "button",
                        class: "btn btn-main",
                        aria_busy: busy(),
                        disabled: now.is_none() || same || by_hand || (locked && file.is_some()),
                        onclick: put,
                        if busy() {
                            "Descargando"
                            Wait {}
                        } else if file.is_some() {
                            "Cambiar de versión"
                        } else {
                            "Añadir"
                        }
                    }
                }
            }
        }
    }
}

fn upload_label(upload: &Upload, current: &str) -> String {
    let date = upload.date.map(|at| format!(", {}", words::date(at))).unwrap_or_default();
    let testing = if upload.testing { " (de prueba)" } else { "" };
    let here = if upload.id == current { ", la que tienes" } else { "" };
    format!("{}{testing}{date}{here}", upload.name)
}

// ── Buscar ────────────────────────────────────────────────────

#[component]
fn Search(view: ServerView, rules: Rules) -> Element {
    let id = use_hook(|| Signal::new(view.id.clone()));
    let sites = use_hook(|| engine().sites(&id.peek()));
    let mut one = use_signal(|| None::<Provider>);
    let text = use_signal(String::new);
    let mut open = use_signal(|| None::<Project>);
    let all = use_hook(|| Signal::new(sites.clone()));
    let finding = use_finding(
        move || (one(), text().trim().to_string()),
        move |(site, text), page| -> Answer {
            Box::pin(async move {
                let ready = |s: &Provider| *s != Provider::CurseForge || engine().has_curseforge();
                let sites: Vec<Provider> = match site {
                    Some(site) => vec![site],
                    None => all.peek().iter().copied().filter(ready).collect(),
                };
                match engine().search_addons(&id(), &sites, &text, page).await {
                    Ok(results) => results,
                    Err(e) => Results {
                        failed: vec![(sites.first().copied().unwrap_or_default(), format!("{e:#}"))],
                        ..Results::default()
                    },
                }
            })
        },
    );
    let record = &view.record;
    let ready = !matches!(view.phase, Phase::Installing | Phase::NotInstalled(_));
    let keyless = sites.contains(&Provider::CurseForge) && !has_key();
    let installed = view.record.clone();
    let shown = open();
    rsx! {
        div { class: "stack",
            div { class: "toolbar",
                SearchField { id: "buscar", label: "Buscar {rules.title.to_lowercase()} para la {record.version}", placeholder: "Nombre o para qué sirve, en inglés", value: text }
                Sites { sites: sites.clone(), all: true, value: one(), onchange: move |site| one.set(site) }
            }
            if keyless && one() == Some(Provider::CurseForge) {
                KeyCard { onready: move |_| finding.again.call(()) }
            } else {
                if keyless && one().is_none() {
                    p { class: "small muted",
                        "Aquí no sale lo de CurseForge, que pide una clave. "
                        button { r#type: "button", class: "link", onclick: move |_| one.set(Some(Provider::CurseForge)), "Poner la mía" }
                    }
                }
                Hits {
                    finding,
                    nothing: "Ninguno coincide con «{text}» en la {record.version}. Prueba con otra palabra.",
                    have: move |project: Project| installed.addons.iter().any(|a| a.is(&project)),
                    onpick: move |project| open.set(Some(project)),
                }
            }
            p { class: "small muted", "Son obra de otras personas: añade solo los que conozcas o tengan muchas descargas." }
        }
        if let Some(project) = shown {
            Sheet {
                id: id(),
                addon: view.addons.iter().find(|a| a.record.as_ref().is_some_and(|r| r.is(&project))).cloned(),
                project: Some(project),
                locked: view.phase.alive() && ready,
                fixed: false,
                rules: rules.clone(),
                onclose: move |_| open.set(None),
            }
        }
    }
}
