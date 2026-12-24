//! The pieces all screens share.

use crate::camp::Spark;
use crate::pics;
use dioxus::prelude::*;
use engine::art::Flame;
use engine::land::Land;
use i18n::{mark, t, tr};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time::sleep;

// ── Notices ─────────────────────────────────────────────────────

#[derive(Clone, PartialEq)]
pub struct Toast {
    pub id: usize,
    pub good: bool,
    pub text: String,
}

pub static TOASTS: GlobalSignal<Vec<Toast>> = Signal::global(Vec::new);
static VOICE: OnceLock<mpsc::UnboundedSender<Toast>> = OnceLock::new();

fn toast(good: bool, text: String) {
    if let Some(voice) = VOICE.get() {
        let _ = voice.send(Toast { id: next(), good, text });
    }
}

/// Reports a failure. Can be called from any thread.
pub fn tell(text: String) {
    toast(false, text);
}

/// Reports something that went well, only when it cannot be seen in the window itself.
pub fn say(text: String) {
    toast(true, text);
}

pub fn next() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Hears what `tell` and `say` report. It belongs to the root: whatever is inside is mounted again
/// on changing the language, and there is only one voice to hear.
pub fn use_notices() {
    use_future(|| async {
        let (voice, mut heard) = mpsc::unbounded_channel();
        let _ = VOICE.set(voice);
        while let Some(toast) = heard.recv().await {
            let mut toasts = TOASTS.write();
            // Repeating the same failure does not fill the screen.
            toasts.retain(|t| t.text != toast.text);
            toasts.push(toast);
            let extra = toasts.len().saturating_sub(3);
            toasts.drain(..extra);
        }
    });
}

#[component]
pub fn Toasts() -> Element {
    rsx! {
        div { class: "toasts", role: "alert",
            for toast in TOASTS() {
                Told { key: "{toast.id}", toast }
            }
        }
    }
}

/// Goes away by itself once there has been time to read it, unless someone is looking at it.
#[component]
fn Told(toast: Toast) -> Element {
    let mut held = use_signal(|| false);
    let id = toast.id;
    let close = move || TOASTS.write().retain(|t| t.id != id);
    let enough = Duration::from_millis(6000 + 60 * toast.text.chars().count() as u64);
    use_future(move || async move {
        sleep(enough).await;
        while held() {
            sleep(Duration::from_millis(500)).await;
        }
        close();
    });
    rsx! {
        div {
            class: "toast",
            "data-good": if toast.good { "" },
            onmouseenter: move |_| held.set(true),
            onmouseleave: move |_| held.set(false),
            Icon { svg: if toast.good { icon::CHECK } else { icon::WARNING } }
            p { "{toast.text}" }
            button {
                class: "btn btn-quiet btn-s btn-icon",
                aria_label: t!("Close the notice"),
                onclick: move |_| close(),
                Icon { svg: icon::CLOSE }
            }
        }
    }
}

// ── Asking things of the engine ─────────────────────────────────

/// Does something to the end even if the page changes. If it fails, reports it.
pub async fn attempt<T: Send + 'static>(work: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> Option<T> {
    let task = tokio::spawn(async move { work.await.map_err(|e| tell(engine::explain(&e))).ok() });
    task.await.ok().flatten()
}

/// The same from a button: while it lasts, `busy` is true.
pub fn go<T: Send + 'static>(
    mut busy: Signal<bool>,
    work: impl Future<Output = anyhow::Result<T>> + Send + 'static,
    then: impl FnOnce(T) + 'static,
) {
    if busy() {
        return;
    }
    busy.set(true);
    spawn(async move {
        let done = attempt(work).await;
        busy.set(false);
        if let Some(value) = done {
            then(value);
        }
    });
}

/// Asks again. While the answer is pending, it shows that it is searching.
pub fn again<T: 'static>(mut asked: Resource<T>) {
    asked.clear();
    asked.restart();
}

/// For what is done on the spot.
pub fn check<T>(result: anyhow::Result<T>) -> Option<T> {
    result.map_err(|e| tell(engine::explain(&e))).ok()
}

pub fn js(script: &str) {
    document::eval(script);
}

/// In rehearsals nothing opens on anyone's PC: this gets told instead. Their clipboard is not
/// touched either.
pub static OPENS: OnceLock<fn(&str)> = OnceLock::new();
static COPIED: Mutex<String> = Mutex::new(String::new());

