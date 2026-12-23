//! Which languages this computer prefers.

/// The first is the favourite one. Empty if there is no way to know.
#[cfg(windows)]
pub fn preferred() -> Vec<String> {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut count, mut size) = (0, 0);
    // SAFETY: the first call only says how much room the list needs, and the second one writes at
    // most that much.
    let list = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut size);
        let mut list = vec![0u16; size as usize];
        if list.is_empty() || GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, list.as_mut_ptr(), &mut size) == 0 {
            return Vec::new();
        }
        list
    };
    list.split(|c| *c == 0).filter(|one| !one.is_empty()).map(String::from_utf16_lossy).collect()
}

/// `LANGUAGE` is a list, and the other three have one each. The order is the one of gettext.
#[cfg(not(windows))]
pub fn preferred() -> Vec<String> {
    let told = |name: &str| std::env::var(name).unwrap_or_default();
    let list = told("LANGUAGE");
    let one = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().map(told).find(|v| !v.is_empty());
    list.split(':').map(str::to_string).chain(one).filter(|code| !code.is_empty()).collect()
}
