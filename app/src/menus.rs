//! The right-click menu. It is the browser's, and only what is for typing and copying is left in
//! it: the rest belongs to a web page, such as going back, reloading or printing. If nothing is
//! left, it does not appear.

use dioxus::desktop::window;
use dioxus::desktop::wry::WebViewExtWindows;
use std::sync::OnceLock;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR as SEPARATOR, ICoreWebView2_11, ICoreWebView2ContextMenuItemCollection,
};
use webview2_com::{ContextMenuRequestedEventHandler, take_pwstr};
use windows_core::{Interface, PWSTR, Result};

const USEFUL: [&str; 6] = ["undo", "redo", "cut", "copy", "paste", "selectAll"];
/// How a divider between two groups is recorded.
const LINE: &str = "-";

/// What learns in a rehearsal what it would contain. There it never appears: even with the window
/// off screen, Windows paints it inside.
pub static TOLD: OnceLock<fn(&str)> = OnceLock::new();

/// Called once, with the page already open.
pub fn trim() -> Result<()> {
    let page = window().webview.webview();
    let Ok(chooses) = page.cast::<ICoreWebView2_11>() else {
        // A browser from before 2022 does not allow choosing what it contains: better none at all.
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

/// Removes the rest and says what stayed.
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
            // A divider only separates if there is already something above.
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
