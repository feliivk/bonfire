//! The system window: how it looks, what it loads and what happens when it is closed.

use crate::app::turning_off;
use crate::{engine, pics};
use dioxus::desktop::tao::dpi::{LogicalSize, PhysicalPosition};
use dioxus::desktop::tao::window::{Theme, Window};
use dioxus::desktop::{Config, WindowBuilder, WindowCloseBehaviour, icon_from_memory, window};
use dioxus::prelude::*;
use engine::shortcut::Order;
use engine::update;
use i18n::{Language, t};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};

pub const TITLE: &str = "bonfire";
pub const ICON: &[u8] = include_bytes!("../assets/bonfire.png");
/// The color of `--color-night`, for what shows before the page loads.
const NIGHT: (u8, u8, u8) = (11, 20, 27);

/// What another bonfire finds this window by. The title will not do: a folder open in Explorer may
/// be called the same.
#[cfg(windows)]
const CLASS: &str = "BonfireVentana";

/// Goes before the process number of the program this one takes over from.
pub const AFTER: &str = "--tras";
/// What it reopens with after updating. Only needed in rehearsals.
pub static AGAIN: OnceLock<Vec<String>> = OnceLock::new();

/// What the shortcuts asked for and the window has not done yet.
static ORDERS: Mutex<VecDeque<Order>> = Mutex::new(VecDeque::new());
static ORDERED: Notify = Notify::const_new();

pub fn give(order: Order) {
    ORDERS.lock().unwrap().push_back(order);
    ORDERED.notify_one();
}

/// Waits for something to be asked from outside.
pub async fn next_order() -> Order {
    loop {
        if let Some(order) = ORDERS.lock().unwrap().pop_front() {
            return order;
        }
        ORDERED.notified().await;
    }
}

/// Notifies when someone clicks the X.
static CLOSING: Notify = Notify::const_new();
/// How many times it was clicked, and up to which one the page has heard about.
static PRESSED: AtomicU32 = AtomicU32::new(0);
static HEARD: AtomicU32 = AtomicU32::new(0);
/// How long to wait for the page to answer before giving it up as down.
const PATIENCE: Duration = Duration::from_secs(4);
/// Notifies when it is minimized and has to go next to the clock.
pub static MINIMIZING: Notify = Notify::const_new();
/// Notifies when Windows is shutting down and there is saving to do first.
pub static ENDING: Notify = Notify::const_new();
/// Everything is off now: next time it really closes.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// It was opened along with the PC, and starts next to the clock.
static HIDDEN: AtomicBool = AtomicBool::new(false);
/// It is a rehearsal: it stays off screen, takes focus from nobody and puts nothing on the taskbar
/// or next to the clock.
static ASIDE: AtomicBool = AtomicBool::new(false);

/// Waits for someone to click the X, and for the page to answer: this keeps running even if the
/// page has crashed, and then nobody would see the question.
pub async fn closing() {
    loop {
        CLOSING.notified().await;
        let mut page = document::eval("dioxus.send(1)");
        if let Ok(Ok(1)) = timeout(PATIENCE, page.recv::<u8>()).await {
            HEARD.store(PRESSED.load(Ordering::Relaxed), Ordering::Relaxed);
            return;
        }
    }
}

/// The page is what asks whether to close. If the browser crashed, there is nobody to ask: a
/// Windows notice does it, so that there is still a way out.
fn press_close() {
    let this = PRESSED.fetch_add(1, Ordering::Relaxed) + 1;
    CLOSING.notify_one();
    tokio::spawn(async move {
        sleep(PATIENCE + Duration::from_secs(1)).await;
        let heard = || HEARD.load(Ordering::Relaxed) >= this;
        if heard() || PRESSED.load(Ordering::Relaxed) > this {
            return;
        }
        let question = t!("The window stopped working. Save the worlds, turn off the servers and close?");
        if tokio::task::spawn_blocking(|| agrees(question)).await.unwrap_or(false) && !heard() {
            stop_all().await;
            std::process::exit(0);
        }
    });
}

pub fn stay_aside() {
    ASIDE.store(true, Ordering::Relaxed);
}