/// Opens a folder, or points to a file inside its own.
pub fn reveal(path: &std::path::Path) {
    if hurried(&path.display().to_string()) {
        return;
    }
    if let Some(told) = OPENS.get() {
        return told(&path.display().to_string());
    }
    let mut command = if cfg!(windows) {
        let mut c = std::process::Command::new(engine::programs::explorer());
        if path.is_file() {
            c.arg("/select,");
        }
        c.arg(path);
        c
    } else {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let mut c = std::process::Command::new(opener);
        c.arg(if path.is_file() { path.parent().unwrap_or(path) } else { path });
        c
    };
    // Otherwise, closing the terminal bonfire was opened from would close the folder too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    match command.spawn() {
        Err(e) => tell(t!("Couldn't open {path}: {e}", path = path.display())),
        // The Explorer ends with an error even when it opens the folder.
        #[cfg(windows)]
        Ok(_) => {}
        #[cfg(not(windows))]
        Ok(opener) => {
            let path = path.display().to_string();
            std::thread::spawn(move || {
                if gave_up(opener, Duration::from_secs(5)) {
                    tell(t!("Couldn't open {path}"));
                }
            });
        }
    }
}

/// On Linux, whoever opens a folder only says that it could not when it ends. It is waited for in
/// any case: until someone asks how it ended, the system keeps it in its list. After `soon` it no
/// longer counts: in some desktops it lasts as long as the folder is open.
#[cfg(any(not(windows), test))]
fn gave_up(mut opener: std::process::Child, soon: Duration) -> bool {
    let start = Instant::now();
    opener.wait().is_ok_and(|end| !end.success()) && start.elapsed() < soon
}

/// With a double click, or with Enter held down, the same thing would open many times.
fn hurried(what: &str) -> bool {
    static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);
    let before = LAST.lock().unwrap().replace((what.into(), Instant::now()));
    before.is_some_and(|(that, at)| that == what && at.elapsed() < Duration::from_secs(1))
}

/// Opens a page in the user's browser.
pub fn browse(page: &str) {
    if hurried(page) {
        return;
    }
    let open = |page: &str| {
        if webbrowser::open(page).is_err() {
            tell(t!("Couldn't open your browser.").into());
        }
    };
    OPENS.get().map_or_else(|| open(page), |told| told(page));
}

/// A link to a page. All of them are these: Dioxus opens the ones written with `a` by itself, in
/// rehearsals too.
#[component]
pub fn Link(page: String, #[props(default = "link")] class: &'static str, children: Element) -> Element {
    let open = page.clone();
    rsx! {
        a { class, href: "{page}",
            onclick: move |e| {
                e.prevent_default();
                browse(&open);
            },
            {children}
        }
    }
}

/// Uses the clipboard. On Linux what was copied disappears along with whoever copied it, so it is
/// kept open.
fn clipboard<T>(work: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Result<T, arboard::Error> {
    static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
    let mut open = CLIPBOARD.lock().unwrap();
    if open.is_none() {
        *open = Some(arboard::Clipboard::new()?);
    }
    let result = work(open.as_mut().unwrap());
    if result.is_err() {
        *open = None;
    }
    result
}

const BUSY: &str = mark!("Another program is using the clipboard. Try again.");

fn copy(text: &str) -> bool {
    if OPENS.get().is_some() {
        *COPIED.lock().unwrap() = text.into();
        return true;
    }
    clipboard(|c| c.set_text(text)).map_err(|_| tell(tr(BUSY).into())).is_ok()
}

/// What was copied elsewhere, if it is text.
pub async fn paste() -> Option<String> {
    if OPENS.get().is_some() {
        return Some(COPIED.lock().unwrap().clone());
    }
    // With a clipboard of its own: if this one gets stuck, copying still works.
    match read_within(Duration::from_secs(4), || arboard::Clipboard::new()?.get_text()).await {
        Some(Ok(text)) => Some(text),
        Some(Err(arboard::Error::ContentNotAvailable)) => {
            tell(t!("What you copied is not text. Copy the code again.").into());
            None
        }
        Some(Err(_)) | None => {
            tell(tr(BUSY).into());
            None
        }
    }
}

/// Reads outside the window's thread, and does not wait forever. On Wayland what was copied is
/// handed over by whoever copied it: if it was this window, that same thread has to be free, and
/// another program may never do it.
async fn read_within<T: Send + 'static>(limit: Duration, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::time::timeout(limit, tokio::task::spawn_blocking(work)).await.ok()?.ok()
}

