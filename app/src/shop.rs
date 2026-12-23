//! Searching Modrinth and Hangar: what mods and modpacks share.

use crate::ui::{Icon, Link, Pic, Retry, Segments, Wait, attempt, icon};
use crate::{engine, words};
use dioxus::core::Task;
use dioxus::prelude::*;
use engine::Results;
use engine::providers::{Project, Provider, Sort};
use engine::text::Block;
use i18n::{mark, t, tr};
use std::pin::Pin;
use std::time::Duration;
use tokio::time::sleep;

pub type Answer = Pin<Box<dyn Future<Output = Results>>>;

/// A search that runs by itself when typing stops and can bring more.
#[derive(Clone, Copy, PartialEq)]
pub struct Finding {
    pub found: Signal<Vec<Project>>,
    pub more: Signal<bool>,
    pub failed: Signal<Vec<(Provider, String)>>,
    pub busy: Signal<bool>,
    /// The last page requested. The first one is zero.
    tried: Signal<usize>,
    pub next: Callback<()>,
    /// Requests the failed one again.
    again: Callback<()>,
}

/// `query` is what is searched for and `ask` does the asking, page by page. While the new results
/// arrive, the previous ones stay visible.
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
                // Something new may have been uploaded between one page and the next.
                let new: Vec<Project> = got.found.into_iter().filter(|p| !found.peek().iter().any(|f| same(f, p))).collect();
                found.write().extend(new);
            }
            // If nothing arrived, "See more" is still there and asks for the same one.
            if at == 0 || !nothing {
                page.set(at);
                more.set(got.more);
            }
            failed.set(got.failed);
            busy.set(false);
        })));
    };
    use_effect(move || run(query(), 0, Duration::from_millis(300)));
    // What is borrowed is released before `run`, which writes to those same signals.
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

/// Which site to search. `None` is all of them.
#[component]
pub fn Sites(
    sites: Vec<Provider>,
    #[props(default)] all: bool,
    value: Option<Provider>,
    onchange: EventHandler<Option<Provider>>,
) -> Element {
    let mut options: Vec<(String, String)> = sites.iter().map(|s| (s.name().into(), s.name().into())).collect();
    if all {
        options.insert(0, (String::new(), t!("All").into()));
    }
    rsx! {
        Segments {
            label: t!("Where to search"),
            options,
            value: value.map_or("", Provider::name),
            onchange: move |name: String| onchange.call(Provider::ALL.into_iter().find(|p| p.name() == name)),
        }
    }
}

const SORTS: [(Sort, &str, &str); 5] = [
    (Sort::Relevance, "relevance", mark!("By relevance")),
    (Sort::Popularity, "popularity", mark!("By popularity")),
    (Sort::Downloads, "downloads", mark!("By downloads")),
    (Sort::Updated, "updated", mark!("Recently updated")),
    (Sort::Newest, "published", mark!("Recently published")),
];

/// What order they come in.
#[component]
pub fn SortBy(value: Signal<Sort>) -> Element {
    rsx! {
        select {
            class: "select",
            aria_label: t!("Sort"),
            onchange: move |e| {
                if let Some(new) = SORTS.iter().find(|s| s.1 == e.value()) {
                    value.set(new.0);
                }
            },
            for (sort, id, label) in SORTS {
                option { key: "{id}", value: "{id}", selected: sort == value(), {tr(label)} }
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

/// What was found, with what failed and the button to keep searching.
#[component]
pub fn Hits(finding: Finding, nothing: String, have: Callback<Project, bool>, onpick: EventHandler<Project>) -> Element {
    let list = finding.found.read();
    let busy = (finding.busy)();
    let first = (finding.tried)() == 0;
    let failed = (finding.failed)();
    let why = failed.iter().map(|(site, why)| format!("{}: {why}", site.name())).collect::<Vec<_>>().join(" ");
    // Where the view was: at the top when starting, and next to "See more" when continuing.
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
                    {t!("Searching")}
                    " "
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
                        if busy { {t!("Searching")} Wait {} } else { {t!("See more")} }
                    }
                }
            }
        }
    }
}

#[component]
fn Hit(project: Project, have: bool, onpick: EventHandler<()>) -> Element {
    let updated = project.updated.map(|at| t!("Updated: {date}", date = words::date(at)));
    rsx! {
        button { r#type: "button", class: "hit", onclick: move |_| onpick.call(()),
            Pic { src: project.icon.clone().unwrap_or_default() }
            span { class: "hit-text",
                strong { "{project.title}" }
                span { class: "hit-about", "{project.summary}" }
                span { class: "hit-facts nums", {t!("{downloads}, by {author}", downloads = words::downloads(project.downloads), author = project.author)} }
            }
            span { class: "hit-side nums",
                span { if have { {t!("Added")} } else { "{project.provider.name()}" } }
                if let Some(updated) = updated {
                    span { "{updated}" }
                }
            }
        }
    }
}

/// Header of what was chosen.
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

/// What its page says, summarized, and how to get there.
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
                p { class: "muted", role: "status", {t!("Reading its page")} " " Wait {} }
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
                Link { page, {t!("Its page on {name}", name = project().provider.name())} }
            }
            for (name, url) in links {
                Link { key: "{url}", page: url.clone(), "{name}" }
            }
        }
    }
}