pub fn aside() -> bool {
    ASIDE.load(Ordering::Relaxed)
}

/// What the browser brings by default and gets in the way here.
const SCRIPT: &str = r#"
document.documentElement.spellcheck = false;
// The right button on an address, a code or a line selects all of it, unless something was
// already selected there. That way its menu brings “Copy”.
addEventListener('contextmenu', e => {
  const line = e.target.closest('.address, .code, .log [data-level], .prose :is(h3, p, li)'), chosen = getSelection();
  const under = r => e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
  if (line && (chosen.isCollapsed || ![...chosen.getRangeAt(0).getClientRects()].some(under))) chosen.selectAllChildren(line);
}, true);
for (const kind of ['dragover', 'drop']) addEventListener(kind, e => e.preventDefault());
// With the wheel, a link would open in a loose window and not in the browser.
addEventListener('auxclick', e => {
  const link = e.button === 1 && e.target.closest('a[href]');
  if (!link) return;
  e.preventDefault();
  link.click();
}, true);
addEventListener('keydown', e => {
  if (e.key === 'F5' || e.key === 'F7' || ((e.ctrlKey || e.metaKey) && 'rpjgu'.includes(e.key.toLowerCase()))) e.preventDefault();
}, true);
// How much one dot of the screen measures, so that the pixels of the drawing take up whole
// dots. It changes when moving to another monitor and with the size in the settings.
(function dot() {
  document.documentElement.style.setProperty('--dot', 1 / devicePixelRatio + 'px');
  matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener('change', dot, { once: true });
})();
// A drawing that does not arrive lets the one behind it be seen.
for (const kind of ['error', 'load']) addEventListener(kind, e => {
  if (e.target.tagName === 'IMG') e.target.toggleAttribute('data-broken', kind === 'error');
}, true);
// Menus are walked with the arrows, and on closing them focus goes back to where it was.
window.menu = {
  items: () => [...document.querySelectorAll('.menu [role=menuitem]:not(:disabled)')],
  open() { this.from = document.activeElement; this.items()[0]?.focus({ preventScroll: true }); },
  close() { this.from?.focus({ preventScroll: true }); this.from = null; },
};
// On removing a dialog the focus would be lost: it goes back to where it was on opening it.
window.dialogs = {
  open() {
    // There may be another one open underneath, as when pressing the X with one in sight.
    const one = document.querySelector('dialog:not([open])');
    if (!one) return;
    one.from = document.activeElement === document.body ? this.last : document.activeElement;
    one.showModal();
  },
};
new MutationObserver(changes => {
  const gone = changes.flatMap(c => [...c.removedNodes]).filter(n => n.tagName === 'DIALOG' && n.from).pop();
  if (!gone) return;
  dialogs.last = gone.from;
  if (document.activeElement === document.body) gone.from.focus({ preventScroll: true });
}).observe(document.documentElement, { childList: true, subtree: true });
// Clicking outside twice while one is busy closes it without asking. It comes back.
addEventListener('close', e => {
  if (e.target.tagName === 'DIALOG') setTimeout(() => e.target.isConnected && !e.target.open && e.target.showModal(), 60);
}, true);
addEventListener('keydown', e => {
  const veil = document.querySelector('.menu-veil');
  if (!veil) return;
  const all = menu.items(), at = all.indexOf(document.activeElement);
  const to = { ArrowDown: at + 1, ArrowUp: Math.max(at, 0) - 1, Home: 0, End: -1 }[e.key];
  if (to !== undefined) all.at(to % all.length)?.focus();
  else if (e.key === 'Escape' || e.key === 'Tab') veil.click();
  else return;
  e.preventDefault();
}, true);
"#;

fn head() -> String {
    format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{}\"><link rel=\"icon\" href=\"data:,\"><style>{}{}{}</style><script>document.documentElement.lang = '{}';{SCRIPT}</script>",
        pics::policy(),
        pics::css(),
        include_str!("../assets/tokens.css"),
        include_str!("../assets/app.css"),
        Language::current().code()
    )
}

/// What is turned off is the same that wry turns off. What is turned on are scroll bars that go on
/// top: the others take up room and move the scene.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --enable-features=OverlayScrollbar,FluentOverlayScrollbar,FluentScrollbar";

