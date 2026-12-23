//! Un servidor con un modpack: se elige de la lista y se instala la versión
//! publicada por su autor. CurseForge solo se deja mirar desde un navegador, así
//! que lo suyo se descarga allí y aquí se reconoce.

use crate::create::{Basics, Draft, Extras, Summary};
use crate::import::{Downloads, Here, Instances};
use crate::shop::{About, Answer, Hits, Picked, SearchField, Sites, SortBy, use_finding};
use crate::ui::{Icon, Retry, Wait, again, attempt, browse, icon};
use crate::{engine, words};
use dioxus::prelude::*;
use engine::providers::{PAGE, Project, Provider, Query, Sort, Upload, best, curseforge_packs};
use engine::version::Version;
use engine::{Found, NewWay, Results};

/// Los sitios que publican modpacks.
const SITES: [Provider; 2] = [Provider::CurseForge, Provider::Modrinth];

#[component]
pub fn Pack(draft: Draft, here: Here, onpick: EventHandler<Found>) -> Element {
    let mut site = use_signal(|| SITES[0]);
    let mut chosen = use_signal(|| None::<Project>);
    // Aquí para que sigan puestos al volver de uno o al cambiar de sitio.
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

/// Buscar en un sitio que contesta a los programas.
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
            SearchField { id: "buscar", label: "Buscar un modpack", placeholder: "Nombre del modpack", value: text }
            SortBy { value: sort }
        }
        Hits {
            finding,
            nothing: "Ningún modpack se llama así. Prueba con otra palabra o en el otro sitio.",
            have: |_| false,
            onpick,
        }
    }
}

/// Buscar en CurseForge con el navegador.
#[component]
fn Outside(text: Signal<String>, sort: Signal<Sort>) -> Element {
    rsx! {
        form {
            class: "toolbar",
            onsubmit: move |e| {
                e.prevent_default();
                browse(&curseforge_packs(&text.peek(), *sort.peek()));
            },
            SearchField { id: "buscar", label: "Buscar un modpack", placeholder: "Nombre del modpack", value: text }
            div { class: "row",
                SortBy { value: sort }
                button { r#type: "submit", class: "btn btn-main", "Buscar en CurseForge" Icon { svg: icon::LINK } }
            }
        }
        p { class: "muted",
            "Se abre en tu navegador. En la página del modpack entra en Files, baja hasta Additional Files y descarga su «Server Pack»: aparecerá aquí."
        }
    }
}

/// Para qué Minecraft es. Si vale para varios, se usa el más nuevo.
pub fn plays_on(upload: &Upload) -> Option<&String> {
    upload.games.iter().max_by_key(|v| Version::parse(v))
}

/// Lo que se ve en la lista de versiones: «4.2.0, para la 1.20.1».
pub fn upload_label(upload: &Upload) -> String {
    let game = plays_on(upload).map(|g| format!(", para la {g}")).unwrap_or_default();
    let testing = if upload.testing { " (de prueba)" } else { "" };
    format!("{}{game}{testing}", upload.name)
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
                        about: "De {about.author}, en {about.provider.name()}",
                        button { r#type: "button", class: "btn btn-s", onclick: move |_| onback.call(()), "Elegir otro" }
                    }
                    div { class: "field",
                        label { r#for: "version", "Versión del modpack" }
                        select {
                            id: "version",
                            class: "select",
                            aria_describedby: "version-ayuda",
                            disabled: list.is_empty(),
                            onchange: move |e| picked.set(Some(e.value())),
                            if list.is_empty() {
                                option {
                                    if failed {
                                        "No se pudieron consultar"
                                    } else if uploads().is_none() {
                                        "Buscando versiones"
                                    } else {
                                        "No hay ninguna que se pueda instalar"
                                    }
                                }
                            }
                            for one in &list {
                                option { key: "{one.id}", value: "{one.id}", selected: Some(&one.id) == now.as_ref().map(|u| &u.id),
                                    {upload_label(one)}
                                }
                            }
                        }
                        p { id: "version-ayuda", class: "help", "Tus amigos tienen que jugar con la misma." }
                        if failed {
                            Retry { text: "Revisa tu conexión a internet.", onretry: move |()| again(uploads) }
                        }
                    }
                }
                Basics { draft }
                Extras { draft, heavy: true }
                section { class: "stack",
                    h2 { "Qué trae" }
                    About { project }
                }
            }
            Summary { draft, title: "{about.title}", heavy: true, action: "Crear servidor", locked: now.is_none(),
                if let Some(upload) = &now {
                    if let Some(game) = plays_on(upload) {
                        dt { "{draft.game.name}" }
                        dd { "{game}" }
                    }
                    if let Some(date) = upload.date {
                        dt { "Publicado" }
                        dd { {words::date(date)} }
                    }
                } else if uploads().is_none() {
                    dt { "Versión" }
                    dd { Wait {} }
                }
            }
        }
    }
}
