//! La ventana del sistema: su aspecto, lo que carga y lo que pasa al cerrarla.

use crate::{engine, pics};
use dioxus::desktop::tao::dpi::{LogicalSize, PhysicalPosition};
use dioxus::desktop::tao::window::Window;
use dioxus::desktop::{Config, WindowBuilder, WindowCloseBehaviour, icon_from_memory, window};
use dioxus::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::timeout;

const TITLE: &str = "Fogata";
/// El color de `--color-night`, para lo que se ve antes de que cargue la página.
const NIGHT: (u8, u8, u8) = (11, 20, 27);

/// Con el que otra Fogata encuentra esta ventana. Por el título no vale: una
/// carpeta abierta en el Explorador puede llamarse igual.
const CLASS: &str = "FogataVentana";

/// Avisa cuando alguien pulsa la X.
pub static CLOSING: Notify = Notify::const_new();
/// Ya se apagó todo: la próxima vez se cierra de verdad.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// Lo que el navegador trae de serie y aquí estorba.
const SCRIPT: &str = r#"
document.documentElement.lang = 'es';
document.documentElement.spellcheck = false;
addEventListener('contextmenu', e => { if (!e.target.closest('input, textarea, .selectable, .code, .address, .log')) e.preventDefault(); });
for (const kind of ['dragover', 'drop']) addEventListener(kind, e => e.preventDefault());
addEventListener('keydown', e => {
  if (e.key === 'F5' || e.key === 'F7' || ((e.ctrlKey || e.metaKey) && 'rpjgu'.includes(e.key.toLowerCase()))) e.preventDefault();
}, true);
"#;

fn head() -> String {
    format!(
        "<link rel=\"icon\" href=\"data:,\"><style>{}{}{}</style><script>{SCRIPT}</script>",
        pics::css(),
        include_str!("../assets/tokens.css"),
        include_str!("../assets/app.css")
    )
}

/// Lo que se apaga es lo mismo que apaga wry. Lo que se enciende son barras de
/// desplazamiento por encima: las otras quitan sitio y mueven la escena.
/// El idioma es el de los textos de Fogata, no el de Windows: así los campos de
/// hora van de 0 a 24, como todas las horas que se muestran.
const BROWSER_ARGS: &str = "--lang=es --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --enable-features=OverlayScrollbar,FluentOverlayScrollbar,FluentScrollbar";

/// En un ensayo llegan más argumentos para el navegador, y la ventana queda
/// fuera de la pantalla y sin quitarle el foco a nadie.
pub fn launch(root: fn() -> Element, rehearsal: Option<String>) -> ! {
    let aside = rehearsal.is_some();
    let mut window = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(1180.0, 780.0))
        .with_min_inner_size(LogicalSize::new(400.0, 480.0))
        // Dioxus la deja siempre encima mientras se desarrolla.
        .with_always_on_top(false);
    if aside {
        window = window.with_position(PhysicalPosition::new(-6000, 0)).with_focused(false);
    }
    #[cfg(windows)]
    {
        use dioxus::desktop::tao::platform::windows::WindowBuilderExtWindows;
        window = window.with_window_classname(CLASS);
    }
    let config = Config::new()
        .with_window(window)
        .with_menu(None)
        .with_icon(icon_from_memory(include_bytes!("../assets/fogata.png")).expect("el icono es un PNG"))
        .with_custom_head(head())
        .with_background_color((NIGHT.0, NIGHT.1, NIGHT.2, 255))
        .with_data_directory(engine().folder().join("ventana"))
        .with_disable_drag_drop_handler(true)
        .with_close_behaviour(WindowCloseBehaviour::WindowHides)
        .with_windows_browser_args(format!("{BROWSER_ARGS} {}", rehearsal.unwrap_or_default()))
        .with_on_window(move |window, _| {
            if !aside {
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
            CLOSING.notify_one();
        }
    });
}

pub fn show() {
    window().set_visible(true);
}

/// Apaga lo que quede y cierra el programa.
pub async fn leave() {
    // Cada servidor tiene su propio límite; este es por si algo se atasca.
    let _ = timeout(Duration::from_secs(120), tokio::spawn(engine().shutdown())).await;
    LEAVING.store(true, Ordering::Relaxed);
    let window = window();
    window.set_close_behavior(WindowCloseBehaviour::WindowCloses);
    window.close();
}

/// Cuando todavía no hay ventana donde contarlo.
pub fn complain(text: &str) {
    rfd::MessageDialog::new().set_title(TITLE).set_description(text).show();
}

/// Trae al frente la Fogata que ya estaba abierta.
pub fn bring_to_front() -> bool {
    #[cfg(windows)]
    return native::bring_to_front();
    #[cfg(not(windows))]
    false
}

#[cfg(windows)]
mod native {
    use super::*;
    use dioxus::desktop::tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow, WM_CLOSE,
    };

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
        }
    }

    unsafe extern "system" fn guard(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if message == WM_CLOSE && !LEAVING.load(Ordering::Relaxed) {
            CLOSING.notify_one();
            return 0;
        }
        // SAFETY: es la llamada que Windows pide para lo que no se atiende aquí.
        unsafe { DefSubclassProc(hwnd, message, w, l) }
    }

    pub fn bring_to_front() -> bool {
        let class: Vec<u16> = CLASS.encode_utf16().chain([0]).collect();
        // SAFETY: el nombre termina en cero y sigue vivo durante la llamada.
        unsafe {
            let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
            if hwnd.is_null() {
                return false;
            }
            // Solo si está minimizada: si no, dejaría de estar maximizada.
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd) != 0
        }
    }
}
