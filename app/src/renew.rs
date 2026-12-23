//! El modpack de un servidor: cuál es, cómo pasarlo a otra versión sin perder el
//! mundo y cómo volver a la de antes.

use crate::backups::{Anyway, or_why};
use crate::import::{EVERY, warning};
use crate::packs::{plays_on, upload_label};
use crate::shop::Picked;
use crate::ui::{Confirm, Dialog, Icon, Notice, Pic, Progress, Retry, Wait, again, attempt, browse, go, icon, say};
use crate::{engine, pick, pics, words};
use chrono::{Local, TimeDelta};
use dioxus::prelude::*;
use engine::providers::{Upload, best};
use engine::{Arrivals, Arrived, Before, Found, PackChange, PackFrom, PackInfo, ServerView, UNDO_DAYS, pack_order};
use std::cmp::Ordering;
use std::path::PathBuf;
use tokio::time::sleep;

/// Una versión a la que se puede pasar.
#[derive(Clone, PartialEq)]
pub struct Next {
    version: String,
    /// Para qué Minecraft es, si se sabe.
    game: String,
    /// De dónde sale.
    place: String,
    picture: String,
    pixels: bool,
    from: PackFrom,
    /// Lo que conviene saber de quien lo hizo.
    warning: Option<&'static str>,
}

impl Next {
    pub fn file(found: &Found, place: String) -> Next {
        Next {
            version: found.pack_version(),
            game: found.version.clone(),
            place,
            picture: found.icon.as_ref().map(|raw| pics::link("image/png", raw)).unwrap_or_default(),
            pixels: found.icon.as_deref().is_some_and(pics::tiny),
            from: PackFrom::File(found.path.clone()),
            warning: warning(found),
        }
    }

    fn upload(upload: Upload, pack: &PackInfo) -> Next {
        Next {
            version: upload.name.clone(),
            game: plays_on(&upload).cloned().unwrap_or_default(),
            place: upload.date.map(|d| format!("Publicada {}", words::on_day(d))).unwrap_or_default(),
            picture: pack.icon.clone().unwrap_or_default(),
            pixels: false,
            from: PackFrom::Upload(upload),
            warning: None,
        }
    }
}

/// «la v3.4», o algo que se entienda si no se sabe cuál es.
fn that(version: &str, unknown: &str) -> String {
    if version.is_empty() { unknown.into() } else { format!("la {version}") }
}

/// Las instancias de este PC que juegan con ese modpack.
fn use_mine(game: String, pack: Option<PackInfo>) -> Resource<Vec<Found>> {
    use_resource(use_reactive!(|(game, pack)| async move {
        let Some(pack) = pack else { return vec![] };
        let mut all = engine().instances(&game).await;
        all.retain(|found| found.pack.as_ref().is_some_and(|other| other.is(&pack)));
        all
    }))
}

/// De qué modpack son los mods, y si hace falta cambiarlo.
#[component]
pub fn Follow(view: ServerView, pack: PackInfo) -> Element {
    // Abierta y sin elegir, o con una ya elegida.
    let mut open = use_signal(|| None::<Option<Next>>);
    let mine = use_mine(view.record.game.clone(), Some(pack.clone()));
    let locked = view.phase.alive();
    let order = |found: &Found| pack_order(&found.pack_version(), &pack.version);
    let differs = |found: &Found| !found.pack_version().is_empty() && order(found) != Some(Ordering::Equal);
    let other = mine.read().as_ref().filter(|all| all.iter().all(differs)).and_then(|all| all.first().cloned());
    // Volver atrás el servidor para que coincida casi nunca es lo que se quiere.
    let behind = other.as_ref().and_then(order) == Some(Ordering::Less);
    let other = other.map(|found| Next::file(&found, words::shorten(&found.name, 32)));
    let now = if pack.version.is_empty() {
        "y de este servidor no se sabe cuál".to_string()
    } else {
        format!("y este servidor, la {}", pack.version)
    };
    let enter = if behind { "Para entrar, actualiza tu instancia." } else { "Para entrar tienen que ser la misma." };
    // Lo de CurseForge no trae dibujo, pero la instancia de este PC sí.
    let own = mine.read().as_ref().and_then(|all| all.first()?.icon.clone());
    let picture = pack.icon.clone().or(own.as_ref().map(|raw| pics::link("image/png", raw))).unwrap_or_default();
    rsx! {
        Picked {
            src: picture,
            pixels: pack.icon.is_none() && own.as_deref().is_some_and(pics::tiny),
            title: words::pack(&pack.title, &pack.version),
            about: "Modpack de {pack.provider.name()}. Los mods los elige su autor.",
            button { r#type: "button", class: "btn", disabled: locked, title: if locked { "Apaga antes el servidor" }, onclick: move |_| open.set(Some(None)),
                Icon { svg: icon::RELOAD }
                "Cambiar de versión"
            }
        }
        if let Some(next) = other {
            Notice {
                title: if pack.version.is_empty() { "Puede que juegues con otra versión" } else { "Juegas con otra versión" },
                text: "Tu instancia «{next.place}» tiene la {next.version} {now}. {enter}",
                if !behind {
                    button { r#type: "button", class: "btn btn-s", disabled: locked, title: if locked { "Apaga antes el servidor" },
                        onclick: { let next = next.clone(); move |_| open.set(Some(Some(next.clone()))) },
                        "Pasar a la {next.version}"
                    }
                }
            }
        }
        if let Some(first) = open() {
            Versions { view: view.clone(), first, onclose: move |()| open.set(None) }
        }
    }
}