/// Where no monitor reaches.
const NOWHERE: PhysicalPosition<i32> = PhysicalPosition::new(-20_000, 0);

/// With everything at 100%. Any narrower and the buttons do not fit.
const NARROWEST: f64 = 400.0;

/// In a rehearsal more arguments arrive for the browser.
pub fn launch(root: fn() -> Element, hidden: bool, rehearsal: Option<String>) -> ! {
    HIDDEN.store(hidden, Ordering::Relaxed);
    let mut window = WindowBuilder::new()
        .with_title(TITLE)
        .with_visible(!hidden)
        .with_inner_size(LogicalSize::new(1180.0, 780.0))
        .with_min_inner_size(LogicalSize::new(NARROWEST, 480.0))
        // It is always night: with the light theme, the title bar buttons would not be visible.
        .with_theme(Some(Theme::Dark))
        // Dioxus always keeps it on top during development.
        .with_always_on_top(false);
    if aside() {
        window = window.with_position(NOWHERE).with_focused(false).with_focusable(false);
    }
    #[cfg(windows)]
    {
        use dioxus::desktop::tao::platform::windows::WindowBuilderExtWindows;
        window = window.with_window_classname(CLASS).with_skip_taskbar(aside());
    }
    let config = Config::new()
        .with_window(window)
        .with_menu(None)
        .with_icon(icon_from_memory(ICON).expect("the icon is a PNG"))
        .with_custom_head(head())
        .with_background_color((NIGHT.0, NIGHT.1, NIGHT.2, 255))
        .with_data_directory(engine().folder().join("ventana"))
        .with_disable_drag_drop_handler(true)
        // On Windows what it contains is chosen, in `menus.rs`.
        .with_disable_context_menu(cfg!(not(windows)))
        .with_close_behaviour(WindowCloseBehaviour::WindowHides)
        .with_tray_icon_show_window_on_click(false)
        // The language is the one of bonfire and not the one of Windows: the hours that are
        // written go like the ones that are shown. With another one, from the next time.
        .with_windows_browser_args(format!(
            "--lang={} {BROWSER_ARGS} {}",
            Language::current().code(),
            rehearsal.unwrap_or_default()
        ))
        .with_on_window(move |window, _| {
            if aside() {
                // On creating it, a position with no monitor is ignored, and it would show up in
                // view.
                window.set_outer_position(NOWHERE);
            } else {
                fit(&window);
            }
            #[cfg(windows)]
            native::dress(&window);
        });
    dioxus::desktop::launch::launch_virtual_dom(VirtualDom::new(root), config)
}

/// On small screens, make it fit whole and centered.
fn fit(window: &Window) {
    let Some(screen) = window.current_monitor() else { return };
    let (scale, size) = (screen.scale_factor(), screen.size());
    let (most_wide, most_high) = (f64::from(size.width) / scale - 40.0, f64::from(size.height) / scale - 110.0);
    if most_wide < 1180.0 || most_high < 780.0 {
        window.set_inner_size(LogicalSize::new(most_wide.min(1180.0), most_high.min(780.0)));
    }
    // On Linux the desktop places it, and its size is not yet known here.
    if cfg!(not(windows)) {
        return;
    }
    let outer = window.outer_size();
    let spare = (size.width.saturating_sub(outer.width), size.height.saturating_sub(outer.height));
    window.set_outer_position(PhysicalPosition::new(
        screen.position().x + spare.0 as i32 / 2,
        screen.position().y + spare.1 as i32 / 3,
    ));
}

/// Outside Windows the close cannot be held back: the window hides, and if something is on it comes
/// out again to ask.
pub fn use_close_button() {
    #[cfg(not(windows))]
    dioxus::desktop::use_wry_event_handler(|event, _| {
        use dioxus::desktop::tao::event::{Event, WindowEvent};
        if matches!(event, Event::WindowEvent { event: WindowEvent::CloseRequested, .. }) {
            press_close();
        }
    });
}

