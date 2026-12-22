// Sin la ventana negra de consola detrás.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if motor::interrupt_if_asked() {
        return;
    }
    bonfire::run(bonfire::usual(), None)
}
