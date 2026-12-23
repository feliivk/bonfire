//! The icon next to the clock: what stays in view with the window hidden. Linux has none: some
//! desktops do not show it and the window would be lost, so it minimizes instead.

use crate::{engine, window, words};
use anyhow::{Context, Result};
use dioxus::desktop::trayicon::menu::{Menu, MenuItem, PredefinedMenuItem};
use dioxus::desktop::trayicon::{DioxusTray, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use dioxus::desktop::{DesktopContext, icon_from_memory, use_muda_event_handler, use_tray_icon_event_handler};
use i18n::{mark, t};
use std::cell::RefCell;

struct Away {
    window: DesktopContext,
    icon: DioxusTray,
}

thread_local! {
    /// Hidden, the page does not draw and Dioxus keeps waiting for it. What brings it back cannot
    /// go through it, which is why it is kept here.
    static AWAY: RefCell<Option<Away>> = const { RefCell::new(None) };
}

const LEAVE: &str = "leave";

/// What [`hide`] does, for the buttons, and what happens next.
pub const HIDE: &str = if cfg!(windows) { mark!("Hide") } else { mark!("Minimize") };
pub const STILL_ON: &str = if cfg!(windows) {
    mark!("Hidden, everything keeps running and it comes back with its icon, next to the clock or behind the ^ arrow.")
} else {
    mark!("Minimized, everything keeps running.")
};

/// Hides the window. Without the icon there would be no way back, so that goes first.
pub fn hide() -> Result<()> {
    if cfg!(not(windows)) {
        // On closing it was already taken out of view, and this way there would be no getting back
        // to it.
        window::show();
        window::minimize();
        return Ok(());
    }
    let icon = put().context(t!("Windows didn't let the icon be placed next to the clock, so the window stays."))?;
    let window = dioxus::desktop::window();
    // Otherwise, the fire would keep being drawn with nobody watching.
    let _ = window.webview.set_visible(false);
    window.set_visible(false);
    AWAY.set(Some(Away { window, icon }));
    Ok(())
}

fn put() -> Result<DioxusTray> {
    let menu = Menu::with_items(&[
        &MenuItem::with_id("open", t!("Open"), true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(LEAVE, t!("Turn off and close"), true, None),
    ])?;
    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_icon(icon_from_memory(window::ICON)?)
        .with_tooltip(told())
        .build()?;
    if window::aside() {
        icon.set_visible(false)?;
    }
    Ok(icon)
}

/// The window comes back and the icon goes away. If it was not hidden, does nothing.
pub fn come_back() {
    let Some(away) = AWAY.take() else { return };
    let _ = away.window.webview.set_visible(true);
    away.window.set_visible(true);
    if !window::aside() {
        away.window.set_focus();
    }
}

/// What is read when hovering over it.
fn told() -> String {
    let snap = engine().snapshot();
    let on = snap.servers.iter().filter(|s| s.phase.alive()).count();
    let there = match snap.guests.iter().find(|g| g.playing) {
        Some(friend) if on == 0 => t!("Playing in {name}", name = words::shorten(&friend.name, 40)),
        _ => words::overview(on, snap.servers.iter().map(|s| s.players.len()).sum()),
    };
    format!("{}\n{there}", window::TITLE)
}

/// Handles the icon. `leave` is what happens on choosing "Turn off and close".
pub fn use_tray(mut leave: impl FnMut() + 'static) {
    use_tray_icon_event_handler(|event| match event {
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => come_back(),
        // Brought up to date when someone goes to read it: until then nobody sees it.
        TrayIconEvent::Enter { .. } => AWAY.with_borrow(|away| {
            if let Some(away) = away {
                let _ = away.icon.set_tooltip(Some(told()));
            }
        }),
        _ => {}
    });
    // All menus share a single notification, and Dioxus gives it to the menu bar's one.
    use_muda_event_handler(move |event| {
        come_back();
        if *event.id() == LEAVE {
            leave();
        }
    });
}