pub fn show() {
    let window = window();
    window.set_visible(true);
    #[cfg(windows)]
    native::restore(&window);
    #[cfg(not(windows))]
    window.set_minimized(false);
}

pub fn minimize() {
    window().set_minimized(true);
}

pub fn starts_hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

/// Enlarges or shrinks everything in the window. An odd number in the settings file would leave it
/// unusable.
pub fn zoom(percent: u16) {
    let factor = f64::from(percent.clamp(50, 200)) / 100.0;
    let window = window();
    window.set_zoom_level(factor);
    window.set_min_inner_size(Some(LogicalSize::new(NARROWEST * factor, 480.0)));
}

/// Each server has its own limit, and saving a large world takes minutes. This one is in case
/// something gets stuck.
async fn stop_all() {
    let limit = if turning_off(&engine().snapshot()).is_empty() { 60 } else { 1200 };
    let _ = timeout(Duration::from_secs(limit), tokio::spawn(engine().shutdown())).await;
}

/// Turns off whatever is left and closes the program. With `next`, that other one takes over.
pub async fn leave(next: Option<&Path>) {
    stop_all().await;
    if let Some(program) = next {
        let open = || {
            let mut start = std::process::Command::new(program);
            start.args(AGAIN.get().into_iter().flatten()).args([AFTER, &std::process::id().to_string()]).spawn()
        };
        // Sometimes the antivirus will not let it open.
        if let Err(e) = open() {
            if update::back(program).is_ok() {
                complain(&t!("Windows didn't let the new version open, so the one you had comes back.\n\n{e}"));
                let _ = open();
            } else {
                complain(&t!("The new version is installed, but it couldn't be opened. Open it yourself.\n\n{e}"));
            }
        }
    }
    LEAVING.store(true, Ordering::Relaxed);
    let window = window();
    window.set_close_behavior(WindowCloseBehaviour::WindowCloses);
    window.close();
}

/// A notice from the system, for when there is no window to report it in.
pub fn complain(text: &str) {
    notice(text, false);
}

fn agrees(question: &str) -> bool {
    notice(question, true)
}

/// Waits for an answer, and says whether it was a yes. In a rehearsal it shows on nobody's screen:
/// it is written down.
fn notice(text: &str, asks: bool) -> bool {
    if aside() {
        eprintln!("warning: {text}");
        return true;
    }
    #[cfg(target_os = "linux")]
    return gtk_notice(text, asks);
    #[cfg(not(target_os = "linux"))]
    {
        use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
        let buttons = if asks { MessageButtons::YesNo } else { MessageButtons::Ok };
        let told = MessageDialog::new().set_title(TITLE).set_description(text).set_buttons(buttons);
        told.show() == MessageDialogResult::Yes
    }
}

/// On Linux `rfd` leaves notices to `zenity`, which many desktops do not bring, and without it
/// nobody would see them. The window is drawn with GTK, so that one is always there.
#[cfg(target_os = "linux")]
fn gtk_notice(text: &str, asks: bool) -> bool {
    use gtk::prelude::*;
    use gtk::{ButtonsType, DialogFlags, MessageDialog, MessageType, ResponseType};
    let words = text.to_string();
    let show = move || {
        let buttons = if asks { ButtonsType::YesNo } else { ButtonsType::Ok };
        let told = MessageDialog::new(None::<&gtk::Window>, DialogFlags::MODAL, MessageType::Warning, buttons, &words);
        told.set_title(TITLE);
        let answer = told.run();
        told.hide();
        answer == ResponseType::Yes
    };
    // It can only be used from the thread that got it ready, which is the window's.
    if gtk::is_initialized() && !gtk::is_initialized_main_thread() {
        let (answer, heard) = std::sync::mpsc::channel();
        gtk::glib::MainContext::default().invoke(move || _ = answer.send(show()));
        return heard.recv().unwrap_or(false);
    }
    if gtk::init().is_err() {
        eprintln!("{text}");
        return false;
    }
    show()
}

/// The Microsoft page where it is downloaded.
const WEBVIEW: &str = "https://developer.microsoft.com/microsoft-edge/webview2/consumer/";

