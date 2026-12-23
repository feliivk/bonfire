//! Keeps the PC from going to sleep on its own with a server on. For the system, someone playing
//! from their home is not someone using this PC.

use crate::engine::Engine;

/// While it exists, the system does not put the PC to sleep. The screen still turns off, and anyone
/// who wants to put it to sleep can.
pub(crate) struct Awake(
    #[cfg_attr(any(windows, target_os = "linux"), expect(dead_code, reason = "dropping it withdraws the request"))]
    native::Request,
);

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

#[cfg(target_os = "linux")]
mod native {
    use gio::glib::{Error, ToVariant, Variant};
    use gio::{BusType, Cancellable, DBusCallFlags, DBusConnection, DBusConnectionFlags};
    use std::collections::HashMap;
    use std::sync::mpsc::{Sender, channel};

    /// What the desktop shows to whoever asks why the PC is not going to sleep.
    const WHY: &str = "bonfire has a server running";
    /// Only going to sleep: the screen turns off all the same.
    const SUSPEND: u32 = 4;
    /// In milliseconds. The first time, the desktop may have to start whoever answers.
    const PATIENCE: i32 = 20_000;
    const PORTAL: &str = "org.freedesktop.portal.Desktop";

    /// Dropping it wakes up the thread that made the request, which then withdraws it.
    pub struct Request(#[expect(dead_code, reason = "dropping it withdraws the request")] Sender<()>);

    impl Request {
        pub fn new() -> Option<Request> {
            let (open, dropped) = channel();
            // The answer may take a while, and whoever asks also looks after the servers.
            let wait = move || {
                // Some desktops have nobody who answers. The server works all the same.
                let Ok((line, request)) = ask() else { return };
                let _: Result<(), _> = dropped.recv();
                let _ = call(&line, &request, "org.freedesktop.portal.Request", "Close", None);
                let _ = line.close_sync(Cancellable::NONE);
            };
            std::thread::Builder::new().name("awake".into()).spawn(wait).ok()?;
            Some(Request(open))
        }
    }

    /// Asks through the same door on every desktop, and says how to withdraw it.
    /// <https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Inhibit.html>
    fn ask() -> Result<(DBusConnection, String), Error> {
        let address = gio::dbus_address_get_for_bus_sync(BusType::Session, Cancellable::NONE)?;
        let flags = DBusConnectionFlags::AUTHENTICATION_CLIENT | DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let line = DBusConnection::for_address_sync(&address, flags, None, Cancellable::NONE)?;
        let what = ("", SUSPEND, HashMap::from([("reason", WHY.to_variant())])).to_variant();
        let answer = call(&line, "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Inhibit", "Inhibit", Some(&what))?;
        Ok((line, answer.child_value(0).str().unwrap_or_default().into()))
    }

    fn call(line: &DBusConnection, at: &str, door: &str, order: &str, what: Option<&Variant>) -> Result<Variant, Error> {
        line.call_sync(Some(PORTAL), at, door, order, what, None, DBusCallFlags::NONE, PATIENCE, Cancellable::NONE)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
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