// ── Pieces ──────────────────────────────────────────────────────

/// Pixelarticons, MIT license.
pub mod icon {
    macro_rules! icons {
        ($($name:ident = $file:literal),* $(,)?) => {
            $(pub const $name: &str = include_str!(concat!("../assets/icons/", $file, ".svg"));)*
        };
    }
    icons! {
        ARCHIVE = "archive", CHECK = "check", CHEVRON = "chevron-down", CLOSE = "close", COPY = "copy", DOWNLOAD = "download",
        EDIT = "pencil", FOLDER = "folder", GEAR = "gear", HOME = "home", IMAGE = "image", INFO = "circle-info", JOIN = "login",
        LINK = "external-link", MONITOR = "monitor", MORE = "more-horizontal", PACKAGE = "package", PLAY = "play", PLUS = "plus",
        POWER = "power",
        RELOAD = "reload", SEARCH = "search", TRASH = "trash", UNDO = "undo", UPLOAD = "upload", WARNING = "warning-diamond",
    }
}

#[component]
pub fn Icon(svg: &'static str) -> Element {
    rsx! {
        span { class: "icon", aria_hidden: "true", dangerous_inner_html: svg }
    }
}

/// An image that may not arrive: then the icon behind it shows.
#[component]
pub fn Pic(src: String, #[props(default)] pixels: bool, #[props(default = icon::PACKAGE)] svg: &'static str) -> Element {
    rsx! {
        span { class: "pic", "data-pixels": if pixels { "" }, aria_hidden: "true",
            Icon { svg }
            if crate::pics::safe(&src) {
                img { src: "{src}", alt: "", loading: "lazy", decoding: "async", draggable: false }
            }
        }
    }
}

/// Three pixels that light up in turns.
#[component]
pub fn Wait() -> Element {
    rsx! {
        span { class: "wait", aria_hidden: "true", i {} i {} i {} }
    }
}

/// The server's fire, going out and giving off smoke. Next to the turn-off button is the three-dots
/// one, and the `Wait` dots got confused with it.
#[component]
pub fn Ebb() -> Element {
    rsx! {
        span { class: "ebb", aria_hidden: "true", b { i {} } i {} i {} }
    }
}

/// On copying, the button itself says it is done.
#[component]
pub fn CopyButton(text: Callback<(), String>, label: String, #[props(default)] class: String) -> Element {
    let mut copied = use_signal(|| false);
    rsx! {
        button {
            r#type: "button",
            class: "btn {class}",
            onclick: move |_| {
                if copy(&text.call(())) {
                    copied.set(true);
                    spawn(async move {
                        sleep(Duration::from_millis(2500)).await;
                        copied.set(false);
                    });
                }
            },
            Icon { svg: icon::COPY }
            span { class: "swap", aria_live: "polite",
                span { "data-away": if copied() { "" }, "{label}" }
                span { "data-away": if !copied() { "" }, {t!("Copied")} }
            }
        }
    }
}

/// Someone in a list, with their figure. Clicking it opens what can be done.
#[component]
pub fn Person(
    picture: String,
    name: String,
    state: String,
    /// A short detail, on the right.
    side: String,
    #[props(default)] away: bool,
    open: bool,
    ontoggle: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "person",
            aria_expanded: open,
            "data-away": if away { "" },
            onclick: move |_| ontoggle.call(()),
            img { src: "{picture}", alt: "" }
            div {
                strong { "{name}" }
                span { class: "small", "{state}" }
            }
            span { class: "person-side small muted nums", "{side}" }
            Icon { svg: icon::CHEVRON }
        }
    }
}

/// A settings line: what it is, what it changes and the control on the right. `code` is what it is
/// called in its file.
#[component]
pub fn Setting(
    label: String,
    #[props(default)] help: String,
    #[props(default)] code: String,
    #[props(default)] wide: bool,
    #[props(default)] r#for: String,
    children: Element,
) -> Element {
    rsx! {
        div { class: "setting", "data-wide": if wide { "" },
            div {
                if r#for.is_empty() {
                    span { class: "label", "{label}" }
                } else {
                    label { r#for: "{r#for}", "{label}" }
                }
                if !code.is_empty() {
                    code { class: "mono", "{code}" }
                }
                if !help.is_empty() {
                    p { "{help}" }
                }
            }
            {children}
        }
    }
}

