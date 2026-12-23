//! Crear un servidor: de cero, con un modpack o trayendo uno que ya existía.
//! Aquí está lo que comparten los tres caminos.

use crate::app::{Page, SNAP, open};
use crate::camp::{Camp, Light};
use crate::import::{Import, Review, use_here};
use crate::instance::GroupField;
use crate::packs::Pack;
use crate::scratch::Scratch;
use crate::ui::{Flames, Icon, Lands, Link, Memory, Segments, check, icon, js};
use crate::{engine, words};
use dioxus::prelude::*;
use engine::art::Flame;
use engine::land::Land;
use engine::profile::Profile;
use engine::{Found, NewServer, NewWay, Record};

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Scratch,
    Pack,
    Import,
}

const WAYS: [(Way, &str, &str); 3] =
    [(Way::Scratch, "cero", "De cero"), (Way::Pack, "modpack", "Modpack"), (Way::Import, "importar", "Importar")];

/// Lo que se pone igual de las tres formas. No se pierde al cambiar de una a
/// otra.
#[derive(Clone, Copy)]
pub struct Draft {
    pub game: &'static Profile,
    pub name: Signal<String>,
    /// El nombre que salió solo: se puede cambiar por otro sin preguntar.
    suggested: Signal<String>,
    pub flame: Signal<Flame>,
    land: Signal<Land>,
    group: Signal<String>,
    /// Vacía mientras vale la recomendada.
    pub memory: Signal<Option<u32>>,
    terms: Signal<bool>,
    tried: Signal<bool>,
}

impl PartialEq for Draft {
    fn eq(&self, other: &Draft) -> bool {
        self.name == other.name
    }
}

fn use_draft(game: &str) -> Draft {
    let game = use_hook(|| engine().game(game).expect("sale de la lista de juegos"));
    Draft {
        game,
        name: use_signal(String::new),
        suggested: use_signal(String::new),
        flame: use_signal(|| spare(&Flame::ALL, |r| r.flame)),
        land: use_signal(|| spare(&Land::ALL, |r| r.land)),
        group: use_signal(String::new),
        memory: use_signal(|| None),
        terms: use_signal(|| false),
        tried: use_signal(|| false),
    }
}

/// Lleva a lo primero que falta. Se marca al dibujar, que puede ser unos
/// fotogramas después.
const TO_MISSING: &str = r#"(function look(left) {
  const missing = document.querySelector('[aria-invalid="true"]');
  if (missing) missing.focus();
  else if (left) requestAnimationFrame(() => look(left - 1));
})(30)"#;

/// El primer color o paisaje que no use otro servidor.
fn spare<T: Copy + Default + PartialEq>(all: &[T], of: fn(&Record) -> T) -> T {
    let snap = SNAP.peek();
    let used = |one: &T| snap.servers.iter().any(|s| of(&s.record) == *one);
    all.iter().copied().find(|one| !used(one)).unwrap_or_default()
}

impl Draft {
    /// Propone un nombre sin pisar el que haya escrito el usuario.
    pub fn suggest(mut self, name: &str) {
        let short = words::shorten(name, 32);
        if self.name.peek().trim().is_empty() || *self.name.peek() == *self.suggested.peek() {
            self.name.set(short.clone());
            self.suggested.set(short);
        }
    }

    pub fn memory(self, heavy: bool) -> u32 {
        (self.memory)().unwrap_or_else(|| engine::suggested_memory(engine::total_memory(), heavy))
    }

    /// Lo manda crear si no falta nada; si falta, lleva a lo primero. `rest` es
    /// si está lo propio de cada camino.
    pub fn send(mut self, heavy: bool, accepted: bool, rest: bool, way: impl FnOnce() -> Option<NewWay>) {
        self.tried.set(true);
        let terms = accepted || self.game.terms.is_none() || *self.terms.peek();
        if self.name.peek().trim().is_empty() || !terms || !rest {
            js(TO_MISSING);
            return;
        }
        let Some(way) = way() else { return };
        let new = NewServer {
            name: self.name.peek().clone(),
            flame: *self.flame.peek(),
            land: *self.land.peek(),
            group: self.group.peek().clone(),
            game: self.game.id.clone(),
            memory: self.memory(heavy),
            terms: *self.terms.peek(),
            way,
        };
        if let Some(id) = check(engine().create(new)) {
            open(Page::Server(id));
        }
    }

    pub fn tried(self) -> bool {
        (self.tried)()
    }
}

#[component]
pub fn Create() -> Element {
    let games = engine().games();
    let mut game = use_signal(|| games[0].id.clone());
    let options = games.iter().map(|g| (g.id.clone(), g.name.clone())).collect::<Vec<_>>();
    // Con otro juego, el formulario empieza de cero.
    rsx! {
        for id in [game()] {
            Form { key: "{id}", game: id.clone(),
                if games.len() > 1 {
                    Segments { label: "Juego", options: options.clone(), value: id, onchange: move |id| game.set(id) }
                }
            }
        }
    }
}

