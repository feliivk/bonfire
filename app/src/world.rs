//! What world a server starts with: a new one, one the user already had or a map made by someone
//! else.

use crate::create::{Choice, Draft};
use crate::import::EVERY;
use crate::ui::{Icon, Switch, Wait, browse, go, icon};
use crate::{engine, pick, words};
use dioxus::prelude::*;
use engine::providers::curseforge_maps;
use engine::sources::Release;
use engine::worlds::World;
use engine::{Arrivals, Arrived};
use i18n::{mark, t, tr};
use std::path::PathBuf;
use tokio::time::sleep;

#[derive(Clone, Copy, PartialEq)]
enum Way {
    New,
    Mine,
    Map,
}

const WAYS: [(Way, &str, &str); 3] = [
    (Way::New, mark!("Start a new one"), ""),
    (Way::Mine, mark!("Go on with one I have"), mark!("It's copied: the original stays as it is.")),
    (Way::Map, mark!("Use a downloaded map"), mark!("A world made by someone else: adventures, parkour, cities.")),
];

/// Where the world comes from. What was chosen on each path is still there on coming back.
#[derive(Clone, Copy, PartialEq)]
pub struct Start {
    way: Signal<Way>,
    mine: Signal<Option<World>>,
    map: Signal<Option<World>>,
    keep: Signal<bool>,
}

pub fn use_start() -> Start {
    Start { way: use_signal(|| Way::New), mine: use_signal(|| None), map: use_signal(|| None), keep: use_signal(|| true) }
}

impl Start {
    pub fn is_new(self) -> bool {
        (self.way)() == Way::New
    }

    /// The one to be copied, if already chosen and some version can open it.
    pub fn world(self, releases: &[Release]) -> Option<World> {
        let world = match (self.way)() {
            Way::New => None,
            Way::Mine => (self.mine)(),
            Way::Map => (self.map)(),
        };
        world.filter(|w| opens(w, releases))
    }

    /// Whether what the world already had prevails, and not what is chosen here.
    pub fn keeps(self) -> bool {
        (self.keep)()
    }
}

/// A world does not open with a version older than its own. While it is not known which there are,
/// any will do.
fn opens(world: &World, releases: &[Release]) -> bool {
    releases.is_empty() || releases.iter().any(|r| world.fits(&r.version))
}

/// `children` is what can be chosen about a new world, and `version` the one it will open with.
#[component]
pub fn Origin(
    draft: Draft,
    start: Start,
    releases: Memo<Vec<Release>>,
    version: String,
    missing: bool,
    children: Element,
) -> Element {
    let Start { mut way, .. } = start;
    let world = start.world(&releases.read());
    rsx! {
        fieldset {
            legend { {t!("World")} }
            if draft.game.import.is_some() {
                div { class: "options",
                    for (one, title, about) in WAYS {
                        Choice { key: "{title}", group: "world", title: tr(title), about: tr(about), on: way() == one, onpick: move |_| way.set(one) }
                    }
                }
            }
            match way() {
                Way::New => children,
                Way::Mine => rsx! { Mine { draft, chosen: start.mine, releases, missing } },
                Way::Map => rsx! { Maps { draft, chosen: start.map, releases, missing } },
            }
            if let Some(world) = world {
                Notes { world, map: way() == Way::Map, version, keep: start.keep }
            }
        }
    }
}

/// The worlds already on this PC, or any other folder.
#[component]
fn Mine(draft: Draft, chosen: Signal<Option<World>>, releases: Memo<Vec<Release>>, missing: bool) -> Element {
    let game = draft.game;
    let looking = use_signal(|| false);
    let list = use_resource(move || async move { engine().worlds(&game.id).await });
    let label = t!("Worlds on this PC");
    let take = move |world: World| {
        draft.suggest(&world.name);
        chosen.set(Some(world));
    };
    rsx! {
        div { class: "stack",
            match list() {
                None => rsx! { p { class: "muted", role: "status", {t!("Looking for worlds")} " " Wait {} } },
                Some(list) if list.is_empty() && chosen().is_none() => rsx! {
                    p { class: "muted", {t!("No {name} worlds were found on this PC. If yours is somewhere else, choose its folder.", name = game.name)} }
                },
                Some(list) => rsx! { Worlds { group: "own-world", label, list, chosen: chosen(), releases, onpick: take } },
            }
            div { class: "row",
                button {
                    r#type: "button",
                    class: "btn btn-s",
                    aria_invalid: missing,
                    aria_busy: looking(),
                    onclick: move |_| async move {
                        if let Some(path) = pick::folder(t!("Choose the folder of the world")).await {
                            look(looking, path, take);
                        }
                    },
                    Icon { svg: icon::FOLDER }
                    {t!("Choose another folder")}
                }
                Missing { missing, text: t!("Choose which world you want to use.") }
            }
        }
    }
}

