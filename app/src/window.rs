//! La ventana del sistema: su aspecto, lo que carga y lo que pasa al cerrarla.

use crate::app::turning_off;
use crate::{engine, pics};
use dioxus::desktop::tao::dpi::{LogicalSize, PhysicalPosition};
use dioxus::desktop::tao::window::{Theme, Window};
use dioxus::desktop::{Config, WindowBuilder, WindowCloseBehaviour, icon_from_memory, window};
use dioxus::prelude::*;
use engine::shortcut::Order;
use engine::update;
use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};

pub const TITLE: &str = "bonfire";
pub const ICON: &[u8] = include_bytes!("../assets/bonfire.png");
/// El color de `--color-night`, para lo que se ve antes de que cargue la página.
const NIGHT: (u8, u8, u8) = (11, 20, 27);

/// Con el que otro bonfire encuentra esta ventana. Por el título no vale: una
/// carpeta abierta en el Explorador puede llamarse igual.
#[cfg(windows)]
const CLASS: &str = "BonfireVentana";

/// Va delante del número del programa al que este releva.
pub const AFTER: &str = "--tras";
/// Con qué se vuelve a abrir al actualizar. Solo hace falta en los ensayos.
pub static AGAIN: OnceLock<Vec<String>> = OnceLock::new();

/// Lo que pidieron los accesos directos y la ventana todavía no hizo.
static ORDERS: Mutex<VecDeque<Order>> = Mutex::new(VecDeque::new());
static ORDERED: Notify = Notify::const_new();

pub fn give(order: Order) {
    ORDERS.lock().unwrap().push_back(order);
    ORDERED.notify_one();
}

/// Espera a que pidan algo desde fuera.
pub async fn next_order() -> Order {
    loop {
        if let Some(order) = ORDERS.lock().unwrap().pop_front() {
            return order;
        }
        ORDERED.notified().await;
    }
}

/// Avisa cuando alguien pulsa la X.
static CLOSING: Notify = Notify::const_new();
/// Cuántas veces se pulsó, y hasta cuál se enteró la página.
static PRESSED: AtomicU32 = AtomicU32::new(0);
static HEARD: AtomicU32 = AtomicU32::new(0);
/// Lo que se espera a que la página conteste antes de darla por caída.
const PATIENCE: Duration = Duration::from_secs(4);
/// Avisa cuando la minimizan y tiene que ir junto al reloj.
pub static MINIMIZING: Notify = Notify::const_new();
/// Avisa cuando Windows se apaga y hay que guardar antes.
pub static ENDING: Notify = Notify::const_new();
/// Ya se apagó todo: la próxima vez se cierra de verdad.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// Se abrió con el PC, y empieza junto al reloj.
static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Es un ensayo: queda fuera de la pantalla, no le quita el foco a nadie y no pone
/// nada en la barra de tareas ni junto al reloj.
static ASIDE: AtomicBool = AtomicBool::new(false);

/// Espera a que alguien pulse la X, y a que la página conteste: esto sigue
/// corriendo aunque ella se haya caído, y entonces nadie vería la pregunta.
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

