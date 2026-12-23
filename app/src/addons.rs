//! Los mods y plugins de un servidor: la lista de los que hay, la búsqueda de
//! otros nuevos y los que llegan a Descargas.

use crate::import::EVERY;
use crate::kit::KitButton;
use crate::renew::{Follow, Next, Undo, Versions};
use crate::server::leads;
use crate::shop::{About, Answer, Hits, Picked, SearchField, Sites, SortBy, use_finding};
use crate::ui::{Dialog, Icon, Notice, Pic, Retry, Segments, Wait, again, attempt, browse, check, go, icon, say, turn};
use crate::{engine, pick, pics, words};
use dioxus::prelude::*;
use engine::addons::Addon;
use engine::profile::Addons as Rules;
use engine::providers::{Project, Provider, Query, Sort, Upload, best};
use engine::{Arrival, Arrived, Phase, Results, ServerView, Whose};
use std::cmp::Reverse;
use std::path::PathBuf;
use tokio::time::sleep;

/// «mod» o «mods».
fn count(n: usize, rules: &Rules) -> String {
    format!("{n} {}{}", rules.one, if n == 1 { "" } else { "s" })
}

#[component]
pub fn Addons(view: ServerView) -> Element {
    let mut adding = use_signal(|| view.addons.is_empty());
    let mut wanted = use_signal(String::new);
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
        Fresh { id: view.id.clone(), locked: view.phase.alive(), all: adding() }
        if adding() {
            Search { view: view.clone(), rules, text: wanted }
        } else {
            Installed {
                view: view.clone(),
                rules,
                onadd: move |name: String| {
                    wanted.set(name);
                    adding.set(true);
                },
            }
        }
    }
}

// ── Los que acaban de llegar ──────────────────────────────────

