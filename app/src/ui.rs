//! Las piezas que comparten todas las pantallas.

use crate::camp::Spark;
use crate::pics;
use dioxus::prelude::*;
use engine::art::Flame;
use engine::land::Land;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time::sleep;

// ── Avisos ────────────────────────────────────────────────────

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

/// Cuenta un fallo. Se puede llamar desde cualquier hilo.
pub fn tell(text: String) {
    toast(false, text);
}

/// Cuenta algo que salió bien, solo cuando no se ve en la propia ventana.
pub fn say(text: String) {
    toast(true, text);
}

pub fn next() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[component]
pub fn Toasts() -> Element {
    use_future(|| async {
        let (voice, mut heard) = mpsc::unbounded_channel();
        let _ = VOICE.set(voice);
        while let Some(toast) = heard.recv().await {
            let mut toasts = TOASTS.write();
            // Repetir el mismo fallo no llena la pantalla.
            toasts.retain(|t| t.text != toast.text);
            toasts.push(toast);
            let extra = toasts.len().saturating_sub(3);
            toasts.drain(..extra);
        }
    });
    rsx! { Shelf {} }
}

#[component]
fn Shelf() -> Element {
    rsx! {
        div { class: "toasts", role: "alert",
            for toast in TOASTS() {
                Told { key: "{toast.id}", toast }
            }
        }
    }
}

/// Se va solo cuando ya dio tiempo a leerlo, menos si alguien lo está mirando.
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
                aria_label: "Cerrar el aviso",
                onclick: move |_| close(),
                Icon { svg: icon::CLOSE }
            }
        }
    }
}

// ── Pedirle cosas al motor ────────────────────────────────────

/// Hace algo hasta el final aunque se cambie de página. Si falla, lo cuenta.
pub async fn attempt<T: Send + 'static>(work: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> Option<T> {
    let task = tokio::spawn(async move { work.await.map_err(|e| tell(engine::explain(&e))).ok() });
    task.await.ok().flatten()
}

/// Lo mismo desde un botón: mientras dura, `busy` es cierto.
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

/// Pregunta otra vez. Mientras contesta, se ve que se está buscando.
pub fn again<T: 'static>(mut asked: Resource<T>) {
    asked.clear();
    asked.restart();
}

/// Para lo que se resuelve en el acto.
pub fn check<T>(result: anyhow::Result<T>) -> Option<T> {
    result.map_err(|e| tell(engine::explain(&e))).ok()
}

pub fn js(script: &str) {
    document::eval(script);
}

/// En los ensayos no se abre nada en el PC de nadie: se le cuenta a esto. Tampoco
/// se toca su portapapeles.
pub static OPENS: OnceLock<fn(&str)> = OnceLock::new();
static COPIED: Mutex<String> = Mutex::new(String::new());

/// Abre una carpeta, o señala un archivo dentro de la suya.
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
    if let Err(e) = command.spawn() {
        tell(format!("No se pudo abrir {}: {e}", path.display()));
    }
}

/// Con un doble clic, o con Intro apretado, se abriría lo mismo muchas veces.
fn hurried(what: &str) -> bool {
    static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);
    let before = LAST.lock().unwrap().replace((what.into(), Instant::now()));
    before.is_some_and(|(that, at)| that == what && at.elapsed() < Duration::from_secs(1))
}

/// Abre una página en el navegador del usuario.
pub fn browse(page: &str) {
    if hurried(page) {
        return;
    }
    let open = |page: &str| {
        if webbrowser::open(page).is_err() {
            tell("No se pudo abrir tu navegador.".into());
        }
    };
    OPENS.get().map_or_else(|| open(page), |told| told(page));
}

/// Un enlace a una página. Son todos de estos: los que se escriben con `a` los abre
/// Dioxus por su cuenta, también en los ensayos.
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

/// Usa el portapapeles. En Linux lo copiado desaparece con quien lo copió, así
/// que se guarda abierto.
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

const BUSY: &str = "Otro programa está usando el portapapeles. Prueba otra vez.";

fn copy(text: &str) -> bool {
    if OPENS.get().is_some() {
        *COPIED.lock().unwrap() = text.into();
        return true;
    }
    clipboard(|c| c.set_text(text)).map_err(|_| tell(BUSY.into())).is_ok()
}

/// Lo que se copió fuera, si es texto.
pub fn paste() -> Option<String> {
    if OPENS.get().is_some() {
        return Some(COPIED.lock().unwrap().clone());
    }
    match clipboard(|c| c.get_text()) {
        Ok(text) => Some(text),
        Err(arboard::Error::ContentNotAvailable) => {
            tell("Lo que copiaste no es texto. Copia el código otra vez.".into());
            None
        }
        Err(_) => {
            tell(BUSY.into());
            None
        }
    }
}

// ── Piezas ────────────────────────────────────────────────────

/// Pixelarticons, licencia MIT.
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

/// Una imagen que puede no llegar: entonces se ve el icono de detrás.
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

/// Tres píxeles que se encienden por turnos.
#[component]
pub fn Wait() -> Element {
    rsx! {
        span { class: "wait", aria_hidden: "true", i {} i {} i {} }
    }
}

/// El fuego del servidor, que se apaga y suelta humo. Junto al botón de apagar está el
/// de los tres puntos, y los de `Wait` se confundían con él.
#[component]
pub fn Ebb() -> Element {
    rsx! {
        span { class: "ebb", aria_hidden: "true", b { i {} } i {} i {} }
    }
}

/// Al copiar, el propio botón dice que ya está.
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
                span { "data-away": if !copied() { "" }, "Copiado" }
            }
        }
    }
}

