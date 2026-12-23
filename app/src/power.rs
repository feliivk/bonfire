//! Turning on and off, from the home page, the menu or the server page.

use crate::app::SNAP;
use crate::ui::{Confirm, attempt};
use crate::{engine, words};
use anyhow::Result;
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use engine::Phase;
use i18n::t;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Do {
    Install,
    Start,
    /// Without saving the world first, even though it may be lost.
    StartUnsaved,
    Stop,
    Restart,
}

/// With a double click, the second one would land on the button that replaces the first.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
static PRESSED: GlobalSignal<Option<(String, Instant)>> = Signal::global(|| None);
static ASKING: GlobalSignal<Option<(Do, String)>> = Signal::global(|| None);

/// Turns it on. If it fails to start, its page reports it.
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

/// Does it, even if the page changes.
pub fn act(what: Do, id: &str) {
    if PRESSED.peek().as_ref().is_some_and(|(last, at)| last == id && at.elapsed() < DOUBLE_CLICK) {
        return;
    }
    *PRESSED.write() = Some((id.into(), Instant::now()));
    let id = id.to_string();
    spawn_forever(async move { _ = attempt(run(what, id)).await });
}

/// The same, but if it kicks someone out, it asks first.
pub fn ask(what: Do, id: &str) {
    let crowd = SNAP.peek().servers.iter().any(|s| s.id == id && !s.players.is_empty());
    if crowd && matches!(what, Do::Stop | Do::Restart) {
        *ASKING.write() = Some((what, id.into()));
    } else {
        act(what, id);
    }
}

/// The question. It goes only once, in the frame.
#[component]
pub fn Careful() -> Element {
    let Some((what, id)) = ASKING() else { return rsx! {} };
    let snap = SNAP.read();
    let players = snap.servers.iter().find(|s| s.id == id).map(|s| s.players.clone()).unwrap_or_default();
    let names: Vec<&str> = players.iter().map(words::who).collect();
    let restart = what == Do::Restart;
    let cut = match words::names(&names, 3) {
        none if none.is_empty() => none,
        names if restart => t!("The game of {names} is cut off until the server comes back."),
        names => t!("The game of {names} will be cut off."),
    };
    let text = words::phrases(&[&cut, t!("The world is saved first.")]);
    rsx! {
        Confirm {
            title: if restart { t!("Restart with people playing?") } else { t!("Turn off with people playing?") },
            text,
            action: if restart { t!("Restart") } else { t!("Turn off") },
            onaccept: move |_| {
                *ASKING.write() = None;
                act(what, &id);
            },
            onclose: move |_| *ASKING.write() = None,
        }
    }
}
