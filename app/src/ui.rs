//! Las piezas que comparten todas las pantallas.

use crate::camp::Spark;
use dioxus::prelude::*;
use motor::art::Flame;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::sleep;

// ── Avisos ────────────────────────────────────────────────────

#[derive(Clone, PartialEq)]
pub struct Toast {
    pub id: usize,
    pub text: String,
}

pub static TOASTS: GlobalSignal<Vec<Toast>> = Signal::global(Vec::new);
static VOICE: OnceLock<mpsc::UnboundedSender<String>> = OnceLock::new();

/// Muestra un aviso. Se puede llamar desde cualquier hilo.
pub fn tell(text: String) {
    if let Some(voice) = VOICE.get() {
        let _ = voice.send(text);
    }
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
        while let Some(text) = heard.recv().await {
            let mut toasts = TOASTS.write();
            // Repetir el mismo fallo no llena la pantalla.
            toasts.retain(|t| t.text != text);
            toasts.push(Toast { id: next(), text });
            let extra = toasts.len().saturating_sub(3);
            toasts.drain(..extra);
        }
    });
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
            onmouseenter: move |_| held.set(true),
            onmouseleave: move |_| held.set(false),
            Icon { svg: icon::WARNING }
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
    let task = tokio::spawn(async move { work.await.map_err(|e| tell(format!("{e:#}"))).ok() });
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

/// Para lo que se resuelve en el acto.
pub fn check<T>(result: anyhow::Result<T>) -> Option<T> {
    result.map_err(|e| tell(format!("{e:#}"))).ok()
}

pub fn js(script: &str) {
    document::eval(script);
}

/// Abre una carpeta, o señala un archivo dentro de la suya.
pub fn reveal(path: &std::path::Path) {
    let mut command = if cfg!(windows) {
        let mut c = std::process::Command::new("explorer");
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

fn copy(text: &str) -> bool {
    // En Linux lo copiado desaparece con quien lo copió: se guarda abierto.
    static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
    let mut clipboard = CLIPBOARD.lock().unwrap();
    if clipboard.is_none() {
        *clipboard = arboard::Clipboard::new().ok();
    }
    let done = clipboard.as_mut().is_some_and(|c| c.set_text(text).is_ok());
    if !done {
        *clipboard = None;
        tell("Otro programa está usando el portapapeles. Prueba otra vez.".into());
    }
    done
}

// ── Piezas ────────────────────────────────────────────────────

/// Pixelarticons, licencia MIT.
pub mod icon {
    macro_rules! icons {
        ($($name:ident = $file:literal),* $(,)?) => {
            $(pub const $name: &str = include_str!(concat!("../assets/iconos/", $file, ".svg"));)*
        };
    }
    icons! {
        CHEVRON = "chevron-down", CLOSE = "close", COPY = "copy", FOLDER = "folder", INFO = "circle-info",
        JOIN = "login", PLUS = "plus", POWER = "power", RELOAD = "reload", TRASH = "trash", WARNING = "warning-diamond",
    }
}

#[component]
pub fn Icon(svg: &'static str) -> Element {
    rsx! {
        span { class: "icon", aria_hidden: "true", dangerous_inner_html: svg }
    }
}

/// Tres píxeles que se encienden por turnos.
#[component]
pub fn Wait() -> Element {
    rsx! {
        span { class: "wait", aria_hidden: "true", i {} i {} i {} }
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

/// Una línea de ajustes: qué es, qué cambia y el control a la derecha.
#[component]
pub fn Setting(
    label: String,
    #[props(default)] help: String,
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
                if !help.is_empty() {
                    p { "{help}" }
                }
            }
            {children}
        }
    }
}

#[component]
pub fn Switch(
    label: String,
    #[props(default)] help: String,
    on: bool,
    #[props(default)] locked: bool,
    onchange: EventHandler<bool>,
) -> Element {
    let id = use_hook(|| format!("interruptor-{}", next()));
    rsx! {
        div { class: "setting", "data-switch": "",
            div {
                label { r#for: "{id}", "{label}" }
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
                onchange: move |e| onchange.call(e.checked()),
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
                        onchange: move |_| onchange.call(id.clone()),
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
    // Cambia en cada intento para que lo escrito fuera de rango vuelva atrás.
    let mut round = use_signal(|| 0);
    let mut set = move |wanted: i64| {
        let new = wanted.clamp(min, max);
        if new != value {
            onchange.call(new);
        }
        round += 1;
    };
    rsx! {
        div { class: "stepper", role: "group", aria_label: "{label}",
            button {
                r#type: "button",
                class: "btn",
                aria_label: "Bajar",
                disabled: value <= min,
                onclick: move |_| set(value - step),
                "−"
            }
            for key in [round()] {
                input {
                    key: "{key}",
                    class: "input",
                    r#type: "number",
                    inputmode: "numeric",
                    aria_label: "{label}",
                    min: "{min}",
                    max: "{max}",
                    value: "{value}",
                    onchange: move |e| set(e.value().trim().parse().unwrap_or(value)),
                }
            }
            button {
                r#type: "button",
                class: "btn",
                aria_label: "Subir",
                disabled: value >= max,
                onclick: move |_| set(value + step),
                "+"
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
                        onchange: move |_| onchange.call(flame),
                    }
                    Spark { flame }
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
pub fn Dialog(title: String, onclose: EventHandler<()>, children: Element) -> Element {
    rsx! {
        dialog {
            id: "dialogo",
            class: "dialog",
            aria_labelledby: "dialogo-titulo",
            "closedby": "any",
            onmounted: move |_| js("document.getElementById('dialogo').showModal()"),
            oncancel: move |e| {
                e.prevent_default();
                onclose.call(());
            },
            div {
                h2 { id: "dialogo-titulo", "{title}" }
                {children}
            }
        }
    }
}

/// Una pregunta antes de algo que no se deshace.
#[component]
pub fn Confirm(
    title: String,
    text: String,
    action: String,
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

/// Lo que tarda: qué hace y cuánto lleva.
#[component]
pub fn Progress(job: motor::Job) -> Element {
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