/// Alguien en una lista, con su muñeco. Al pulsarlo se abre lo que se puede hacer.
#[component]
pub fn Person(
    picture: String,
    name: String,
    state: String,
    /// Un dato corto, a la derecha.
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

/// Una línea de ajustes: qué es, qué cambia y el control a la derecha. `code`
/// es cómo se llama en su archivo.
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

/// Pide el cambio sin que el navegador lo dé por hecho. Si no se puede guardar, el
/// interruptor se queda como está de verdad y no enseña lo contrario.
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
                    p { id: "{id}-ayuda", "{help}" }
                }
            }
            input {
                id: "{id}",
                class: "switch",
                r#type: "checkbox",
                role: "switch",
                aria_describedby: if !help.is_empty() { "{id}-ayuda" },
                checked: on,
                disabled: locked,
                onclick: move |e| turn(&e, || onchange.call(!on)),
            }
        }
    }
}

/// Pocas opciones a la vista, una elegida.
#[component]
pub fn Segments(
    label: String,
    options: Vec<(String, String)>,
    value: String,
    #[props(default)] locked: bool,
    onchange: EventHandler<String>,
) -> Element {
    let group = use_hook(|| format!("grupo-{}", next()));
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
    // Cambia en cada intento para que lo escrito fuera de rango vuelva atrás: al
    // dibujarlo otra vez se escribe de nuevo el valor.
    let mut round = use_signal(|| 0);
    let _ = round();
    // Con un rango enorme nadie va de uno en uno: solo se escribe.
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
                    aria_label: "Bajar",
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
                    aria_label: "Subir",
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
        div { class: "flames", role: "radiogroup", aria_label: "Color del fuego",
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

/// Dónde acampa el servidor. Todos se enseñan a la luz del fuego que lleva puesto.
#[component]
pub fn Lands(value: Land, flame: Flame, onchange: EventHandler<Land>) -> Element {
    let group = use_hook(|| format!("paisajes-{}", next()));
    rsx! {
        div { class: "lands", role: "radiogroup", aria_label: "Paisaje",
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

/// Cuánta memoria del PC se le da al servidor, en megas.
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
                span { class: "small muted nums", "de los {crate::words::memory(total / 1024 * 1024)} de tu PC" }
            }
            input {
                class: "range",
                r#type: "range",
                aria_label: "Memoria",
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

/// La ventana del sistema para elegir una sola cosa. Se cierra con Escape o
/// pulsando fuera.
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
            // Al navegador solo se le puede decir que no una vez: con la segunda lo
            // cerraría aunque esté ocupado.
            onkeydown: move |e| if e.key() == Key::Escape {
                e.prevent_default();
                onclose.call(());
            },
            div {
                h2 { "{title}" }
                {children}
            }
            // Con un diálogo abierto, los de la ventana quedan detrás y a oscuras.
            Shelf {}
        }
    }
}

/// Una pregunta antes de algo que no se deshace.
#[component]
pub fn Confirm(
    title: String,
    text: String,
    action: String,
    /// Lo que pone el botón mientras dura.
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
                button { r#type: "button", class: "btn btn-quiet", disabled: busy, onclick: move |_| onclose.call(()), "Cancelar" }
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

/// Lo que se puede hacer con algo, junto a donde se pulsó. `rows` es cuántas
/// opciones lleva, para que quepan todas en la ventana.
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
            // Vuelve a donde se estaba antes de que lo elegido abra otra cosa.
            onclick: move |_| {
                js("menu.close()");
                onpick.call(());
            },
            Icon { svg }
            "{label}"
        }
    }
}

/// Dónde está lo que se acaba de pulsar, para abrir el menú debajo. Con el
/// teclado no hay puntero al que preguntarle.
pub async fn under_button() -> (f64, f64) {
    let script = "const r = document.activeElement.getBoundingClientRect(); return [r.right, r.bottom + 4];";
    let (right, bottom) = document::eval(script).join::<(f64, f64)>().await.unwrap_or_default();
    (right - MENU_WIDTH, bottom)
}

/// Lo que mide `.menu` de ancho.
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

/// Lo que no se pudo consultar, y volver a intentarlo.
#[component]
pub fn Retry(text: String, onretry: EventHandler<()>) -> Element {
    rsx! {
        p { class: "small muted",
            "{text} "
            button { r#type: "button", class: "link", onclick: move |_| onretry.call(()), "Reintentar" }
        }
    }
}

/// Lo que tarda: qué hace y cuánto lleva.
#[component]
pub fn Progress(job: engine::Job) -> Element {
    let amount = job.total.map(|total| {
        let done = job.done.min(total);
        (done as f64 / total.max(1) as f64, format!("{} de {}", crate::words::size(done), crate::words::size(total)))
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
    use super::hurried;

    #[test]
    fn los_enlaces_y_las_paginas_se_abren_desde_un_solo_sitio() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for file in std::fs::read_dir(folder).unwrap().flatten() {
            let (name, text) = (file.file_name(), std::fs::read_to_string(file.path()).unwrap());
            for loose in ["href: \"", "webbrowser::open("] {
                let here = text.matches(loose).count();
                let wanted = usize::from(name == "ui.rs") * if loose.starts_with('w') { 2 } else { 1 };
                assert_eq!(here, wanted, "{name:?} tiene {loose}: para eso están ui::Link y ui::browse");
            }
        }
    }

    #[test]
    fn un_doble_clic_no_abre_lo_mismo_dos_veces() {
        assert!(!hurried("una"));
        assert!(hurried("una") && hurried("una"));
        assert!(!hurried("otra"));
    }
}
