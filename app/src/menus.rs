//! El menú del botón derecho. Es el del navegador, y solo se le deja lo que sirve
//! para escribir y copiar: lo demás es de una página web, como volver atrás,
//! actualizar o imprimir. Si no queda nada, no sale.

use dioxus::desktop::window;
use dioxus::desktop::wry::WebViewExtWindows;
use std::sync::OnceLock;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR as SEPARATOR, ICoreWebView2_11, ICoreWebView2ContextMenuItemCollection,
};
use webview2_com::{ContextMenuRequestedEventHandler, take_pwstr};
use windows_core::{Interface, PWSTR, Result};

const USEFUL: [&str; 6] = ["undo", "redo", "cut", "copy", "paste", "selectAll"];
/// Cómo se apunta una raya entre dos grupos.
const LINE: &str = "-";

/// Quien se entera en un ensayo de lo que traería. Ahí no llega a salir: aunque la
/// ventana esté fuera de la pantalla, Windows lo pinta dentro.
pub static TOLD: OnceLock<fn(&str)> = OnceLock::new();

/// Se llama una vez, con la página ya abierta.
pub fn trim() -> Result<()> {
    let page = window().webview.webview();
    let Ok(chooses) = page.cast::<ICoreWebView2_11>() else {
        // Un navegador de antes de 2022 no deja elegir qué trae: mejor ninguno.
        return unsafe { page.Settings()?.SetAreDefaultContextMenusEnabled(false) };
    };
    let asked = ContextMenuRequestedEventHandler::create(Box::new(|_, menu| {
        let Some(menu) = menu else { return Ok(()) };
        let left = unsafe { keep_useful(&menu.MenuItems()?)? };
        let told = TOLD.get().inspect(|told| told(&left.join(" ")));
        if left.is_empty() || told.is_some() {
            unsafe { menu.SetHandled(true)? };
        }
        Ok(())
    }));
    unsafe { chooses.add_ContextMenuRequested(&asked, &mut 0) }
}

/// Quita lo demás y dice qué quedó.
unsafe fn keep_useful(items: &ICoreWebView2ContextMenuItemCollection) -> Result<Vec<String>> {
    let mut left: Vec<String> = Vec::new();
    unsafe {
        let (mut at, mut count) = (0, 0);
        items.Count(&mut count)?;
        while at < count {
            let item = items.GetValueAtIndex(at)?;
            let (mut name, mut kind) = (PWSTR::null(), Default::default());
            item.Name(&mut name)?;
            item.Kind(&mut kind)?;
            let name = if kind == SEPARATOR { LINE.to_string() } else { take_pwstr(name) };
            // Una raya solo separa si ya hay algo encima.
            let stays = if name == LINE { left.last().is_some_and(|last| last != LINE) } else { USEFUL.contains(&name.as_str()) };
            if stays {
                left.push(name);
                at += 1;
            } else {
                items.RemoveValueAtIndex(at)?;
                count -= 1;
            }
        }
        if left.last().is_some_and(|last| last == LINE) {
            items.RemoveValueAtIndex(count - 1)?;
            left.pop();
        }
    }
    Ok(left)
}
