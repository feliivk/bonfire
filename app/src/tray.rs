//! El icono junto al reloj: lo que queda a la vista con la ventana escondida. En Linux no lo
//! hay: algunos escritorios no lo enseñan y la ventana se perdería, así que se minimiza.

use crate::{engine, window, words};
use anyhow::{Context, Result};
use dioxus::desktop::trayicon::menu::{Menu, MenuItem, PredefinedMenuItem};
use dioxus::desktop::trayicon::{DioxusTray, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use dioxus::desktop::{DesktopContext, icon_from_memory, use_muda_event_handler, use_tray_icon_event_handler};
use std::cell::RefCell;

struct Away {
    window: DesktopContext,
    icon: DioxusTray,
}

thread_local! {
    /// Escondida, la página no dibuja y Dioxus se queda esperándola. Lo que la
    /// trae de vuelta no puede pasar por él, y por eso se guarda aquí.
    static AWAY: RefCell<Option<Away>> = const { RefCell::new(None) };
}

const LEAVE: &str = "cerrar";

/// Lo que hace [`hide`], para los botones, y qué pasa después.
pub const HIDE: &str = if cfg!(windows) { "Esconder" } else { "Minimizar" };
pub const STILL_ON: &str = if cfg!(windows) {
    "Escondida, todo sigue en marcha y vuelve con su icono, junto al reloj o detrás de la flecha ^."
} else {
    "Minimizada, todo sigue en marcha."
};

/// Esconde la ventana. Sin el icono no habría cómo volver, así que va primero.
pub fn hide() -> Result<()> {
    if cfg!(not(windows)) {
        // Al cerrarla ya se quitó de la vista, y así no se podría volver a ella.
        window::show();
        window::minimize();
        return Ok(());
    }
    let icon = put().context("Windows no dejó poner el icono junto al reloj, así que la ventana se queda.")?;
    let window = dioxus::desktop::window();
    // Si no, el fuego seguiría dibujándose sin que nadie lo vea.
    let _ = window.webview.set_visible(false);
    window.set_visible(false);
    AWAY.set(Some(Away { window, icon }));
    Ok(())
}

fn put() -> Result<DioxusTray> {
    let menu = Menu::with_items(&[
        &MenuItem::with_id("abrir", "Abrir", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(LEAVE, "Apagar y cerrar", true, None),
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

/// La ventana vuelve y el icono se quita. Si no estaba escondida, no hace nada.
pub fn come_back() {
    let Some(away) = AWAY.take() else { return };
    let _ = away.window.webview.set_visible(true);
    away.window.set_visible(true);
    if !window::aside() {
        away.window.set_focus();
    }
}

/// Lo que se lee al pasar por encima.
fn told() -> String {
    let snap = engine().snapshot();
    let on = snap.servers.iter().filter(|s| s.phase.alive()).count();
    let there = match snap.guests.iter().find(|g| g.playing) {
        Some(friend) if on == 0 => format!("Jugando en {}", words::shorten(&friend.name, 40)),
        _ => words::overview(on, snap.servers.iter().map(|s| s.players.len()).sum()),
    };
    format!("{}\n{there}", window::TITLE)
}

/// Atiende el icono. `leave` es lo que pasa al elegir «Apagar y cerrar».
pub fn use_tray(mut leave: impl FnMut() + 'static) {
    use_tray_icon_event_handler(|event| match event {
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => come_back(),
        // Se pone al día al ir a leerlo: mientras tanto no lo ve nadie.
        TrayIconEvent::Enter { .. } => AWAY.with_borrow(|away| {
            if let Some(away) = away {
                let _ = away.icon.set_tooltip(Some(told()));
            }
        }),
        _ => {}
    });
    // Todos los menús comparten un solo aviso, y Dioxus se lo da al de la barra.
    use_muda_event_handler(move |event| {
        come_back();
        if *event.id() == LEAVE {
            leave();
        }
    });
}
