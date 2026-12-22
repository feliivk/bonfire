//! Que el PC no se duerma solo con un servidor encendido. A quien juega desde su
//! casa Windows no lo cuenta como alguien usando este PC.

use crate::engine::Engine;

/// Mientras exista, Windows no lo duerme. La pantalla se apaga igual, y quien
/// quiera dormirlo puede.
pub(crate) struct Awake(#[cfg_attr(windows, expect(dead_code, reason = "se suelta al soltarlo"))] native::Request);

impl Engine {
    pub(crate) fn stay_awake(&self) {
        let needed = self.prefs().stay_awake && self.servers().iter().any(|s| s.state().phase.alive());
        let mut awake = self.0.awake.lock().unwrap();
        if awake.is_some() != needed {
            *awake = if needed { native::Request::new().map(Awake) } else { None };
        }
    }
}

#[cfg(windows)]
mod native {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Power::{PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
    use windows_sys::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};

    /// Lo que Windows enseña a quien pregunta por qué no se duerme el PC.
    const WHY: &str = "bonfire tiene un servidor encendido\0";

    pub struct Request(#[expect(dead_code, reason = "al cerrarse se retira el pedido")] OwnedHandle);

    impl Request {
        pub fn new() -> Option<Request> {
            let mut why: Vec<u16> = WHY.encode_utf16().collect();
            let context = REASON_CONTEXT {
                Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
                Reason: REASON_CONTEXT_0 { SimpleReasonString: why.as_mut_ptr() },
                ..Default::default()
            };
            // SAFETY: `context` y el texto terminado en cero viven durante la llamada,
            // que se queda con su propia copia.
            let handle = unsafe { PowerCreateRequest(&raw const context) };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return None;
            }
            // SAFETY: es un identificador recién abierto que no tiene otro dueño.
            let request = unsafe { OwnedHandle::from_raw_handle(handle) };
            // SAFETY: `request` sigue abierto.
            let asked = unsafe { PowerSetRequest(request.as_raw_handle(), PowerRequestSystemRequired) };
            (asked != 0).then_some(Request(request))
        }
    }
}

#[cfg(not(windows))]
mod native {
    pub struct Request;

    impl Request {
        pub fn new() -> Option<Request> {
            None
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn windows_acepta_el_pedido() {
        assert!(super::native::Request::new().is_some());
    }
}
