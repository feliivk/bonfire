//! Creating a server: from scratch, with a modpack or bringing one that already existed. What the
//! three paths share is here.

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
use i18n::{mark, t, tr};

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Scratch,
    Pack,
    Import,
}

const WAYS: [(Way, &str, &str); 3] = [
    (Way::Scratch, "cero", mark!("From scratch")),
    (Way::Pack, "modpack", mark!("Modpack")),
    (Way::Import, "importar", mark!("Import")),
];

/// What is set the same way in all three. It is not lost when switching from one to another.
#[derive(Clone, Copy)]
pub struct Draft {
    pub game: &'static Profile,
    pub name: Signal<String>,
    /// The name that came up by itself: it can be replaced without asking.
    suggested: Signal<String>,
    pub flame: Signal<Flame>,
    land: Signal<Land>,
    group: Signal<String>,
    /// Empty while the recommended one applies.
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
    let game = use_hook(|| engine().game(game).expect("it comes from the list of games"));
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

/// Takes you to the first thing missing. It is marked on drawing, which may be a few frames later.
const TO_MISSING: &str = r#"(function look(left) {
  const missing = document.querySelector('[aria-invalid="true"]');
  if (missing) missing.focus();
  else if (left) requestAnimationFrame(() => look(left - 1));
})(30)"#;

/// The first color or landscape no other server uses.
fn spare<T: Copy + Default + PartialEq>(all: &[T], of: fn(&Record) -> T) -> T {
    let snap = SNAP.peek();
    let used = |one: &T| snap.servers.iter().any(|s| of(&s.record) == *one);
    all.iter().copied().find(|one| !used(one)).unwrap_or_default()
}

impl Draft {
    /// Suggests a name without overwriting one the user has typed.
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

    /// Has it created if nothing is missing; otherwise, goes to the first thing that is. `rest` is
    /// whether each path's own part is there.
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
    // With another game, the form starts from scratch.
    rsx! {
        for id in [game()] {
            Form { key: "{id}", game: id.clone(),
                if games.len() > 1 {
                    Segments { label: t!("Game"), options: options.clone(), value: id, onchange: move |id| game.set(id) }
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
    // What already existed and was picked to bring over.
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
                    if name.trim().is_empty() { {t!("A new server")} } else { "{name}" }
                }
            }
        }
        div { class: "page",
            {children}
            Segments {
                label: t!("How to start"),
                options: WAYS.iter().map(|(_, id, label)| (id.to_string(), tr(label).to_string())).collect::<Vec<_>>(),
                value: now,
                onchange: move |id: String| {
                    // Clicking the same one does not discard what was already chosen.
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

/// The name, the color and the landscape.
#[component]
pub fn Basics(draft: Draft) -> Element {
    let mut name = draft.name;
    let (mut flame, mut land) = (draft.flame, draft.land);
    let missing = draft.tried() && name().trim().is_empty();
    rsx! {
        div { class: "stack",
            div { class: "field",
                label { r#for: "name", {t!("Name")} }
                input {
                    id: "name",
                    class: "input",
                    maxlength: "32",
                    autocomplete: "off",
                    placeholder: t!("The one your friends will see"),
                    aria_invalid: missing,
                    aria_describedby: "name-help",
                    value: "{name}",
                    oninput: move |e| name.set(e.value()),
                }
                p { id: "name-help", class: "help", "data-error": if missing { "" },
                    if missing { {t!("Give it a name.")} } else { {t!("You can change it later.")} }
                }
            }
            div { class: "field",
                span { class: "label", {t!("Color of the fire")} }
                Flames { value: flame(), onchange: move |f| flame.set(f) }
            }
            div { class: "field",
                span { class: "label", {t!("Landscape")} }
                Lands { value: land(), flame: flame(), onchange: move |l| land.set(l) }
            }
        }
    }
}

/// What almost never needs touching.
#[component]
pub fn Extras(draft: Draft, heavy: bool) -> Element {
    let mut memory = draft.memory;
    rsx! {
        details { class: "more",
            summary {
                div {
                    strong { {t!("More options")} }
                    span { class: "small muted", {t!("Group and memory")} }
                }
                Icon { svg: icon::CHEVRON }
            }
            div { class: "more-body",
                GroupField { value: draft.group }
                div { class: "field",
                    span { class: "label", {t!("Memory")} }
                    Memory { value: draft.memory(heavy), total: engine::total_memory(), onchange: move |mb| memory.set(Some(mb)) }
                    p { class: "help", {t!("The most it can use. Leave room for your own game.")} }
                }
            }
        }
    }
}

/// The summary on the right, with the button. `accepted` is whether the game's terms had already
/// been accepted.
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
    let accept = t!("I accept {terms}.", terms = words::HOLE);
    let (before, after) = accept.split_once(words::HOLE).unwrap_or((&accept, ""));
    rsx! {
        aside { class: "summary",
            h2 { "{title}" }
            dl { class: "facts",
                {children}
                dt { {t!("Memory")} }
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
                            "{before}"
                            Link { page: conditions.url.clone(), "{conditions.label}" }
                            "{after}"
                        }
                    }
                    p { class: "help", "data-error": "", role: "alert",
                        if missing { {t!("Unless you accept them, the server doesn't start.")} }
                    }
                }
            }
            button { class: "btn btn-main", r#type: "submit", disabled: locked, "{action}" }
        }
    }
}

/// An option with its explanation, the kind listed one per line.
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