/// Quien pregunta si cerrar es la página. Si el navegador se cayó, no hay a quién
/// preguntar: se hace con un aviso de Windows, para que no quede sin salida.
fn press_close() {
    let this = PRESSED.fetch_add(1, Ordering::Relaxed) + 1;
    CLOSING.notify_one();
    tokio::spawn(async move {
        sleep(PATIENCE + Duration::from_secs(1)).await;
        let heard = || HEARD.load(Ordering::Relaxed) >= this;
        if heard() || PRESSED.load(Ordering::Relaxed) > this {
            return;
        }
        let question = "La ventana dejó de funcionar. ¿Guardar los mundos, apagar los servidores y cerrar?";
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

/// Lo que el navegador trae de serie y aquí estorba.
const SCRIPT: &str = r#"
document.documentElement.lang = 'es';
document.documentElement.spellcheck = false;
// El botón derecho sobre una dirección, un código o un renglón lo elige entero, si no
// había nada elegido debajo. Así su menú trae «Copiar».
addEventListener('contextmenu', e => {
  const line = e.target.closest('.address, .code, .log [data-level], .prose :is(h3, p, li)'), chosen = getSelection();
  const under = r => e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
  if (line && (chosen.isCollapsed || ![...chosen.getRangeAt(0).getClientRects()].some(under))) chosen.selectAllChildren(line);
}, true);
for (const kind of ['dragover', 'drop']) addEventListener(kind, e => e.preventDefault());
// Con la rueda, un enlace se abriría en una ventana suelta y no en el navegador.
addEventListener('auxclick', e => {
  const link = e.button === 1 && e.target.closest('a[href]');
  if (!link) return;
  e.preventDefault();
  link.click();
}, true);
addEventListener('keydown', e => {
  if (e.key === 'F5' || e.key === 'F7' || ((e.ctrlKey || e.metaKey) && 'rpjgu'.includes(e.key.toLowerCase()))) e.preventDefault();
}, true);
// Lo que mide un punto de la pantalla, para que los píxeles del dibujo ocupen
// puntos enteros. Cambia al pasar a otro monitor y con el tamaño de los ajustes.
(function dot() {
  document.documentElement.style.setProperty('--dot', 1 / devicePixelRatio + 'px');
  matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener('change', dot, { once: true });
})();
// Un dibujo que no llega deja ver el que tiene detrás.
for (const kind of ['error', 'load']) addEventListener(kind, e => {
  if (e.target.tagName === 'IMG') e.target.toggleAttribute('data-broken', kind === 'error');
}, true);
// Los menús se recorren con las flechas, y al cerrarlos se vuelve a donde se estaba.
window.menu = {
  items: () => [...document.querySelectorAll('.menu [role=menuitem]:not(:disabled)')],
  open() { this.from = document.activeElement; this.items()[0]?.focus({ preventScroll: true }); },
  close() { this.from?.focus({ preventScroll: true }); this.from = null; },
};
// Al quitar un diálogo el foco se perdería: vuelve a donde se estaba al abrirlo.
window.dialogs = {
  open() {
    // Puede haber otro abierto debajo, como al pulsar la X con uno a la vista.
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
// Pulsar fuera dos veces con uno ocupado lo cierra sin preguntar. Vuelve a salir.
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
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{}\"><link rel=\"icon\" href=\"data:,\"><style>{}{}{}</style><script>{SCRIPT}</script>",
        pics::policy(),
        pics::css(),
        include_str!("../assets/tokens.css"),
        include_str!("../assets/app.css")
    )
}

/// Lo que se apaga es lo mismo que apaga wry. Lo que se enciende son barras de
/// desplazamiento por encima: las otras quitan sitio y mueven la escena.
/// El idioma es el de los textos de bonfire, no el de Windows: así los campos de
/// hora van de 0 a 24, como todas las horas que se muestran.
const BROWSER_ARGS: &str = "--lang=es --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --enable-features=OverlayScrollbar,FluentOverlayScrollbar,FluentScrollbar";

/// Donde no llega ningún monitor.
const NOWHERE: PhysicalPosition<i32> = PhysicalPosition::new(-20_000, 0);

/// Con todo al 100 %. Más estrecha no caben los botones.
const NARROWEST: f64 = 400.0;

/// En un ensayo llegan más argumentos para el navegador.
pub fn launch(root: fn() -> Element, hidden: bool, rehearsal: Option<String>) -> ! {
    HIDDEN.store(hidden, Ordering::Relaxed);
    let mut window = WindowBuilder::new()
        .with_title(TITLE)
        .with_visible(!hidden)
        .with_inner_size(LogicalSize::new(1180.0, 780.0))
        .with_min_inner_size(LogicalSize::new(NARROWEST, 480.0))
        // Es de noche siempre: con el tema claro, los botones de la barra no se verían.
        .with_theme(Some(Theme::Dark))
        // Dioxus la deja siempre encima mientras se desarrolla.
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
        .with_icon(icon_from_memory(ICON).expect("el icono es un PNG"))
        .with_custom_head(head())
        .with_background_color((NIGHT.0, NIGHT.1, NIGHT.2, 255))
        .with_data_directory(engine().folder().join("ventana"))
        .with_disable_drag_drop_handler(true)
        // En Windows se elige qué trae, en `menus.rs`.
        .with_disable_context_menu(cfg!(not(windows)))
        .with_close_behaviour(WindowCloseBehaviour::WindowHides)
        .with_tray_icon_show_window_on_click(false)
        .with_windows_browser_args(format!("{BROWSER_ARGS} {}", rehearsal.unwrap_or_default()))
        .with_on_window(move |window, _| {
            if aside() {
                // Al crearla no se hace caso de un sitio sin monitor, y saldría a la vista.
                window.set_outer_position(NOWHERE);
            } else {
                fit(&window);
            }
            #[cfg(windows)]
            native::dress(&window);
        });
    dioxus::desktop::launch::launch_virtual_dom(VirtualDom::new(root), config)
}

/// En pantallas pequeñas, que quepa entera y centrada.
fn fit(window: &Window) {
    let Some(screen) = window.current_monitor() else { return };
    let (scale, size) = (screen.scale_factor(), screen.size());
    let (most_wide, most_high) = (f64::from(size.width) / scale - 40.0, f64::from(size.height) / scale - 110.0);
    if most_wide < 1180.0 || most_high < 780.0 {
        window.set_inner_size(LogicalSize::new(most_wide.min(1180.0), most_high.min(780.0)));
    }
    // En Linux la coloca el escritorio, y aquí todavía no se sabe cuánto mide.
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

/// Fuera de Windows no se puede frenar el cierre: la ventana se esconde, y si
/// hay algo encendido vuelve a salir para preguntar.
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

/// Agranda o achica todo lo que hay en la ventana. Un número raro en el archivo
/// de ajustes la dejaría sin poder usarse.
pub fn zoom(percent: u16) {
    let factor = f64::from(percent.clamp(50, 200)) / 100.0;
    let window = window();
    window.set_zoom_level(factor);
    window.set_min_inner_size(Some(LogicalSize::new(NARROWEST * factor, 480.0)));
}

/// Cada servidor tiene su propio límite, y guardar un mundo grande lleva minutos.
/// Este es por si algo se atasca.
async fn stop_all() {
    let limit = if turning_off(&engine().snapshot()).is_empty() { 60 } else { 1200 };
    let _ = timeout(Duration::from_secs(limit), tokio::spawn(engine().shutdown())).await;
}

/// Apaga lo que quede y cierra el programa. Con `next`, lo releva ese otro.
pub async fn leave(next: Option<&Path>) {
    stop_all().await;
    if let Some(program) = next {
        let open = || {
            let mut start = std::process::Command::new(program);
            start.args(AGAIN.get().into_iter().flatten()).args([AFTER, &std::process::id().to_string()]).spawn()
        };
        // A veces el antivirus no deja abrirla.
        if let Err(e) = open() {
            if update::back(program).is_ok() {
                complain(&format!("Windows no dejó abrir la versión nueva, así que vuelve la que tenías.\n\n{e}"));
                let _ = open();
            } else {
                complain(&format!("La versión nueva ya está puesta, pero no se pudo abrir. Ábrela tú.\n\n{e}"));
            }
        }
    }
    LEAVING.store(true, Ordering::Relaxed);
    let window = window();
    window.set_close_behavior(WindowCloseBehaviour::WindowCloses);
    window.close();
}

/// Un aviso de Windows, para cuando no hay ventana donde contarlo. En un ensayo
/// no sale en la pantalla de nadie: queda escrito.
fn box_of(text: &str) -> Option<MessageDialog> {
    if aside() {
        eprintln!("aviso: {text}");
        return None;
    }
    Some(MessageDialog::new().set_title(TITLE).set_description(text))
}

pub fn complain(text: &str) {
    if let Some(told) = box_of(text) {
        told.show();
    }
}

fn agrees(question: &str) -> bool {
    box_of(question).is_none_or(|asked| asked.set_buttons(MessageButtons::YesNo).show() == MessageDialogResult::Yes)
}

/// La página de Microsoft donde se descarga.
const WEBVIEW: &str = "https://developer.microsoft.com/es-es/microsoft-edge/webview2/consumer/";

/// La ventana se dibuja con el navegador que trae Windows. Si no está, Dioxus se
/// cerraría sin decir nada.
pub fn can_open() -> bool {
    if dioxus::desktop::wry::webview_version().is_ok() {
        return true;
    }
    let question = "A este Windows le falta WebView2, la pieza de Microsoft con la que se dibuja la ventana. \
        Instálala y vuelve a abrir bonfire.\n\n¿Abrir la página para descargarla?";
    if agrees(question) {
        crate::ui::browse(WEBVIEW);
    }
    false
}

/// Que las bibliotecas que se piden por su nombre salgan de la carpeta de Windows,
/// y no de la de este programa. Va lo primero de todo. `build.rs` hace lo mismo con
/// las que se cargan antes de llegar aquí.
pub fn trust_only_windows() {
    #[cfg(windows)]
    native::trust_only_windows();
}

/// Trae al frente el bonfire que ya estaba abierto con esa carpeta y le pasa lo
/// que se pidió.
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

    /// Distingue nuestros mensajes de los de otros programas.
    const OURS: usize = 0xB0F1_4E01;
    /// Una ruta larga de Windows y el nombre de un servidor caben de sobra.
    const LONGEST: u32 = 4096;
    /// Pide volver de junto al reloj. Va aparte porque mientras se atiende a otro
    /// programa no se puede tocar el navegador.
    const BACK: u32 = WM_APP + 0x0F1;
    /// Windows avisa antes a los de número más alto. Los demás tienen 0x280: así
    /// se guarda el mundo antes de que cierre Java.
    const FIRST: u32 = 0x3FF;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn trust_only_windows() {
        // SAFETY: no recibe punteros, y se llama antes de abrir otros hilos.
        unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    }

    /// Barra de título del color de la noche, y aviso al pulsar la X.
    pub fn dress(window: &Window) {
        let hwnd = window.hwnd() as HWND;
        let colors =
            [(DWMWA_USE_IMMERSIVE_DARK_MODE, 1u32), (DWMWA_CAPTION_COLOR, u32::from_le_bytes([NIGHT.0, NIGHT.1, NIGHT.2, 0]))];
        // SAFETY: `hwnd` es de esta ventana y vive más que las llamadas; cada
        // valor es un entero de 4 bytes, como se declara. Windows 10 no conoce
        // el color y devuelve un error que da igual.
        unsafe {
            for (what, value) in colors {
                DwmSetWindowAttribute(hwnd, what as u32, (&raw const value).cast(), 4);
            }
            SetWindowSubclass(hwnd, Some(guard), 1, 0);
            SetProcessShutdownParameters(FIRST, 0);
        }
    }

    /// La saca de la barra de tareas. No se le pide a tao, que no se entera de todas
    /// las formas de minimizarla.
    pub fn restore(window: &Window) {
        unfold(window.hwnd() as HWND);
    }

    /// Solo si está minimizada: si no, dejaría de estar maximizada.
    fn unfold(hwnd: HWND) {
        // SAFETY: con una ventana que ya no exista, Windows no hace nada.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, if aside() { SW_SHOWNOACTIVATE } else { SW_RESTORE });
            }
        }
    }

    unsafe extern "system" fn guard(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if message == WM_CLOSE && !LEAVING.load(Ordering::Relaxed) {
            // Junto al reloj la página está parada, y no se puede preguntar.
            // SAFETY: es un mensaje sin datos para esta misma ventana.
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
        // Soltar Alt abre el menú de la ventana, que aquí no se ve. El navegador
        // espera a que se cierre, y la página se queda parada hasta el próximo
        // clic. Con Alt y la barra espaciadora sí se abre: `l` trae esa tecla.
        if asked(SC_KEYMENU) && l == 0 {
            return 0;
        }
        if message == WM_QUERYENDSESSION && engine().snapshot().servers.iter().any(|s| s.phase.alive()) {
            save_first(hwnd);
            return 0;
        }
        if message == WM_COPYDATA {
            // SAFETY: con este mensaje, `l` apunta a una estructura que Windows
            // mantiene viva mientras se atiende.
            if let Some(text) = unsafe { (l as *const COPYDATASTRUCT).as_ref().and_then(|data| words(data)) } {
                let ours = hear(text);
                if ours {
                    // SAFETY: es un mensaje sin datos para esta misma ventana.
                    unsafe { PostMessageW(hwnd, BACK, 0, 0) };
                }
                return LRESULT::from(ours);
            }
        }
        // SAFETY: es la llamada que Windows pide para lo que no se atiende aquí.
        unsafe { DefSubclassProc(hwnd, message, w, l) }
    }

    /// Windows se apaga con un servidor encendido: se le pide que espere, se guarda
    /// todo y se sale. No se cuenta con la página, que puede estar escondida.
    fn save_first(hwnd: HWND) {
        let why = wide("Guardando los mundos. Se cierra solo al terminar.");
        // SAFETY: el texto termina en cero y Windows lo copia; el mensaje es para
        // esta misma ventana. Tiene que estar a la vista: si no, no espera.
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

    /// El texto de uno de nuestros mensajes. Lo puede mandar cualquiera, así que
    /// no se da nada por bueno.
    ///
    /// # Safety
    /// `data` tiene que venir de un `WM_COPYDATA` que se está atendiendo.
    unsafe fn words(data: &COPYDATASTRUCT) -> Option<&str> {
        if data.dwData != OURS || data.lpData.is_null() || data.cbData > LONGEST {
            return None;
        }
        // SAFETY: Windows copió `cbData` bytes en `lpData` para este proceso.
        let raw = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
        std::str::from_utf8(raw).ok()
    }

    /// La primera línea es la carpeta que busca quien pregunta; el resto, lo que
    /// pide. Contesta si esa carpeta es la de esta ventana.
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
            // SAFETY: el nombre termina en cero, y tanto él como el mensaje
            // siguen vivos durante las llamadas, que esperan la respuesta.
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
