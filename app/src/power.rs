//! Encender y apagar, desde la portada, el menú o la página del servidor.

use crate::app::SNAP;
use crate::ui::{Confirm, attempt};
use crate::{engine, words};
use anyhow::Result;
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use engine::Phase;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Do {
    Install,
    Start,
    /// Sin guardar antes el mundo, aunque lo pueda perder.
    StartUnsaved,
    Stop,
    Restart,
}

/// Con un doble clic, el segundo caería en el botón que sustituye al primero.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
static PRESSED: GlobalSignal<Option<(String, Instant)>> = Signal::global(|| None);
static ASKING: GlobalSignal<Option<(Do, String)>> = Signal::global(|| None);

/// Lo enciende. Si falla al arrancar, ya lo cuenta su página.
async fn start(id: &str, unsaved: bool) -> Result<()> {
    let result = if unsaved { engine().start_unsaved(id).await } else { engine().start(id).await };
    let told = |s: &engine::ServerView| s.id == id && matches!(s.phase, Phase::Crashed(_));
    if engine().snapshot().servers.iter().any(told) { Ok(()) } else { result }
}

async fn run(what: Do, id: String) -> Result<()> {
    match what {
        Do::Install => engine().retry(&id).await,
        Do::Start => start(&id, false).await,
        Do::StartUnsaved => start(&id, true).await,
        Do::Stop => engine().stop(&id).await,
        Do::Restart => {
            engine().stop(&id).await?;
            start(&id, false).await
        }
    }
}

/// Lo hace, aunque se cambie de página.
pub fn act(what: Do, id: &str) {
    if PRESSED.peek().as_ref().is_some_and(|(last, at)| last == id && at.elapsed() < DOUBLE_CLICK) {
        return;
    }
    *PRESSED.write() = Some((id.into(), Instant::now()));
    let id = id.to_string();
    spawn_forever(async move { _ = attempt(run(what, id)).await });
}

/// Lo mismo, pero si echa a alguien se pregunta antes.
pub fn ask(what: Do, id: &str) {
    let crowd = SNAP.peek().servers.iter().any(|s| s.id == id && !s.players.is_empty());
    if crowd && matches!(what, Do::Stop | Do::Restart) {
        *ASKING.write() = Some((what, id.into()));
    } else {
        act(what, id);
    }
}

/// La pregunta. Va una sola vez, en el armazón.
#[component]
pub fn Careful() -> Element {
    let Some((what, id)) = ASKING() else { return rsx! {} };
    let snap = SNAP.read();
    let players = snap.servers.iter().find(|s| s.id == id).map(|s| s.players.clone()).unwrap_or_default();
    let names: Vec<&str> = players.iter().map(words::who).collect();
    let (who, one) = (words::names(&names, 3), names.len() == 1);
    let restart = what == Do::Restart;
    let text = match (restart, one) {
        _ if names.is_empty() => "Antes se guarda el mundo.".into(),
        (false, true) => format!("{who} saldrá del juego. Antes se guarda el mundo."),
        (false, false) => format!("{who} saldrán del juego. Antes se guarda el mundo."),
        (true, true) => format!("{who} tendrá que volver a entrar. Antes se guarda el mundo."),
        (true, false) => format!("{who} tendrán que volver a entrar. Antes se guarda el mundo."),
    };
    rsx! {
        Confirm {
            title: if restart { "¿Reiniciar con gente jugando?" } else { "¿Apagar con gente jugando?" },
            text,
            action: if restart { "Reiniciar" } else { "Apagar" },
            onaccept: move |_| {
                *ASKING.write() = None;
                act(what, &id);
            },
            onclose: move |_| *ASKING.write() = None,
        }
    }
}
