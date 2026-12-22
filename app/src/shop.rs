//! Buscar en Modrinth y Hangar: lo que comparten los mods y los modpacks.

use crate::ui::{Icon, Pic, Retry, Segments, Wait, attempt, icon};
use crate::{engine, words};
use dioxus::core::Task;
use dioxus::prelude::*;
use motor::Results;
use motor::providers::{Project, Provider, Sort};
use motor::text::Block;
use std::pin::Pin;
use std::time::Duration;
use tokio::time::sleep;

pub type Answer = Pin<Box<dyn Future<Output = Results>>>;

/// Una búsqueda que se hace sola al dejar de escribir y que puede traer más.
#[derive(Clone, Copy, PartialEq)]
pub struct Finding {
    pub found: Signal<Vec<Project>>,
    pub more: Signal<bool>,
    pub failed: Signal<Vec<(Provider, String)>>,
    pub busy: Signal<bool>,
    /// La última página que se pidió. La primera es la cero.
    tried: Signal<usize>,
    pub next: Callback<()>,
    /// Pide otra vez la que falló.
    again: Callback<()>,
}

/// `query` es lo que se busca y `ask` quien pregunta, por páginas. Mientras
/// llega lo nuevo se sigue viendo lo anterior.
pub fn use_finding<Q: Clone + PartialEq + 'static>(
    query: impl Fn() -> Q + 'static,
    ask: impl Fn(Q, usize) -> Answer + Copy + 'static,
) -> Finding {
    let query = use_memo(query);
    let mut found = use_signal(Vec::<Project>::new);
    let mut more = use_signal(|| false);
    let mut failed = use_signal(Vec::new);
    let mut busy = use_signal(|| true);
    let mut page = use_signal(|| 0);
    let mut tried = use_signal(|| 0);
    let mut task = use_signal(|| None::<Task>);
    let mut run = move |query: Q, at: usize, wait: Duration| {
        if let Some(old) = task.take() {
            old.cancel();
        }
        busy.set(true);
        tried.set(at);
        task.set(Some(spawn(async move {
            sleep(wait).await;
            let got = ask(query, at).await;
            let nothing = got.found.is_empty() && !got.failed.is_empty();
            if at == 0 {
                found.set(got.found);
            } else {
                // Entre una página y otra pueden haber subido algo nuevo.
                let new: Vec<Project> = got.found.into_iter().filter(|p| !found.peek().iter().any(|f| same(f, p))).collect();
                found.write().extend(new);
            }
            // Si no llegó nada, «Ver más» sigue ahí y pide la misma.
            if at == 0 || !nothing {
                page.set(at);
                more.set(got.more);
            }
            failed.set(got.failed);
            busy.set(false);
        })));
    };
    use_effect(move || run(query(), 0, Duration::from_millis(300)));
    // Lo prestado se suelta antes de `run`, que escribe en esas mismas señales.
    let mut ask_for = move |at: usize| {
        let query = query.peek().clone();
        run(query, at, Duration::ZERO);
    };
    let next = use_callback(move |()| {
        let at = *page.peek() + 1;
        ask_for(at);
    });
    let again = use_callback(move |()| {
        let at = *tried.peek();
        ask_for(at);
    });
    Finding { found, more, failed, busy, tried, next, again }
}

fn same(a: &Project, b: &Project) -> bool {
    a.provider == b.provider && a.id == b.id
}

/// De qué sitio se busca. `None` es de todos.
#[component]
pub fn Sites(
    sites: Vec<Provider>,
    #[props(default)] all: bool,
    value: Option<Provider>,
    onchange: EventHandler<Option<Provider>>,
) -> Element {
    let mut options: Vec<(String, String)> = sites.iter().map(|s| (s.name().into(), s.name().into())).collect();
    if all {
        options.insert(0, (String::new(), "Todos".into()));
    }
    rsx! {
        Segments {
            label: "Dónde buscar",
            options,
            value: value.map_or("", Provider::name),
            onchange: move |name: String| onchange.call(Provider::ALL.into_iter().find(|p| p.name() == name)),
        }
    }
}

const SORTS: [(Sort, &str, &str); 5] = [
    (Sort::Relevance, "relevancia", "Por relevancia"),
    (Sort::Popularity, "popularidad", "Por popularidad"),
    (Sort::Downloads, "descargas", "Por descargas"),
    (Sort::Updated, "actualizados", "Recién actualizados"),
    (Sort::Newest, "publicados", "Recién publicados"),
];

/// En qué orden salen.
#[component]
pub fn SortBy(value: Signal<Sort>) -> Element {
    rsx! {
        select {
            class: "select",
            aria_label: "Ordenar",
            onchange: move |e| {
                if let Some(new) = SORTS.iter().find(|s| s.1 == e.value()) {
                    value.set(new.0);
                }
            },
            for (sort, id, label) in SORTS {
                option { key: "{id}", value: "{id}", selected: sort == value(), "{label}" }
            }
        }
    }
}

