//! A server with a modpack: it is picked from the list and the version published by its author is
//! installed. CurseForge can only be viewed from a browser, so its files are downloaded there and
//! recognized here.

use crate::create::{Basics, Draft, Extras, Summary};
use crate::import::{Downloads, Here, Instances};
use crate::shop::{About, Answer, Hits, Picked, SearchField, Sites, SortBy, use_finding};
use crate::ui::{Icon, Retry, Wait, again, attempt, browse, icon};
use crate::{engine, words};
use dioxus::prelude::*;
use engine::providers::{PAGE, Project, Provider, Query, Sort, Upload, best, curseforge_packs};
use engine::version::Version;
use engine::{Found, NewWay, Results};
use i18n::t;

/// The sites that publish modpacks.
const SITES: [Provider; 2] = [Provider::CurseForge, Provider::Modrinth];

#[component]
pub fn Pack(draft: Draft, here: Here, onpick: EventHandler<Found>) -> Element {
    let mut site = use_signal(|| SITES[0]);
    let mut chosen = use_signal(|| None::<Project>);
    // Here so they stay set when coming back from one or switching sites.
    let (text, sort) = (use_signal(String::new), use_signal(Sort::default));
    if let Some(project) = chosen() {
        return rsx! { Chosen { draft, project, onback: move |_| chosen.set(None) } };
    }
    rsx! {
        div { class: "stack narrow",
            Sites { sites: SITES.to_vec(), value: site(), onchange: move |new: Option<Provider>| site.set(new.unwrap_or(site())) }
            if site().inside() {
                Published {
                    draft,
                    site: site(),
                    text,
                    sort,
                    onpick: move |project: Project| {
                        draft.suggest(&project.title);
                        chosen.set(Some(project));
                    },
                }
            } else {
                Outside { text, sort }
                Downloads { draft, onpick }
                Instances { draft, here, onpick }
            }
        }
    }
}

/// Searching a site that answers programs.
#[component]
fn Published(
    draft: Draft,
    site: ReadSignal<Provider>,
    text: Signal<String>,
    sort: Signal<Sort>,
    onpick: EventHandler<Project>,
) -> Element {
    let game = draft.game;
    let finding = use_finding(
        move || (site(), text().trim().to_string(), sort()),
        move |(site, text, sort), page| -> Answer {
            Box::pin(async move {
                match engine().search_packs(&game.id, site, Query { text: &text, sort, page }).await {
                    Ok(found) => Results { more: found.len() >= PAGE, found, failed: vec![] },
                    Err(e) => Results { failed: vec![(site, engine::explain(&e))], ..Results::default() },
                }
            })
        },
    );
    rsx! {
        div { class: "toolbar",
            SearchField { id: "search", label: t!("Search for a modpack"), placeholder: t!("Name of the modpack"), value: text }
            SortBy { value: sort }
        }
        Hits {
            finding,
            nothing: t!("No modpack is called that. Try another word, or the other site."),
            have: |_| false,
            onpick,
        }
    }
}

/// Searching CurseForge with the browser.
#[component]
fn Outside(text: Signal<String>, sort: Signal<Sort>) -> Element {
    rsx! {
        form {
            class: "toolbar",
            onsubmit: move |e| {
                e.prevent_default();
                browse(&curseforge_packs(&text.peek(), *sort.peek()));
            },
            SearchField { id: "search", label: t!("Search for a modpack"), placeholder: t!("Name of the modpack"), value: text }
            div { class: "row",
                SortBy { value: sort }
                button { r#type: "submit", class: "btn btn-main", {t!("Search on CurseForge")} Icon { svg: icon::LINK } }
            }
        }
        p { class: "muted",
            {t!("Opens in your browser. On the modpack's page go to Files, scroll down to Additional Files and download its “Server Pack”: it will show up here.")}
        }
    }
}

/// Which Minecraft it is for. If it works with several, the newest is used.
pub fn plays_on(upload: &Upload) -> Option<&String> {
    upload.games.iter().max_by_key(|v| Version::parse(v))
}

/// What is seen in the version list: "4.2.0, for 1.20.1".
pub fn upload_label(upload: &Upload) -> String {
    let name = &upload.name;
    let label = plays_on(upload).map_or(name.clone(), |game| t!("{name}, for {game}"));
    if upload.testing { words::testing(&label) } else { label }
}

#[component]
fn Chosen(draft: Draft, project: ReadSignal<Project>, onback: EventHandler<()>) -> Element {
    let mut picked = use_signal(|| None::<String>);
    let uploads = use_resource(move || {
        let project = project();
        attempt(async move { engine().pack_uploads(&project).await })
    });
    let upload = use_memo(move || {
        let list = uploads().flatten()?;
        list.iter().find(|u| Some(&u.id) == picked().as_ref()).or(best(&list)).cloned()
    });
    let list = uploads().flatten().unwrap_or_default();
    let failed = matches!(uploads(), Some(None));
    let now = upload();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        draft.send(true, false, true, || Some(NewWay::Pack { project: project(), upload: upload()? }));
    };
    let about = project();
    rsx! {
        form { class: "create", onsubmit: submit, novalidate: true,
            div { class: "form",
                div { class: "stack",
                    Picked {
                        src: about.icon.clone().unwrap_or_default(),
                        title: about.title.clone(),
                        about: t!("By {author}, on {name}", author = about.author, name = about.provider.name()),
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| onback.call(()), {t!("Choose another")} }
                    }
                    div { class: "field",
                        label { r#for: "version", {t!("Modpack version")} }
                        select {
                            id: "version",
                            class: "select",
                            aria_describedby: "version-help",
                            disabled: list.is_empty(),
                            onchange: move |e| picked.set(Some(e.value())),
                            if list.is_empty() {
                                option {
                                    if failed {
                                        {t!("Couldn't look them up")}
                                    } else if uploads().is_none() {
                                        {t!("Looking for versions")}
                                    } else {
                                        {t!("There are none that can be installed")}
                                    }
                                }
                            }
                            for one in &list {
                                option { key: "{one.id}", value: "{one.id}", selected: Some(&one.id) == now.as_ref().map(|u| &u.id),
                                    {upload_label(one)}
                                }
                            }
                        }
                        p { id: "version-help", class: "help", {t!("Your friends have to play with the same one.")} }
                        if failed {
                            Retry { text: t!("Check your internet connection."), onretry: move |()| again(uploads) }
                        }
                    }
                }
                Basics { draft }
                Extras { draft, heavy: true }
                section { class: "stack",
                    h2 { {t!("What it has")} }
                    About { project }
                }
            }
            Summary { draft, title: "{about.title}", heavy: true, action: t!("Create server"), locked: now.is_none(),
                if let Some(upload) = &now {
                    if let Some(game) = plays_on(upload) {
                        dt { "{draft.game.name}" }
                        dd { "{game}" }
                    }
                    if let Some(date) = upload.date {
                        dt { {t!("Published")} }
                        dd { {words::date(date)} }
                    }
                } else if uploads().is_none() {
                    dt { {t!("Version")} }
                    dd { Wait {} }
                }
            }
        }
    }
}
