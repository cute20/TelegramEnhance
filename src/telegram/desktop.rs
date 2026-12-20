//! Detect the local tg: association once. Never launch a client as a probe.

#[cfg(windows)]
pub(super) fn has_telegram_handler() -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::{
        Win32::{Foundation::ERROR_SUCCESS, System::Registry::*},
        w,
    };

    static REGISTERED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        let size = |key, name| {
            let mut bytes = 0;
            // SAFETY: Only NUL-terminated literals or the default value (null)
            // are passed below. Request the size without reading the command.
            let code = unsafe {
                RegGetValueW(
                    HKEY_CLASSES_ROOT,
                    key,
                    name,
                    RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
                    null_mut(),
                    null_mut(),
                    &mut bytes,
                )
            };
            (code == ERROR_SUCCESS).then_some(bytes)
        };
        size(w!("tg"), w!("URL Protocol")).is_some()
            && size(w!(r"tg\shell\open\command"), null()).is_some_and(|bytes| bytes > 2)
    });
    *REGISTERED
}

#[cfg(target_os = "linux")]
pub(super) fn has_telegram_handler() -> bool {
    use std::{
        process::Command,
        sync::{Once, OnceLock},
    };
    static CHECK: Once = Once::new();
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    CHECK.call_once(|| {
        // Keep status polling responsive even on slow desktop sessions.
        let _ = std::thread::Builder::new().spawn(|| {
            let registered = Command::new("/usr/bin/xdg-mime")
                .args(["query", "default", "x-scheme-handler/tg"])
                .output()
                .is_ok_and(|out| {
                    out.status.success() && out.stdout.trim_ascii().ends_with(b".desktop")
                });
            let _ = REGISTERED.set(registered);
        });
    });
    REGISTERED.get().copied().unwrap_or(false)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(super) fn has_telegram_handler() -> bool {
    false
}
