//! Keeps the PC from going to sleep on its own with a server on. Windows does not count someone
//! playing from their home as someone using this PC.

use crate::engine::Engine;

/// While it exists, Windows does not put the PC to sleep. The screen still turns off, and anyone
/// who wants to put it to sleep can.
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

    /// What Windows shows to whoever asks why the PC is not going to sleep.
    const WHY: &str = "bonfire has a server running\0";

    pub struct Request(#[expect(dead_code, reason = "closing it withdraws the request")] OwnedHandle);

    impl Request {
        pub fn new() -> Option<Request> {
            let mut why: Vec<u16> = WHY.encode_utf16().collect();
            let context = REASON_CONTEXT {
                Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
                Reason: REASON_CONTEXT_0 { SimpleReasonString: why.as_mut_ptr() },
                ..Default::default()
            };
            // SAFETY: `context` and the zero-terminated text live during the call, which keeps its
            // own copy.
            let handle = unsafe { PowerCreateRequest(&raw const context) };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return None;
            }
            // SAFETY: it is a freshly opened handle with no other owner.
            let request = unsafe { OwnedHandle::from_raw_handle(handle) };
            // SAFETY: `request` is still open.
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
    fn windows_accepts_the_request() {
        assert!(super::native::Request::new().is_some());
    }
}