/// The window is drawn with the browser that comes with Windows. If it is missing, Dioxus would
/// close without a word.
pub fn can_open() -> bool {
    if dioxus::desktop::wry::webview_version().is_ok() {
        return true;
    }
    let question = t!(
        "This Windows is missing WebView2, the Microsoft component that draws the window. Install it and open bonfire again.\n\nOpen the page to download it?"
    );
    if agrees(question) {
        crate::ui::browse(WEBVIEW);
    }
    false
}

/// Makes libraries requested by name come from the Windows folder, not from this program's. Goes
/// before everything else. `build.rs` does the same with those loaded before getting here.
pub fn trust_only_windows() {
    #[cfg(windows)]
    native::trust_only_windows();
}

/// Brings to the front the bonfire already open with that folder and passes it what was asked.
pub fn bring_to_front(folder: &Path, order: Option<&Order>) -> bool {
    #[cfg(windows)]
    return native::bring_to_front(folder, order);
    #[cfg(not(windows))]
    {
        let _ = (folder, order);
        false
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::tray;
    use dioxus::desktop::tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
    use windows_sys::Win32::System::Shutdown::ShutdownBlockReasonCreate;
    use windows_sys::Win32::System::Threading::SetProcessShutdownParameters;
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, IsIconic, IsWindowVisible, PostMessageW, SC_KEYMENU, SC_MINIMIZE, SMTO_ABORTIFHUNG, SW_RESTORE, SW_SHOW,
        SW_SHOWNOACTIVATE, SendMessageTimeoutW, SetForegroundWindow, ShowWindow, WM_APP, WM_CLOSE, WM_COPYDATA,
        WM_QUERYENDSESSION, WM_SYSCOMMAND,
    };

    /// Tells our messages apart from other programs'.
    const OURS: usize = 0xB0F1_4E01;
    /// A long Windows path and a server name fit with room to spare.
    const LONGEST: u32 = 4096;
    /// Asks to come back from next to the clock. Kept separate because the browser cannot be
    /// touched while another program is being served.
    const BACK: u32 = WM_APP + 0x0F1;
    /// Windows warns those with a higher number first. The rest have 0x280: that way the world is
    /// saved before it closes Java.
    const FIRST: u32 = 0x3FF;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn trust_only_windows() {
        // SAFETY: takes no pointers, and is called before starting other threads.
        unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    }

    /// Title bar in the color of the night, and a notice when the X is clicked.
    pub fn dress(window: &Window) {
        let hwnd = window.hwnd() as HWND;
        let colors =
            [(DWMWA_USE_IMMERSIVE_DARK_MODE, 1u32), (DWMWA_CAPTION_COLOR, u32::from_le_bytes([NIGHT.0, NIGHT.1, NIGHT.2, 0]))];
        // SAFETY: `hwnd` belongs to this window and outlives the calls; each value is a 4-byte
        // integer, as declared. Windows 10 does not know the color and returns an error that does
        // not matter.
        unsafe {
            for (what, value) in colors {
                DwmSetWindowAttribute(hwnd, what as u32, (&raw const value).cast(), 4);
            }
            SetWindowSubclass(hwnd, Some(guard), 1, 0);
            SetProcessShutdownParameters(FIRST, 0);
        }
    }

    /// Takes it off the taskbar. tao is not asked, since it does not learn of every way of
    /// minimizing it.
    pub fn restore(window: &Window) {
        unfold(window.hwnd() as HWND);
    }

    /// Only if it is minimized: otherwise it would stop being maximized.
    fn unfold(hwnd: HWND) {
        // SAFETY: with a window that no longer exists, Windows does nothing.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, if aside() { SW_SHOWNOACTIVATE } else { SW_RESTORE });
            }
        }
    }

    unsafe extern "system" fn guard(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if message == WM_CLOSE && !LEAVING.load(Ordering::Relaxed) {
            // Next to the clock the page is stopped, and cannot be asked. SAFETY: it is a message
            // with no data for this same window.
            unsafe { PostMessageW(hwnd, BACK, 0, 0) };
            press_close();
            return 0;
        }
        if message == BACK {
            tray::come_back();
            return 0;
        }
        let asked = |what: u32| message == WM_SYSCOMMAND && w & 0xFFF0 == what as usize;
        if asked(SC_MINIMIZE) && engine().prefs().minimize_to_tray {
            MINIMIZING.notify_one();
            return 0;
        }
        // Releasing Alt opens the window menu, which is not visible here. The browser waits for it
        // to close, and the page stays stopped until the next click. With Alt and the space bar it
        // does open: `l` carries that key.
        if asked(SC_KEYMENU) && l == 0 {
            return 0;
        }
        if message == WM_QUERYENDSESSION && engine().snapshot().servers.iter().any(|s| s.phase.alive()) {
            save_first(hwnd);
            return 0;
        }
        if message == WM_COPYDATA {
            // SAFETY: with this message, `l` points to a structure that Windows keeps alive while
            // it is handled.
            if let Some(text) = unsafe { (l as *const COPYDATASTRUCT).as_ref().and_then(|data| words(data)) } {
                let ours = hear(text);
                if ours {
                    // SAFETY: it is a message with no data for this same window.
                    unsafe { PostMessageW(hwnd, BACK, 0, 0) };
                }
                return LRESULT::from(ours);
            }
        }
        // SAFETY: it is the call Windows asks for with whatever is not handled here.
        unsafe { DefSubclassProc(hwnd, message, w, l) }
    }

    /// Windows is shutting down with a server on: it is asked to wait, everything is saved and the
    /// program exits. The page is not counted on, as it may be hidden.
    fn save_first(hwnd: HWND) {
        let why = wide(t!("Saving the worlds. It closes by itself when it finishes."));
        // SAFETY: the text ends in zero and Windows copies it; the message is for this same window.
        // It has to be in view: otherwise Windows does not wait.
        unsafe {
            ShutdownBlockReasonCreate(hwnd, why.as_ptr());
            PostMessageW(hwnd, BACK, 0, 0);
        }
        ENDING.notify_one();
        tokio::spawn(async {
            stop_all().await;
            std::process::exit(0);
        });
    }

    /// The text of one of our messages. Anyone can send it, so nothing is taken on trust.
    ///
    /// # Safety `data` must come from a `WM_COPYDATA` that is being handled.
    unsafe fn words(data: &COPYDATASTRUCT) -> Option<&str> {
        if data.dwData != OURS || data.lpData.is_null() || data.cbData > LONGEST {
            return None;
        }
        // SAFETY: Windows copied `cbData` bytes into `lpData` for this process.
        let raw = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
        std::str::from_utf8(raw).ok()
    }

    /// The first line is the folder the asker is looking for; the rest, what they ask. Answers
    /// whether that folder is this window's.
    fn hear(text: &str) -> bool {
        let mut lines = text.split('\n');
        let ours = lines.next().is_some_and(|folder| Path::new(folder) == engine().folder());
        if let Some(order) = Order::read(lines.map(String::from)).filter(|_| ours) {
            give(order);
        }
        ours
    }

    pub fn bring_to_front(folder: &Path, order: Option<&Order>) -> bool {
        let class = wide(CLASS);
        let mut text = folder.to_string_lossy().into_owned();
        for word in order.iter().flat_map(|o| o.words()) {
            text = format!("{text}\n{word}");
        }
        let data = COPYDATASTRUCT { dwData: OURS, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
        let mut hwnd = std::ptr::null_mut();
        loop {
            let mut ours = 0;
            // SAFETY: the name ends in zero, and both it and the message stay alive during the
            // calls, which wait for the reply.
            unsafe {
                hwnd = FindWindowExW(std::ptr::null_mut(), hwnd, class.as_ptr(), std::ptr::null());
                if hwnd.is_null() {
                    return false;
                }
                SendMessageTimeoutW(hwnd, WM_COPYDATA, 0, (&raw const data) as LPARAM, SMTO_ABORTIFHUNG, 3000, &mut ours);
                if ours == 1 {
                    if IsWindowVisible(hwnd) == 0 {
                        ShowWindow(hwnd, SW_SHOW);
                    }
                    unfold(hwnd);
                    if !aside() {
                        SetForegroundWindow(hwnd);
                    }
                    return true;
                }
            }
        }
    }
}
