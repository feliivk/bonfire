// Sin la ventana negra de consola detrás.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    bonfire::trust_only_windows();
    if engine::interrupt_if_asked() {
        return;
    }
    bonfire::run(bonfire::usual(), None)
}