/// Requests the change without the browser taking it for granted. If it cannot be saved, the switch
/// stays as it really is and does not show the opposite.
pub fn turn(e: &Event<MouseData>, ask: impl FnOnce()) {
    e.prevent_default();
    ask();
}

#[component]
pub fn Switch(
    label: String,
    #[props(default)] help: String,
    #[props(default)] code: String,
    on: bool,
    #[props(default)] locked: bool,
    onchange: EventHandler<bool>,
) -> Element {
    let id = use_hook(|| format!("interruptor-{}", next()));
    rsx! {
        div { class: "setting", "data-switch": "",
            div {
                label { r#for: "{id}", "{label}" }
                if !code.is_empty() {
                    code { class: "mono", "{code}" }
                }
                if !help.is_empty() {
                    p { id: "{id}-help", "{help}" }
                }
            }
            input {
                id: "{id}",
                class: "switch",
                r#type: "checkbox",
                role: "switch",
                aria_describedby: if !help.is_empty() { "{id}-help" },
                checked: on,
                disabled: locked,
                onclick: move |e| turn(&e, || onchange.call(!on)),
            }
        }
    }
}

/// A few options in view, one chosen.
#[component]
pub fn Segments(
    label: String,
    options: Vec<(String, String)>,
    value: String,
    #[props(default)] locked: bool,
    onchange: EventHandler<String>,
) -> Element {
    let group = use_hook(|| format!("group-{}", next()));
    rsx! {
        div { class: "segments", role: "radiogroup", aria_label: "{label}",
            for (id, name) in options {
                label { key: "{id}",
                    input {
                        r#type: "radio",
                        name: "{group}",
                        checked: id == value,
                        disabled: locked,
                        onclick: move |e| turn(&e, || onchange.call(id.clone())),
                    }
                    span { "{name}" }
                }
            }
        }
    }
}

#[component]
pub fn Stepper(
    label: String,
    value: i64,
    min: i64,
    max: i64,
    #[props(default)] unit: String,
    #[props(default = 1)] step: i64,
    onchange: EventHandler<i64>,
) -> Element {
    // Changes on every attempt so that out-of-range input reverts: drawing it again writes the
    // value back.
    let mut round = use_signal(|| 0);
    let _ = round();
    // With a huge range nobody steps one by one: it is only typed.
    let short = max.saturating_sub(min) <= 1000;
    let mut set = move |wanted: i64| {
        let new = wanted.clamp(min, max);
        if new != value {
            onchange.call(new);
        }
        round += 1;
    };
    rsx! {
        div { class: "stepper", role: "group", aria_label: "{label}",
            if short {
                button {
                    r#type: "button",
                    class: "btn",
                    aria_label: t!("Lower"),
                    disabled: value <= min,
                    onclick: move |_| set(value - step),
                    "−"
                }
            }
            input {
                class: "input",
                r#type: "number",
                inputmode: "numeric",
                aria_label: "{label}",
                min: "{min}",
                max: "{max}",
                value: "{value}",
                onchange: move |e| set(e.value().trim().parse().unwrap_or(value)),
            }
            if short {
                button {
                    r#type: "button",
                    class: "btn",
                    aria_label: t!("Raise"),
                    disabled: value >= max,
                    onclick: move |_| set(value + step),
                    "+"
                }
            }
            if !unit.is_empty() {
                span { class: "unit", "{unit}" }
            }
        }
    }
}

#[component]
pub fn Flames(value: Flame, onchange: EventHandler<Flame>) -> Element {
    let group = use_hook(|| format!("fuegos-{}", next()));
    rsx! {
        div { class: "flames", role: "radiogroup", aria_label: t!("Color of the fire"),
            for flame in Flame::ALL {
                label { key: "{flame.id()}", "data-flame": flame.id(), title: flame.label(),
                    input {
                        r#type: "radio",
                        name: "{group}",
                        aria_label: flame.label(),
                        checked: flame == value,
                        onclick: move |e| turn(&e, || onchange.call(flame)),
                    }
                    Spark { flame }
                }
            }
        }
    }
}

/// Where the server camps. All of them are shown by the light of the fire it has.
#[component]
pub fn Lands(value: Land, flame: Flame, onchange: EventHandler<Land>) -> Element {
    let group = use_hook(|| format!("landscapes-{}", next()));
    rsx! {
        div { class: "lands", role: "radiogroup", aria_label: t!("Landscape"),
            div {
                for land in Land::ALL {
                    label { key: "{land.id()}", "data-land": land.id(), title: land.label(),
                        input {
                            r#type: "radio",
                            name: "{group}",
                            aria_label: land.label(),
                            checked: land == value,
                            onclick: move |e| turn(&e, || onchange.call(land)),
                        }
                        img { src: pics::postcard(land, flame), alt: "" }
                    }
                }
            }
        }
    }
}

/// How much of the PC's memory is given to the server, in megabytes.
#[component]
pub fn Memory(value: u32, total: u32, onchange: EventHandler<u32>) -> Element {
    let (min, max) = (1024, total.saturating_sub(2048).max(2048) / 512 * 512);
    let mut draft = use_signal(|| value);
    use_effect(use_reactive!(|value| draft.set(value)));
    let fill = (draft().saturating_sub(min)) as f32 / (max - min) as f32 * 100.0;
    rsx! {
        div { class: "stack-s",
            div { class: "spread",
                span { class: "nums", "{crate::words::memory(draft())}" }
                span { class: "small muted nums", {t!("of your PC's {memory}", memory = crate::words::memory(total / 1024 * 1024))} }
            }
            input {
                class: "range",
                r#type: "range",
                aria_label: t!("Memory"),
                aria_valuetext: "{crate::words::memory(draft())}",
                style: "--fill:{fill}%",
                min: "{min}",
                max: "{max}",
                step: "512",
                value: "{draft}",
                oninput: move |e| draft.set(e.value().parse().unwrap_or(value)),
                onchange: move |_| onchange.call(draft()),
            }
        }
    }
}

/// The system window for picking a single thing. Closes with Escape or by clicking outside.
#[component]
pub fn Dialog(title: String, #[props(default)] wide: bool, onclose: EventHandler<()>, children: Element) -> Element {
    rsx! {
        dialog {
            class: "dialog",
            "data-wide": if wide { "" },
            aria_label: "{title}",
            "closedby": "any",
            onmounted: move |_| js("dialogs.open()"),
            oncancel: move |e| {
                e.prevent_default();
                onclose.call(());
            },
            // The browser can only be told no once: the second time it would close it even if it is
            // busy.
            onkeydown: move |e| if e.key() == Key::Escape {
                e.prevent_default();
                onclose.call(());
            },
            div {
                h2 { "{title}" }
                {children}
            }
            // With a dialog open, the window's notices stay behind it and in the dark.
            Toasts {}
        }
    }
}

/// A question before something that cannot be undone.
#[component]
pub fn Confirm(
    title: String,
    text: String,
    action: String,
    /// What the button reads while it lasts.
    #[props(default)]
    doing: String,
    #[props(default)] busy: bool,
    #[props(default)] danger: bool,
    onaccept: EventHandler<()>,
    onclose: EventHandler<()>,
) -> Element {
    rsx! {
        Dialog { title, onclose: move |_| if !busy { onclose.call(()) },
            p { class: "muted", "{text}" }
            div { class: "row row-end",
                button { r#type: "button", class: "btn btn-quiet", disabled: busy, onclick: move |_| onclose.call(()), {t!("Cancel")} }
                button {
                    r#type: "button",
                    class: if danger { "btn btn-danger" } else { "btn btn-main" },
                    aria_busy: busy,
                    onclick: move |_| if !busy { onaccept.call(()) },
                    if busy { "{doing}" Wait {} } else { "{action}" }
                }
            }
        }
    }
}

/// What can be done with something, next to where it was clicked. `rows` is how many options it
/// has, so that all of them fit in the window.
#[component]
pub fn Menu(label: String, at: (f64, f64), rows: usize, onclose: EventHandler<()>, children: Element) -> Element {
    rsx! {
        div {
            class: "menu-veil",
            onclick: move |_| {
                js("menu.close()");
                onclose.call(());
            },
            oncontextmenu: move |_| onclose.call(()),
        }
        div {
            class: "menu",
            role: "menu",
            aria_label: "{label}",
            style: "--x:{at.0}px;--y:{at.1}px;--rows:{rows}",
            onmounted: move |_| js("menu.open()"),
            {children}
        }
    }
}

#[component]
pub fn MenuItem(
    svg: &'static str,
    label: String,
    #[props(default)] danger: bool,
    #[props(default)] locked: bool,
    onpick: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            tabindex: "-1",
            "data-danger": if danger { "" },
            disabled: locked,
            // Goes back to where it was before the choice opens something else.
            onclick: move |_| {
                js("menu.close()");
                onpick.call(());
            },
            Icon { svg }
            "{label}"
        }
    }
}