/// Hay páginas que solo dejan descargar con el navegador. Lo que llegue de ellas
/// a Descargas se pone con un clic. Sin `all`, solo lo que actualiza a otro.
#[component]
fn Fresh(id: String, locked: bool, all: bool) -> Element {
    let id = use_hook(|| Signal::new(id));
    let mut seen = use_signal(Vec::<Arrival>::new);
    let putting = use_signal(|| false);
    use_future(move || async move {
        loop {
            let now = engine().arrived_addons(&id.peek()).await.list;
            if *seen.peek() != now {
                seen.set(now);
            }
            sleep(EVERY).await;
        }
    });
    let put = move |files: Vec<PathBuf>| {
        let (id, done) = (id(), files.clone());
        let work = async move {
            for file in files {
                engine().add_addon_file(&id, &file).await?;
            }
            Ok(())
        };
        go(putting, work, move |()| seen.write().retain(|a| !done.contains(&a.path)));
    };
    let list: Vec<Arrival> = seen().into_iter().filter(|a| all || matches!(a.what, Arrived::Addon(_, Some(_)))).collect();
    let ready: Vec<PathBuf> =
        list.iter().filter(|a| !locked || matches!(a.what, Arrived::Addon(_, None))).map(|a| a.path.clone()).collect();
    if list.is_empty() {
        return rsx! {};
    }
    rsx! {
        section { class: "stack",
            div { class: "row row-apart",
                h3 { "Recién descargados" }
                if ready.len() > 1 {
                    button { class: "btn btn-s", aria_busy: putting(), onclick: move |_| put(ready.clone()),
                        if putting() { "Añadiendo" Wait {} } else { "Añadir los {ready.len()}" }
                    }
                }
            }
            ul { class: "list",
                for one in list {
                    if let Arrived::Addon(info, old) = one.what.clone() {
                        li { key: "{one.path.display()}",
                            div { class: "hit",
                                Pic { src: pics::arrived(&words::file(&one.path)) }
                                span { class: "hit-text",
                                    strong { {info.name.clone().unwrap_or(words::file(&one.path))} }
                                    span { class: "hit-about", "{info.summary}" }
                                    span { class: "hit-facts nums", {info.version.clone().unwrap_or(words::file(&one.path))} }
                                }
                                button {
                                    class: "btn btn-s",
                                    aria_busy: putting(),
                                    disabled: locked && old.is_some(),
                                    title: if locked && old.is_some() { "Para cambiarlo, apaga antes el servidor" },
                                    onclick: { let path = one.path.clone(); move |_| put(vec![path.clone()]) },
                                    if old.is_some() { "Actualizar" } else { "Añadir" }
                                }
                            }
                        }
                    }
                }
            }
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
fn Installed(view: ServerView, rules: Rules, onadd: EventHandler<String>) -> Element {
    let id = use_hook(|| view.id.clone());
    let text = use_signal(String::new);
    let mut order = use_signal(|| Order::Name);
    let mut open = use_signal(|| None::<String>);
    let renewing = use_signal(|| false);
    let naming = use_signal(|| false);
    let mut renewed = use_signal(|| None::<Vec<String>>);
    let mut whole = use_signal(|| None::<Next>);
    if view.addons.is_empty() {
        return rsx! {
            div { class: "stack narrow",
                p { class: "muted", "Todavía no hay ninguno. Lo que añadas aparece aquí con su versión y su página." }
                div { class: "row",
                    button {
                        class: if leads(&view.phase) { "btn" } else { "btn btn-main" },
                        onclick: move |_| onadd.call(String::new()),
                        Icon { svg: icon::PLUS }
                        "Añadir {rules.title.to_lowercase()}"
                    }
                }
            }
        };
    }
    let record = &view.record;
    let locked = view.phase.alive();
    let pack = record.pack.as_ref();
    let lacking = engine().lacking(&id);
    let unnamed = engine().unnamed(&id);
    let outside = view.addons.iter().any(|a| a.record.as_ref().is_some_and(|r| !r.provider.inside()));
    let shared: Vec<&str> = view.addons.iter().filter(|a| a.for_friends()).map(|a| a.title()).collect();
    let list = sorted(view.addons.to_vec(), order(), &text.read());
    let shown = open().and_then(|file| view.addons.iter().find(|a| a.file == file).cloned());
    // Al quitarlo, su hoja se va con él y no llega a decir que se cerró: si volviera a
    // estar, se abriría sola.
    let gone = open().is_some() && shown.is_none();
    use_effect(use_reactive!(|gone| {
        if gone {
            open.set(None);
        }
    }));
    // Un modpack los cambia todos a la vez; un mod solo se añade.
    let packs = rules.project_type == "mod";
    let from_file = {
        let (id, game) = (id.clone(), record.game.clone());
        move |_| {
            let (id, game) = (id.clone(), game.clone());
            async move {
                let (label, ends): (_, &[&str]) =
                    if packs { ("Mods y modpacks", &["jar", "zip", "mrpack"]) } else { ("Archivos .jar", &["jar"]) };
                let Some(path) = pick::file("Elige el archivo", label, ends).await else { return };
                if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jar")) {
                    attempt(async move { engine().add_addon_file(&id, &path).await }).await;
                    return;
                }
                let name = words::file(&path);
                if let Some(found) = attempt(async move { engine().look(&game, &path).await }).await {
                    whole.set(Some(Next::file(&found, name)));
                }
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
                    say("No están en Modrinth ni entre los de tus otros launchers.".into());
                }
            });
        }
    };
    rsx! {
        if !lacking.is_empty() {
            Notice {
                bad: true,
                title: if lacking.len() == 1 { format!("Falta un {} que otro necesita", rules.one) } else { format!("Faltan {} que otros necesitan", count(lacking.len(), &rules)) },
                text: "Sin eso, el servidor puede no encender.",
                ul { class: "missing",
                    for (name, who) in lacking {
                        li { key: "{name}",
                            button { r#type: "button", class: "link", onclick: { let name = name.clone(); move |_| onadd.call(name.clone()) }, "{name}" }
                            if who.len() == 1 { ", lo pide " } else { ", lo piden " }
                            {words::names(&who, 2)}
                        }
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
            Notice { text: "Para jugar también hay que instalar {words::names(&shared, 4)}. Tus amigos lo verán en su bonfire.",
                if engine().has_kit(&id) { KitButton { whose: Whose::Own(id.clone()) } }
            }
        }
        if let Some(pack) = pack.cloned() {
            Follow { view: view.clone(), pack }
        }
        if let Some(before) = record.before.clone() {
            Undo { view: view.clone(), before }
        }
        div { class: "stack",
            div { class: "toolbar",
                SearchField { id: "filtrar", label: "Filtrar los instalados", placeholder: "Filtrar por nombre o autor", value: text }
                div { class: "row",
                    if view.addons.iter().any(|a| !record.of_pack(&a.file)) {
                        button { class: "btn", aria_busy: renewing(), disabled: locked, onclick: renew,
                            if renewing() { "Buscando" Wait {} } else { Icon { svg: icon::RELOAD } "Buscar versiones nuevas" }
                        }
                    }
                    button { class: "btn", title: if packs { "Un mod, o un modpack entero" }, onclick: from_file, Icon { svg: icon::FOLDER } "Desde un archivo" }
                }
            }
            p { class: "small muted", role: "status",
                if locked {
                    "Para cambiarlos, apaga antes el servidor."
                } else {
                    match renewed().as_deref() {
                        Some([]) => "No hay nada nuevo por ahora.".to_string(),
                        Some([one]) => format!("Se actualizó {one}."),
                        Some(all) => format!("Se actualizaron {}.", words::names(all, 3)),
                        None => String::new(),
                    }
                    if outside && renewed().is_some() { " Los de CurseForge se actualizan desde su página." }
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
                fixed: record.of_pack(&addon.file),
                rules: rules.clone(),
                onclose: move |_| open.set(None),
            }
        }
        if let Some(first) = whole() {
            Versions { view: view.clone(), first, onclose: move |()| whole.set(None) }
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
    let known = addon.record.as_ref();
    let about = match (known.is_some_and(|r| r.waiting), !addon.enabled && known.is_some_and(|r| r.for_players)) {
        (true, _) => format!("Apagado: no se encontró para la {version}"),
        (_, true) => "Apagado: solo sirve para jugar".into(),
        _ => addon.summary().to_string(),
    };
    let (title, file, other) = (addon.title().to_string(), addon.file.clone(), addon.file.clone());
    let src = picture(&id, &addon);
    rsx! {
        tr { "data-off": if !addon.enabled { "" },
            td { class: "mod-name",
                button { r#type: "button", class: "mod-open", onclick: move |_| onopen.call(file.clone()),
                    Pic { src }
                    strong { "{title}" }
                    span { "{about}" }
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
                    onclick: move |e| turn(&e, || _ = check(engine().enable_addon(&id, &other, !addon.enabled))),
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
    let page = use_hook(|| {
        let mut project = project.clone();
        // Los que apuntó otro launcher no traen descripción: vale la del archivo.
        if let (Some(page), Some(addon)) = (project.as_mut().filter(|p| p.summary.is_empty()), &addon) {
            page.summary = addon.summary().into();
        }
        Signal::new(project)
    });
    let mut picked = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    // Hay sitios que solo enseñan sus versiones en un navegador.
    let outside = project.as_ref().is_some_and(|p| !p.provider.inside());
    let choose = project.is_some() && !fixed && !outside;
    let uploads = use_resource(move || async move {
        let (server, project) = (server(), page().filter(|p| p.provider.inside())?);
        attempt(async move { engine().uploads(&server, &project).await }).await
    });
    let current = addon.as_ref().and_then(|a| a.record.as_ref()).map(|r| r.upload.clone()).unwrap_or_default();
    let list = uploads().flatten().unwrap_or_default();
    let failed = matches!(uploads(), Some(None));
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
            let (id, file) = (server(), file.clone());
            go(busy, async move { engine().remove_addon(&id, &file).await }, move |()| onclose.call(()));
        }
    };
    let needed = addon.as_ref().and_then(|a| a.record.as_ref()).is_some_and(|r| r.dependency);
    // Sin su página, lo único que se sabe es lo que dice su archivo.
    let alone = addon.as_ref().filter(|a| a.record.is_none() && project.is_none());
    let friends = alone.map_or_else(|| project.as_ref().is_some_and(|p| p.friends), |a| a.info.for_players());
    let friends = match (friends, alone) {
        (true, Some(_)) => "No se encontró su página. Por si acaso, cuenta con que tus amigos también lo tienen que instalar.",
        (true, None) => "Tus amigos también tienen que instalarlo.",
        (false, _) => "Basta con tenerlo en el servidor.",
    };
    rsx! {
        Dialog { title, wide: true, onclose: move |_| if !busy() { onclose.call(()) },
            Picked { src, title: about, about: if needed { format!("Lo necesita otro {}.", rules.one) } else { friends.to_string() } }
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
            if outside && !fixed {
                p { class: "small muted", "Para ponerlo al día, descarga la versión nueva desde su página: aparecerá en esta pestaña." }
            }
            if choose {
                div { class: "field",
                    label { r#for: "version-mod", "Versión" }
                    select {
                        id: "version-mod",
                        class: "select",
                        aria_describedby: "version-mod-ayuda",
                        disabled: list.is_empty() || busy(),
                        onchange: move |e| picked.set(Some(e.value())),
                        if list.is_empty() {
                            option {
                                if failed {
                                    "No se pudieron consultar"
                                } else if uploads().is_none() {
                                    "Buscando versiones"
                                } else {
                                    "No hay ninguna para este servidor"
                                }
                            }
                        }
                        for one in &list {
                            option { key: "{one.id}", value: "{one.id}", selected: Some(&one.id) == now.as_ref().map(|u| &u.id),
                                {upload_label(one, &current)}
                            }
                        }
                    }
                    p { id: "version-mod-ayuda", class: "help",
                        if by_hand {
                            "Su autor solo deja descargarla desde su página. Cuando la tengas, aparecerá en esta pestaña."
                        } else if locked && file.is_some() {
                            "Para cambiarla, apaga antes el servidor."
                        }
                    }
                    if failed {
                        Retry { text: "Revisa tu conexión a internet.", onretry: move |()| again(uploads) }
                    }
                }
            }
            div { class: "row row-end",
                if file.is_some() {
                    button { r#type: "button", class: "btn btn-danger", disabled: locked || busy(), onclick: remove, Icon { svg: icon::TRASH } "Quitar" }
                }
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| onclose.call(()), "Cerrar" }
                if choose {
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
fn Search(view: ServerView, rules: Rules, text: Signal<String>) -> Element {
    let id = use_hook(|| Signal::new(view.id.clone()));
    let sites = use_hook(|| engine().sites(&id.peek()));
    let mut one = use_signal(|| None::<Provider>);
    let sort = use_signal(Sort::default);
    let mut open = use_signal(|| None::<Project>);
    let all = use_hook(|| Signal::new(sites.clone()));
    let finding = use_finding(
        move || (one(), text().trim().to_string(), sort()),
        move |(site, text, sort), page| -> Answer {
            Box::pin(async move {
                let sites: Vec<Provider> = site.map_or_else(|| all.peek().clone(), |site| vec![site]);
                match engine().search_addons(&id(), &sites, Query { text: &text, sort, page }).await {
                    Ok(results) => results,
                    Err(e) => Results {
                        failed: vec![(sites.first().copied().unwrap_or_default(), engine::explain(&e))],
                        ..Results::default()
                    },
                }
            })
        },
    );
    let record = &view.record;
    let ready = !matches!(view.phase, Phase::Installing | Phase::NotInstalled(_));
    // CurseForge no contesta a los programas: se busca en su página.
    let outside = engine().curseforge(&id.peek(), &text.read(), sort());
    let installed = view.record.clone();
    let shown = open();
    rsx! {
        div { class: "stack",
            div { class: "toolbar",
                SearchField { id: "buscar", label: "Buscar {rules.title.to_lowercase()} para la {record.version}", placeholder: "Nombre o para qué sirve, en inglés", value: text }
                div { class: "row",
                    if sites.len() > 1 {
                        Sites { sites: sites.clone(), all: true, value: one(), onchange: move |site| one.set(site) }
                    }
                    SortBy { value: sort }
                    if let Some(page) = outside {
                        button { r#type: "button", class: "btn", title: "Se abre en tu navegador. Lo que descargues aparece aquí.", onclick: move |_| browse(&page),
                            "Buscar en CurseForge"
                            Icon { svg: icon::LINK }
                        }
                    }
                }
            }
            Hits {
                finding,
                nothing: "Ninguno coincide con «{text}» en la {record.version}. Prueba con otra palabra.",
                have: move |project: Project| installed.addons.iter().any(|a| a.is(&project)),
                onpick: move |project| open.set(Some(project)),
            }
            p { class: "small muted",
                "Son obra de otras personas: añade solo los que conozcas o tengan muchas descargas. "
                "Lo que descargues de CurseForge con tu navegador aparece en esta pestaña para añadirlo."
            }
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