#[derive(Clone, PartialEq)]
enum Step {
    Ask,
    /// No se pudo guardar lo de ahora, y por qué.
    Anyway(String),
}

/// Volver a la versión de antes, mientras se guarde. También sirve si no se sabe
/// de qué modpack son los mods.
#[component]
pub fn Undo(view: ServerView, before: Before) -> Element {
    let mut asking = use_signal(|| None::<Step>);
    let undoing = use_signal(|| false);
    let id = use_hook(|| Signal::new(view.id.clone()));
    let locked = view.phase.alive();
    // Con la hora a la vista se reconoce el cambio aunque haya habido varios.
    let when = words::when(before.at, Local::now().naive_local());
    let until = words::on_day(before.at + TimeDelta::days(UNDO_DAYS));
    let text = format!(
        "Vuelven los mods y el mundo como estaban antes del cambio ({when}). El mundo de ahora se guarda antes en una copia."
    );
    let undo = use_callback(move |anyway: bool| {
        let id = id();
        let work = async move {
            let done = or_why(engine().undo_pack(&id, anyway).await)?;
            // Al terminar ya no hay nada que deshacer y esto se quita de la vista.
            if let Ok(Some(folder)) = &done {
                say(format!("Lo que había no se borró: está en «{}», en la carpeta del servidor.", words::file(folder)));
            }
            Ok(done)
        };
        go(undoing, work, move |done| asking.set(done.err().map(Step::Anyway)));
    });
    rsx! {
        Notice { text: "Antes tenía {that(&before.version, \"otra versión\")}. Hasta {until} puedes volver, con el mundo de entonces.",
            button { r#type: "button", class: "btn btn-s", disabled: locked, title: if locked { "Apaga antes el servidor" }, onclick: move |_| asking.set(Some(Step::Ask)),
                Icon { svg: icon::UNDO }
                "Volver"
            }
        }
        match asking() {
            None => rsx! {},
            Some(Step::Ask) => rsx! {
                Confirm {
                    title: "¿Volver a {that(&before.version, \"la de antes\")}?",
                    text,
                    action: "Volver",
                    doing: "Volviendo",
                    busy: undoing(),
                    onaccept: move |()| undo(false),
                    onclose: move |()| asking.set(None),
                }
            },
            Some(Step::Anyway(why)) => rsx! {
                Anyway { why, busy: undoing(), onaccept: move |()| undo(true), onclose: move |()| asking.set(None) }
            },
        }
    }
}