#[component]
pub fn SearchField(id: String, label: String, placeholder: String, value: Signal<String>) -> Element {
    rsx! {
        div { class: "field search",
            label { class: "hidden-text", r#for: "{id}", "{label}" }
            Icon { svg: icon::SEARCH }
            input {
                id: "{id}",
                class: "input",
                r#type: "search",
                autocomplete: "off",
                spellcheck: "false",
                placeholder: "{placeholder}",
                value: "{value}",
                oninput: move |e| value.set(e.value()),
            }
        }
    }
}

/// Lo encontrado, con lo que falló y el botón de seguir buscando.
#[component]
pub fn Hits(finding: Finding, nothing: String, have: Callback<Project, bool>, onpick: EventHandler<Project>) -> Element {
    let list = finding.found.read();
    let busy = (finding.busy)();
    let first = (finding.tried)() == 0;
    let failed = (finding.failed)();
    let why = failed.iter().map(|(site, why)| format!("{}: {why}", site.name())).collect::<Vec<_>>().join(" ");
    // Donde se estaba mirando: arriba al empezar, y junto a «Ver más» al seguir.
    let trouble = rsx! {
        if !why.is_empty() && !busy {
            div { role: "alert", Retry { text: why, onretry: move |()| finding.again.call(()) } }
        }
    };
    rsx! {
        if first {
            {trouble.clone()}
        }
        if list.is_empty() {
            p { class: "muted", role: "status",
                if busy {
                    "Buscando "
                    Wait {}
                } else if failed.is_empty() {
                    "{nothing}"
                }
            }
        } else {
            ul { class: "list hits", aria_busy: busy,
                for project in list.iter().cloned() {
                    li { key: "{project.provider.name()}-{project.id}",
                        Hit { have: have.call(project.clone()), project: project.clone(), onpick: move |_| onpick.call(project.clone()) }
                    }
                }
            }
            if !first {
                {trouble}
            }
            if (finding.more)() {
                div { class: "row",
                    button { r#type: "button", class: "btn", aria_busy: busy, onclick: move |_| finding.next.call(()),
                        if busy { "Buscando" Wait {} } else { "Ver más" }
                    }
                }
            }
        }
    }
}

#[component]
fn Hit(project: Project, have: bool, onpick: EventHandler<()>) -> Element {
    let updated = project.updated.map(|at| format!("Actualizado: {}", words::date(at)));
    rsx! {
        button { r#type: "button", class: "hit", onclick: move |_| onpick.call(()),
            Pic { src: project.icon.clone().unwrap_or_default() }
            span { class: "hit-text",
                strong { "{project.title}" }
                span { class: "hit-about", "{project.summary}" }
                span { class: "hit-facts nums", "{words::downloads(project.downloads)}, de {project.author}" }
            }
            span { class: "hit-side nums",
                span { if have { "Añadido" } else { "{project.provider.name()}" } }
                if let Some(updated) = updated {
                    span { "{updated}" }
                }
            }
        }
    }
}

/// Cabecera de lo que se eligió.
#[component]
pub fn Picked(src: String, title: String, about: String, #[props(default)] pixels: bool, children: Element) -> Element {
    rsx! {
        div { class: "picked",
            Pic { src, pixels }
            div {
                h3 { "{title}" }
                p { class: "small muted", title: "{about}", "{about}" }
            }
            {children}
        }
    }
}

/// Lo que cuenta su página, resumido, y cómo llegar a ella.
#[component]
pub fn About(project: ReadSignal<Project>) -> Element {
    let detail = use_resource(move || {
        let project = project();
        attempt(async move { engine().detail(&project).await })
    });
    let known = detail().flatten();
    let is_item = |b: &Block| matches!(b, Block::Item(_));
    let body = known.as_ref().map(|d| d.body.clone()).unwrap_or_default();
    let links = known.map(|d| d.links).unwrap_or_default();
    let page = project().page;
    rsx! {
        div { class: "prose selectable",
            if detail().is_none() {
                p { class: "muted", role: "status", "Leyendo su página " Wait {} }
            } else if body.is_empty() {
                p { "{project().summary}" }
            }
            for (i, part) in body.chunk_by(|a, b| is_item(a) && is_item(b)).enumerate() {
                if is_item(&part[0]) {
                    ul { key: "{i}",
                        for (j, block) in part.iter().enumerate() {
                            if let Block::Item(text) = block {
                                li { key: "{j}", "{text}" }
                            }
                        }
                    }
                } else if let Block::Title(text) = &part[0] {
                    h3 { key: "{i}", "{text}" }
                } else if let Block::Text(text) = &part[0] {
                    p { key: "{i}", "{text}" }
                }
            }
        }
        div { class: "row",
            if !page.is_empty() {
                a { class: "link", href: "{page}", "Su página en {project().provider.name()}" }
            }
            for (name, url) in links {
                a { key: "{url}", class: "link", href: "{url}", "{name}" }
            }
        }
    }
}