/// Where what was just clicked is, to open the menu below. With the keyboard there is no pointer to
/// ask.
pub async fn under_button() -> (f64, f64) {
    let script = "const r = document.activeElement.getBoundingClientRect(); return [r.right, r.bottom + 4];";
    let (right, bottom) = document::eval(script).join::<(f64, f64)>().await.unwrap_or_default();
    (right - MENU_WIDTH, bottom)
}

/// The width of `.menu`.
const MENU_WIDTH: f64 = 256.0;

#[component]
pub fn Notice(#[props(default)] bad: bool, #[props(default)] title: String, text: String, children: Element) -> Element {
    rsx! {
        div { class: "notice", "data-bad": if bad { "" }, role: if bad { "alert" } else { "status" },
            Icon { svg: if bad { icon::WARNING } else { icon::INFO } }
            div {
                if !title.is_empty() {
                    h3 { "{title}" }
                }
                for (i, line) in text.lines().enumerate() {
                    p { key: "{i}", "{line}" }
                }
            }
            {children}
        }
    }
}

/// What could not be fetched, and trying again.
#[component]
pub fn Retry(text: String, onretry: EventHandler<()>) -> Element {
    rsx! {
        p { class: "small muted",
            "{text} "
            button { r#type: "button", class: "link", onclick: move |_| onretry.call(()), {t!("Try again")} }
        }
    }
}

/// What takes a while: what it is doing and how far along it is.
#[component]
pub fn Progress(job: engine::Job) -> Element {
    let amount = job.total.map(|total| {
        let done = job.done.min(total);
        (
            done as f64 / total.max(1) as f64,
            t!("{done} of {total}", done = crate::words::size(done), total = crate::words::size(total)),
        )
    });
    rsx! {
        div { class: "progress", role: "status",
            div { class: "spread nums",
                span { "{job.label}" }
                if let Some((_, text)) = &amount { span { "{text}" } } else { Wait {} }
            }
            if let Some((share, _)) = amount {
                div { class: "track", i { style: "--done:{share:.3}" } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_pages_open_from_a_single_place() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for file in std::fs::read_dir(folder).unwrap().flatten() {
            let (name, text) = (file.file_name(), std::fs::read_to_string(file.path()).unwrap());
            for loose in ["href: \"", "webbrowser::open("] {
                let here = text.matches(loose).count();
                let wanted = usize::from(name == "ui.rs") * if loose.starts_with('w') { 2 } else { 1 };
                assert_eq!(here, wanted, "{name:?} has {loose}: that is what ui::Link and ui::browse are for");
            }
        }
    }

    #[test]
    fn a_double_click_does_not_open_the_same_thing_twice() {
        assert!(!hurried("one"));
        assert!(hurried("one") && hurried("one"));
        assert!(!hurried("other"));
    }

    #[test]
    fn whoever_never_hands_over_what_was_copied_does_not_stop_the_window() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (answer, heard) = std::sync::mpsc::channel::<()>();
            // If it were waited for, it would end up answering.
            let stuck = move || heard.recv_timeout(Duration::from_secs(5)).is_ok();
            assert_eq!(read_within(Duration::from_millis(5), stuck).await, None);
            // With that one still stuck the next one gets through, and never on this thread: it may
            // be the one that has to hand it over.
            let here = std::thread::current().id();
            let next = read_within(Duration::from_secs(60), || std::thread::current().id()).await;
            assert!(next.is_some_and(|id| id != here), "{next:?}");
            drop(answer);
        });
    }

    #[test]
    fn a_folder_that_nothing_can_open_is_reported() {
        let ends = |code: u8| {
            let (shell, word) = if cfg!(windows) { ("cmd", "/c") } else { ("sh", "-c") };
            std::process::Command::new(shell).args([word, &format!("exit {code}")]).spawn().unwrap()
        };
        let soon = Duration::from_secs(60);
        assert!(gave_up(ends(3), soon));
        // Late, what ended is the program that was showing the folder.
        assert!(!gave_up(ends(3), Duration::ZERO));
        let fine = ends(0);
        let listed = format!("/proc/{}", fine.id());
        assert!(!gave_up(fine, soon));
        assert!(!std::path::Path::new(&listed).exists(), "Linux still has it in its list");
    }
}