#[component]
fn Form(game: String, children: Element) -> Element {
    let draft = use_draft(&game);
    let mut way = use_signal(|| Way::Scratch);
    let here = use_here();
    // Lo que ya existía y se eligió para traerlo.
    let mut chosen = use_signal(|| None::<Found>);
    let take = move |found: Found| {
        let mut memory = draft.memory;
        draft.suggest(&found.name);
        memory.set(found.memory);
        chosen.set(Some(found));
    };
    let name = (draft.name)();
    let now = WAYS.iter().find(|w| w.0 == way()).map_or("", |w| w.1);
    rsx! {
        Camp { land: (draft.land)(), flame: (draft.flame)(), light: Light::High,
            div { class: "camp-name",
                h1 { "data-long": words::length(&name),
                    if name.trim().is_empty() { "Un servidor nuevo" } else { "{name}" }
                }
            }
        }
        div { class: "page",
            {children}
            Segments {
                label: "Cómo empezar",
                options: WAYS.iter().map(|(_, id, label)| (id.to_string(), label.to_string())).collect::<Vec<_>>(),
                value: now,
                onchange: move |id: String| {
                    // Pulsar la misma no descarta lo que ya se eligió.
                    if let Some(new) = WAYS.iter().find(|w| w.1 == id && w.0 != way()) {
                        chosen.set(None);
                        way.set(new.0);
                    }
                },
            }
            match (chosen(), way()) {
                (Some(found), _) => rsx! {
                    Review { draft, found, onchange: move |found| chosen.set(Some(found)), onback: move |_| chosen.set(None) }
                },
                (None, Way::Scratch) => rsx! { Scratch { draft } },
                (None, Way::Pack) => rsx! { Pack { draft, here, onpick: take } },
                (None, Way::Import) => rsx! { Import { draft, here, onpick: take } },
            }
        }
    }
}

/// El nombre, el color y el paisaje.
#[component]
pub fn Basics(draft: Draft) -> Element {
    let mut name = draft.name;
    let (mut flame, mut land) = (draft.flame, draft.land);
    let missing = draft.tried() && name().trim().is_empty();
    rsx! {
        div { class: "stack",
            div { class: "field",
                label { r#for: "nombre", "Nombre" }
                input {
                    id: "nombre",
                    class: "input",
                    maxlength: "32",
                    autocomplete: "off",
                    placeholder: "El que verán tus amigos",
                    aria_invalid: missing,
                    aria_describedby: "nombre-ayuda",
                    value: "{name}",
                    oninput: move |e| name.set(e.value()),
                }
                p { id: "nombre-ayuda", class: "help", "data-error": if missing { "" },
                    if missing { "Ponle un nombre." } else { "Lo puedes cambiar después." }
                }
            }
            div { class: "field",
                span { class: "label", "Color del fuego" }
                Flames { value: flame(), onchange: move |f| flame.set(f) }
            }
            div { class: "field",
                span { class: "label", "Paisaje" }
                Lands { value: land(), flame: flame(), onchange: move |l| land.set(l) }
            }
        }
    }
}

/// Lo que casi nunca hace falta tocar.
#[component]
pub fn Extras(draft: Draft, heavy: bool) -> Element {
    let mut memory = draft.memory;
    rsx! {
        details { class: "more",
            summary {
                div {
                    strong { "Más opciones" }
                    span { class: "small muted", "Grupo y memoria" }
                }
                Icon { svg: icon::CHEVRON }
            }
            div { class: "more-body",
                GroupField { value: draft.group }
                div { class: "field",
                    span { class: "label", "Memoria" }
                    Memory { value: draft.memory(heavy), total: engine::total_memory(), onchange: move |mb| memory.set(Some(mb)) }
                    p { class: "help", "Lo que puede gastar como máximo. Deja sitio para tu propio juego." }
                }
            }
        }
    }
}

/// El resumen de la derecha, con el botón. `accepted` es si las condiciones del
/// juego ya se habían aceptado antes.
#[component]
pub fn Summary(
    draft: Draft,
    title: String,
    heavy: bool,
    action: String,
    #[props(default)] accepted: bool,
    #[props(default)] locked: bool,
    children: Element,
) -> Element {
    let mut terms = draft.terms;
    let missing = draft.tried() && !terms();
    rsx! {
        aside { class: "summary",
            h2 { "{title}" }
            dl { class: "facts",
                {children}
                dt { "Memoria" }
                dd { {words::memory(draft.memory(heavy))} }
            }
            if let Some(conditions) = draft.game.terms.as_ref().filter(|_| !accepted) {
                div { class: "field",
                    label { class: "check",
                        input {
                            r#type: "checkbox",
                            aria_invalid: missing,
                            checked: terms(),
                            onchange: move |e| terms.set(e.checked()),
                        }
                        span { class: "small",
                            "Acepto "
                            Link { page: conditions.url.clone(), "{conditions.label}" }
                            "."
                        }
                    }
                    p { class: "help", "data-error": "", role: "alert",
                        if missing { "Sin aceptarlas, el servidor no arranca." }
                    }
                }
            }
            button { class: "btn btn-main", r#type: "submit", disabled: locked, "{action}" }
        }
    }
}

/// Una opción con su explicación, de las que van una por línea.
#[component]
pub fn Choice(
    group: String,
    title: String,
    about: String,
    on: bool,
    #[props(default)] locked: bool,
    onpick: EventHandler<()>,
) -> Element {
    rsx! {
        label { class: "option",
            div {
                strong { "{title}" }
                if !about.is_empty() {
                    p { "{about}" }
                }
            }
            input { r#type: "radio", name: "{group}", checked: on, disabled: locked, onchange: move |_| onpick.call(()) }
        }
    }
}