/// Elegir otra versión, confirmarla y ver qué cambió.
#[component]
pub fn Versions(view: ServerView, #[props(default)] first: Option<Next>, onclose: EventHandler<()>) -> Element {
    let mut chosen = use_signal(|| first);
    let mut done = use_signal(|| None::<PackChange>);
    let busy = use_signal(|| false);
    let id = use_hook(|| view.id.clone());
    let name = view.record.pack.as_ref().map(|p| p.title.clone());
    // Una función propia, y la misma en los tres: para Dioxus son un solo diálogo, y al pasar de
    // uno a otro cambia a quién llama `onclose`. Con el que llega de fuera acabaría llamándose a sí mismo.
    let close = move |()| {
        if !busy() {
            onclose.call(());
        }
    };
    if let Some(change) = done() {
        let title = match change.version.as_str() {
            "" => "Ya tiene la otra versión".into(),
            version => format!("Ya tiene la {version}"),
        };
        return rsx! { Dialog { title, onclose: close, Changed { change, onclose: close } } };
    }
    let Some(next) = chosen() else {
        let title = format!("Otra versión de {}", name.as_deref().unwrap_or("los mods"));
        return rsx! {
            Dialog { title, onclose: close,
                Choices { view, onpick: move |next| chosen.set(Some(next)) }
                div { class: "row row-end",
                    button { r#type: "button", class: "btn btn-quiet", onclick: move |_| close(()), "Cancelar" }
                }
            }
        };
    };
    let change = {
        let (id, from) = (id.clone(), next.from.clone());
        move |_| {
            let (id, from) = (id.clone(), from.clone());
            go(busy, async move { engine().change_pack(&id, from).await }, move |change| done.set(Some(change)));
        }
    };
    let version = that(&next.version, "esa versión");
    let moves = !next.game.is_empty() && next.game != view.record.version;
    rsx! {
        Dialog { title: "¿Pasar a {version}?", onclose: close,
            Picked { src: next.picture.clone(), pixels: next.pixels, title: words::pack(name.as_deref().unwrap_or("Modpack"), &next.version), about: next.place.clone(),
                button { r#type: "button", class: "btn btn-s", disabled: busy(), onclick: move |_| chosen.set(None), "Elegir otra" }
            }
            ul { class: "news",
                li { "Cambian los mods y su configuración." }
                if moves {
                    li { "Pasa de Minecraft {view.record.version} a {next.game}. Los mods que añadiste tú quedan apagados, porque son para la de antes." }
                    li { "Se quedan el mundo, los ajustes y tus amigos." }
                } else {
                    li { "Se quedan el mundo, los ajustes, tus amigos y los mods que añadiste tú." }
                }
                li { "Antes se guarda una copia, y durante {UNDO_DAYS} días puedes volver." }
            }
            p { class: "muted", "Tus amigos también tienen que pasar a {version} para entrar." }
            if let Some(warning) = next.warning {
                p { class: "muted", "{warning}" }
            }
            if let Some(job) = view.job.clone().filter(|_| busy()) {
                Progress { job }
            }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| close(()), "Cancelar" }
                button { r#type: "button", class: "btn btn-main", aria_busy: busy(), onclick: change,
                    if busy() { "Cambiando" Wait {} } else { "Pasar a {version}" }
                }
            }
        }
    }
}