/// The maps in Downloads, as they arrive, or any other.
#[component]
fn Maps(draft: Draft, chosen: Signal<Option<World>>, releases: Memo<Vec<Release>>, missing: bool) -> Element {
    let game = draft.game;
    let looking = use_signal(|| false);
    let mut seen = use_signal(|| None::<Arrivals>);
    use_future(move || async move {
        loop {
            let now = engine().arrived_worlds(&game.id).await;
            if seen.peek().as_ref() != Some(&now) {
                seen.set(Some(now));
            }
            sleep(EVERY).await;
        }
    });
    // When whoever made it played it is of no use to anyone.
    let undated = |world: World| World { last_played: 0, ..world };
    let take = move |world: World| {
        draft.suggest(&world.name);
        chosen.set(Some(undated(world)));
    };
    let looked = seen().is_some();
    let Arrivals { list, busy } = seen().unwrap_or_default();
    let list: Vec<World> = list
        .into_iter()
        .filter_map(|one| match one.what {
            Arrived::World(world) => Some(undated(*world)),
            _ => None,
        })
        .collect();
    let none = list.is_empty() && chosen().is_none();
    rsx! {
        div { class: "stack",
            if !none {
                Worlds { group: "mapa", label: t!("Maps in Downloads"), list, chosen: chosen(), releases, onpick: take }
            }
            p { class: "muted", role: "status",
                if busy {
                    {t!("Your browser is downloading something")} " "
                    Wait {}
                } else if looked && none {
                    {t!("There are none in Downloads. When you download one as a .zip, it will show up here.")}
                }
            }
            div { class: "row",
                button {
                    r#type: "button",
                    class: "btn btn-s",
                    aria_invalid: missing,
                    aria_busy: looking(),
                    onclick: move |_| async move {
                        if let Some(path) = pick::file(t!("Choose the map"), t!("Maps"), &["zip"]).await {
                            look(looking, path, take);
                        }
                    },
                    Icon { svg: icon::ARCHIVE }
                    {t!("Choose the map file")}
                }
                button { r#type: "button", class: "btn btn-s", onclick: move |_| browse(&curseforge_maps()),
                    {t!("Search for maps on CurseForge")}
                    Icon { svg: icon::LINK }
                }
                Missing { missing, text: t!("Choose which map you want to use.") }
            }
        }
    }
}

fn look(busy: Signal<bool>, path: PathBuf, then: impl FnOnce(World) + 'static) {
    go(busy, async move { engine().read_world(&path).await }, then);
}

#[component]
fn Missing(missing: bool, text: String) -> Element {
    rsx! {
        p { class: "help small", "data-error": "", role: "alert", if missing { "{text}" } }
    }
}

/// What to choose among. The chosen one always appears, even if it comes from elsewhere.
#[component]
fn Worlds(
    group: String,
    label: String,
    list: Vec<World>,
    chosen: Option<World>,
    releases: Memo<Vec<Release>>,
    onpick: EventHandler<World>,
) -> Element {
    let apart = chosen.clone().filter(|c| list.iter().all(|w| w.folder != c.folder));
    let about = |w: &World| {
        let about = words::world(w);
        if opens(w, &releases.read()) { about } else { t!("{about}. This type of server doesn't reach that version yet") }
    };
    rsx! {
        div { class: "field", role: "group", aria_label: "{label}",
            span { class: "label", "{label}" }
            div { class: "options capped",
                for w in apart.into_iter().chain(list) {
                    Choice {
                        key: "{w.folder.display()}",
                        group: "{group}",
                        title: w.name.clone(),
                        about: about(&w),
                        on: chosen.as_ref().is_some_and(|c| c.folder == w.folder),
                        locked: !opens(&w, &releases.read()),
                        onpick: move |_| onpick.call(w.clone()),
                    }
                }
            }
        }
    }
}

/// What is worth knowing about the chosen one before going on with it.
#[component]
fn Notes(world: World, map: bool, version: String, keep: Signal<bool>) -> Element {
    let age = match &world.version {
        None if map => t!("It doesn't say which version it's from: look on its page and choose it above.").into(),
        None => t!("It doesn't say which version it's from. Choose above the one you used to play it.").into(),
        Some(own) if *own == version => t!("It's from {own}, and the server will use the same one."),
        Some(own) => t!("It's from {own}: when it opens with {version}, the copy is updated. The original doesn't change."),
    };
    let brand = world.brand.map(|brand| {
        let lost = t!("It was played with {brand}. If its mods added blocks or items, they disappear without them.");
        words::phrases(&[&lost, if map { "" } else { t!("To bring them too, use “Import”.") }])
    });
    rsx! {
        div { class: "stack-s small muted",
            if !version.is_empty() {
                p { "{age}" }
            }
            if let Some(brand) = brand {
                p { "{brand}" }
            }
        }
        Switch {
            label: t!("Go on with its rules"),
            help: t!("Its difficulty, its game mode and the rest. If you turn it off, what you choose in “How you want to play” applies."),
            on: keep(),
            onchange: move |on| keep.set(on),
        }
    }
}
