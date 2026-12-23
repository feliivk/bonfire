//! Con qué mundo empieza un servidor: uno nuevo, uno que ya se tenía o un mapa
//! que hizo otra persona.

use crate::create::{Choice, Draft};
use crate::import::EVERY;
use crate::ui::{Icon, Switch, Wait, browse, go, icon};
use crate::{engine, pick, words};
use dioxus::prelude::*;
use engine::providers::curseforge_maps;
use engine::sources::Release;
use engine::worlds::World;
use engine::{Arrivals, Arrived};
use std::path::PathBuf;
use tokio::time::sleep;

#[derive(Clone, Copy, PartialEq)]
enum Way {
    New,
    Mine,
    Map,
}

const WAYS: [(Way, &str, &str); 3] = [
    (Way::New, "Empezar uno nuevo", ""),
    (Way::Mine, "Seguir uno que ya tengo", "Se copia: el original se queda como está."),
    (Way::Map, "Usar un mapa descargado", "Un mundo que hizo otra persona: aventuras, parkour, ciudades."),
];

/// De dónde sale el mundo. Lo elegido en cada camino sigue ahí al volver.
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

    /// El que se va a copiar, si ya se eligió y lo puede abrir alguna versión.
    pub fn world(self, releases: &[Release]) -> Option<World> {
        let world = match (self.way)() {
            Way::New => None,
            Way::Mine => (self.mine)(),
            Way::Map => (self.map)(),
        };
        world.filter(|w| opens(w, releases))
    }

    /// Si manda lo que ya tenía el mundo, y no lo que se elija aquí.
    pub fn keeps(self) -> bool {
        (self.keep)()
    }
}

/// Un mundo no se abre con una versión anterior a la suya. Mientras no se sepa
/// cuáles hay, vale cualquiera.
fn opens(world: &World, releases: &[Release]) -> bool {
    releases.is_empty() || releases.iter().any(|r| world.fits(&r.version))
}

/// `children` es lo que se puede elegir de un mundo nuevo, y `version` con la
/// que se va a abrir.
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
            legend { "Mundo" }
            if draft.game.import.is_some() {
                div { class: "options",
                    for (one, title, about) in WAYS {
                        Choice { key: "{title}", group: "mundo", title, about, on: way() == one, onpick: move |_| way.set(one) }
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

/// Los mundos que ya hay en este PC, o cualquier otra carpeta.
#[component]
fn Mine(draft: Draft, chosen: Signal<Option<World>>, releases: Memo<Vec<Release>>, missing: bool) -> Element {
    let game = draft.game;
    let looking = use_signal(|| false);
    let list = use_resource(move || async move { engine().worlds(&game.id).await });
    let label = "Mundos en este PC";
    let take = move |world: World| {
        draft.suggest(&world.name);
        chosen.set(Some(world));
    };
    rsx! {
        div { class: "stack",
            match list() {
                None => rsx! { p { class: "muted", role: "status", "Buscando mundos " Wait {} } },
                Some(list) if list.is_empty() && chosen().is_none() => rsx! {
                    p { class: "muted", "No encontré mundos de {game.name} en este PC. Si lo tienes en otro sitio, elige su carpeta." }
                },
                Some(list) => rsx! { Worlds { group: "mundo-propio", label, list, chosen: chosen(), releases, onpick: take } },
            }
            div { class: "row",
                button {
                    r#type: "button",
                    class: "btn btn-s",
                    aria_invalid: missing,
                    aria_busy: looking(),
                    onclick: move |_| async move {
                        if let Some(path) = pick::folder("Elige la carpeta del mundo").await {
                            look(looking, path, take);
                        }
                    },
                    Icon { svg: icon::FOLDER }
                    "Elegir otra carpeta"
                }
                Missing { missing, text: "Elige qué mundo quieres usar." }
            }
        }
    }
}

/// Los mapas que hay en Descargas, según van llegando, o cualquier otro.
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
    // Cuándo lo jugó quien lo hizo no le sirve a nadie.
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
                Worlds { group: "mapa", label: "Mapas en Descargas", list, chosen: chosen(), releases, onpick: take }
            }
            p { class: "muted", role: "status",
                if busy {
                    "Tu navegador está descargando algo "
                    Wait {}
                } else if looked && none {
                    "En Descargas no hay ninguno. Cuando bajes uno en .zip, aparecerá aquí."
                }
            }
            div { class: "row",
                button {
                    r#type: "button",
                    class: "btn btn-s",
                    aria_invalid: missing,
                    aria_busy: looking(),
                    onclick: move |_| async move {
                        if let Some(path) = pick::file("Elige el mapa", "Mapas", &["zip"]).await {
                            look(looking, path, take);
                        }
                    },
                    Icon { svg: icon::ARCHIVE }
                    "Elegir el archivo"
                }
                button { r#type: "button", class: "btn btn-s", onclick: move |_| browse(&curseforge_maps()),
                    "Buscar mapas en CurseForge"
                    Icon { svg: icon::LINK }
                }
                Missing { missing, text: "Elige qué mapa quieres usar." }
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

/// Entre cuáles elegir. El elegido sale siempre, aunque venga de otro sitio.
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
        if opens(w, &releases.read()) {
            about
        } else {
            format!("{about}. Este tipo de servidor todavía no llega a esa versión")
        }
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

/// Lo que conviene saber del elegido antes de seguirlo.
#[component]
fn Notes(world: World, map: bool, version: String, keep: Signal<bool>) -> Element {
    let age = match &world.version {
        None if map => "No dice de qué versión es: míralo en su página y elígela arriba.".into(),
        None => "No dice de qué versión es. Elige arriba la que usabas para jugarlo.".into(),
        Some(own) if *own == version => format!("Es de la {own}, y el servidor usará esa misma."),
        Some(own) => format!("Es de la {own}: al abrirlo con la {version}, la copia se actualiza. El original no cambia."),
    };
    let how = if map { "" } else { ": para traerlos también, usa «Importar»" };
    rsx! {
        div { class: "stack-s small muted",
            if !version.is_empty() {
                p { "{age}" }
            }
            if let Some(brand) = world.brand {
                p { "Se jugó con {brand}. Si sus mods añadían bloques u objetos, sin ellos desaparecen{how}." }
            }
        }
        Switch {
            label: "Seguir con sus reglas",
            help: "Su dificultad, su modo de juego y lo demás. Si lo apagas, vale lo que elijas en «Cómo quieren jugar».",
            on: keep(),
            onchange: move |on| keep.set(on),
        }
    }
}