/// Las versiones que ya están en este PC y las que publica su página.
#[component]
fn Choices(view: ServerView, onpick: EventHandler<Next>) -> Element {
    let game = use_hook(|| view.record.game.clone());
    let pack = view.record.pack.clone();
    let mine = use_mine(game.clone(), pack.clone());
    let looking = use_signal(|| false);
    let mut seen = use_signal(Arrivals::default);
    use_future({
        let game = game.clone();
        move || {
            let game = game.clone();
            async move {
                loop {
                    let now = engine().arrivals(&game).await;
                    if *seen.peek() != now {
                        seen.set(now);
                    }
                    sleep(EVERY).await;
                }
            }
        }
    });
    let same = |found: &Found| found.pack.as_ref().is_none_or(|p| pack.as_ref().is_none_or(|own| own.is(p)));
    let arrived: Vec<Next> = seen()
        .list
        .iter()
        .filter_map(|one| match &one.what {
            Arrived::Server(found) if found.mods > 0 && same(found) => Some(Next::file(found, words::file(&one.path))),
            _ => None,
        })
        .collect();
    let mine: Vec<Next> =
        mine.read().iter().flatten().map(|found| Next::file(found, "Tu instancia «{}»".replace("{}", &found.name))).collect();
    let look = move |_| {
        let game = game.clone();
        async move {
            let Some(path) = pick::file("Elige el archivo", "Modpacks y paquetes para servidores", &["zip", "mrpack"]).await
            else {
                return;
            };
            let name = words::file(&path);
            go(looking, look_at(game, path), move |found| onpick.call(Next::file(&found, name)));
        }
    };
    let now = pack.as_ref().map(|p| p.version.clone()).unwrap_or_default();
    let page = pack.as_ref().and_then(|p| p.provider.pack_page(&p.slug));
    let outside = pack.as_ref().is_none_or(|p| !p.provider.inside());
    rsx! {
        if let Some(pack) = pack.clone().filter(|p| p.provider.inside()) {
            Published { pack, onpick }
        }
        if !mine.is_empty() || !arrived.is_empty() {
            ul { class: "list hits",
                for next in mine.into_iter().chain(arrived) {
                    li { key: "{next.place}", Row { current: !now.is_empty() && next.version == now, next, onpick } }
                }
            }
        }
        if outside {
            p { class: "muted",
                "En la página del modpack entra en Files, baja hasta Additional Files y descarga su «Server Pack»: aparecerá aquí."
                if seen().busy { " Tu navegador está descargando algo " Wait {} }
            }
        }
        div { class: "row",
            if let Some(page) = page.filter(|_| outside) {
                button { r#type: "button", class: "btn", onclick: move |_| browse(&page), Icon { svg: icon::LINK } "Abrir su página" }
            }
            button { r#type: "button", class: "btn", aria_busy: looking(), onclick: look,
                if looking() { "Mirando" Wait {} } else { Icon { svg: icon::FOLDER } "Elegir un archivo" }
            }
        }
    }
}

async fn look_at(game: String, path: PathBuf) -> anyhow::Result<Found> {
    engine().look(&game, &path).await
}

#[component]
fn Row(next: Next, current: bool, onpick: EventHandler<Next>) -> Element {
    let title = if next.version.is_empty() { "Versión sin indicar".to_string() } else { next.version.clone() };
    rsx! {
        button { r#type: "button", class: "hit", onclick: { let next = next.clone(); move |_| onpick.call(next.clone()) },
            Pic { src: next.picture.clone(), pixels: next.pixels, svg: icon::ARCHIVE }
            span { class: "hit-text",
                strong { "{title}" }
                span { class: "hit-facts", title: "{next.place}", "{next.place}" }
            }
            if current {
                span { class: "hit-side", span { "La de ahora" } }
            }
        }
    }
}

/// Las que se pueden descargar desde aquí.
#[component]
fn Published(pack: PackInfo, onpick: EventHandler<Next>) -> Element {
    let mut picked = use_signal(|| None::<String>);
    let site = pack.provider.name();
    let now = pack.upload.clone();
    let uploads = use_resource({
        let pack = pack.clone();
        move || {
            let pack = pack.clone();
            attempt(async move { engine().pack_versions(&pack).await })
        }
    });
    let list = uploads().flatten().unwrap_or_default();
    let failed = matches!(uploads(), Some(None));
    let chosen = list.iter().find(|u| Some(&u.id) == picked().as_ref()).or(best(&list)).cloned();
    let id = chosen.as_ref().map(|u| u.id.clone());
    let same = id.as_ref() == Some(&now);
    rsx! {
        div { class: "field",
            label { r#for: "version-modpack", "Publicadas en {site}" }
            div { class: "toolbar",
                select {
                    id: "version-modpack",
                    class: "select",
                    disabled: list.is_empty(),
                    onchange: move |e| picked.set(Some(e.value())),
                    if list.is_empty() {
                        option {
                            if failed {
                                "No se pudieron consultar"
                            } else if uploads().is_none() {
                                "Buscando versiones"
                            } else {
                                "No hay ninguna"
                            }
                        }
                    }
                    for one in &list {
                        option { key: "{one.id}", value: "{one.id}", selected: Some(&one.id) == id.as_ref(),
                            {upload_label(one)}
                            if one.id == now { ", la de ahora" }
                        }
                    }
                }
                button { r#type: "button", class: "btn btn-main", disabled: chosen.is_none() || same,
                    onclick: move |_| if let Some(upload) = chosen.clone() { onpick.call(Next::upload(upload, &pack)) },
                    "Elegir"
                }
            }
            if same {
                p { class: "help", "Es la que ya tiene." }
            }
            if failed {
                Retry { text: "Revisa tu conexión a internet.", onretry: move |()| again(uploads) }
            }
        }
    }
}

/// «12 actualizados, 3 nuevos y 1 menos».
fn counted(change: &PackChange) -> String {
    let one = |n: usize, single: &str, many: &str| (n > 0).then(|| format!("{n} {}", if n == 1 { single } else { many }));
    let all: Vec<String> = [
        one(change.updated.len(), "actualizado", "actualizados"),
        one(change.added.len(), "nuevo", "nuevos"),
        one(change.removed.len(), "menos", "menos"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if all.is_empty() {
        "Los mods son los mismos. Solo se puso al día su configuración.".into()
    } else {
        format!("Mods: {}.", words::names(&all, 3))
    }
}

#[component]
fn Changed(change: PackChange, onclose: EventHandler<()>) -> Element {
    let lists = [("Actualizados", &change.updated), ("Nuevos", &change.added), ("Ya no están", &change.removed)];
    rsx! {
        p { {counted(&change)} }
        for (name, mods) in lists {
            if !mods.is_empty() {
                details { key: "{name}",
                    summary { "{name}" }
                    ul { class: "missing",
                        for (at, one) in mods.iter().enumerate() {
                            li { key: "{at}", "{one}" }
                        }
                    }
                }
            }
        }
        if !change.kept.is_empty() {
            p { class: "muted",
                "Los que añadiste tú siguen ahí: {words::names(&change.kept, 4)}."
                if change.waiting { " Están apagados, porque son para el Minecraft de antes." }
            }
        }
        div { class: "row row-end",
            button { r#type: "button", class: "btn btn-main", onclick: move |_| onclose.call(()), "Entendido" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuenta_los_cambios() {
        let list = |n: usize| (0..n).map(|i| i.to_string()).collect::<Vec<_>>();
        let change = |updated, added, removed| PackChange {
            updated: list(updated),
            added: list(added),
            removed: list(removed),
            ..PackChange::default()
        };
        assert_eq!(counted(&change(12, 3, 1)), "Mods: 12 actualizados, 3 nuevos y 1 menos.");
        assert_eq!(counted(&change(1, 0, 0)), "Mods: 1 actualizado.");
        assert!(counted(&change(0, 0, 0)).contains("los mismos"));
    }
}
