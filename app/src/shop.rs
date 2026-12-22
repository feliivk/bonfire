//! Buscar en Modrinth, CurseForge y Hangar: lo que comparten los mods y los
//! modpacks.

use crate::ui::{Icon, Pic, Segments, Wait, attempt, go, icon};
use crate::{engine, words};
use dioxus::core::Task;
use dioxus::prelude::*;
use motor::Results;
use motor::providers::{Project, Provider};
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
    pub next: Callback<()>,
    pub again: Callback<()>,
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
    let mut task = use_signal(|| None::<Task>);
    let mut run = move |query: Q, at: usize, wait: Duration| {
        if let Some(old) = task.take() {
            old.cancel();
        }
        busy.set(true);
        task.set(Some(spawn(async move {
            sleep(wait).await;
            let got = ask(query, at).await;
            if at == 0 {
                found.set(got.found);
            } else {
                // Entre una página y otra pueden haber subido algo nuevo.
                let new: Vec<Project> = got.found.into_iter().filter(|p| !found.peek().iter().any(|f| same(f, p))).collect();
                found.write().extend(new);
            }
            page.set(at);
            more.set(got.more);
            failed.set(got.failed);
            busy.set(false);
        })));
    };
    use_effect(move || run(query(), 0, Duration::from_millis(300)));
    let next = use_callback(move |()| run(query.peek().clone(), *page.peek() + 1, Duration::ZERO));
    let again = use_callback(move |()| run(query.peek().clone(), 0, Duration::ZERO));
    Finding { found, more, failed, busy, next, again }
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
    rsx! {
        for (site, why) in (finding.failed)() {
            p { key: "{site.name()}", class: "small muted", role: "alert", "{site.name()}: {why}" }
        }
        if list.is_empty() {
            p { class: "muted", role: "status",
                if busy {
                    "Buscando "
                    Wait {}
                } else if (finding.failed)().is_empty() {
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

/// Pide la clave de CurseForge, que es de cada persona.
/// Si hay clave de CurseForge guardada. Avisa a lo que esté a la vista cuando
/// cambia.
static KEY: GlobalSignal<bool> = Signal::global(|| engine().has_curseforge());

pub fn has_key() -> bool {
    KEY()
}

/// Borra la clave de este PC.
pub fn forget_key(busy: Signal<bool>) {
    go(busy, async { engine().set_curseforge(None).await }, |()| *KEY.write() = false);
}

#[component]
pub fn KeyCard(onready: EventHandler<()>) -> Element {
    let mut key = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    rsx! {
        form {
            class: "key",
            onsubmit: move |e| {
                e.prevent_default();
                if busy() {
                    return;
                }
                busy.set(true);
                error.set(None);
                let text = key();
                spawn(async move {
                    let done = engine().set_curseforge(Some(&text)).await;
                    busy.set(false);
                    match done {
                        Ok(()) => {
                            key.set(String::new());
                            *KEY.write() = true;
                            onready.call(());
                        }
                        Err(e) => error.set(Some(format!("{e:#}"))),
                    }
                });
            },
            div { class: "field",
                label { r#for: "clave", "Tu clave de CurseForge" }
                div { class: "order",
                    input {
                        id: "clave",
                        class: "input mono",
                        r#type: "password",
                        autocomplete: "off",
                        spellcheck: "false",
                        aria_invalid: error().is_some(),
                        aria_describedby: "clave-ayuda",
                        value: "{key}",
                        oninput: move |e| {
                            error.set(None);
                            key.set(e.value());
                        },
                    }
                    button { r#type: "submit", class: "btn", aria_busy: busy(), disabled: key().trim().is_empty(),
                        if busy() { "Probando" Wait {} } else { "Guardar" }
                    }
                }
                if let Some(why) = error() {
                    p { class: "help", "data-error": "", role: "alert", "{why}" }
                }
                p { id: "clave-ayuda", class: "help",
                    "CurseForge solo deja buscar con una clave personal. Se pide en "
                    a { class: "link", href: "https://console.curseforge.com", "su consola" }
                    " y se pega aquí una sola vez: queda guardada en este PC."
                }
            }
        }
    }
}
