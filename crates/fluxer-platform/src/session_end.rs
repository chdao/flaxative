//! The end of the desktop session on Windows (cosmetics re-check, finding 3).
//!
//! When the user signs out, restarts or shuts down with the client running, Windows sends
//! `WM_QUERYENDSESSION` then `WM_ENDSESSION` to every top-level window and ends the process once
//! they are answered; winit answers them with `DefWindowProcW`, so nothing of the client's runs
//! (no console control event reaches a process with windows). [`watch`] keeps a hidden
//! top-level window on a thread of its own whose `WM_ENDSESSION` (the session really ends) runs
//! the callback before it answers: `main` clears the name fonts' crash sentinel there, because
//! an end the user asked for is not a crash. Everything else stays as it was: Windows ends the
//! process right after.
//!
//! On Unix the session's end is a signal (SIGTERM, SIGHUP), which the application's runtime
//! answers with its ordinary shutdown; [`watch`] does nothing there.

/// `WM_ENDSESSION`.
pub const WM_ENDSESSION: u32 = 0x0016;
/// `WM_QUERYENDSESSION`.
pub const WM_QUERYENDSESSION: u32 = 0x0011;

/// Whether the window message `message` with `wparam` says the session is ending now:
/// `WM_ENDSESSION` with a non-zero `wparam` (zero: the end was cancelled).
#[must_use]
pub const fn ends_session(message: u32, wparam: usize) -> bool {
    message == WM_ENDSESSION && wparam != 0
}

/// Runs `on_end` (once, on the watcher's thread) when the Windows session ends with the process
/// running. The first call starts the watcher; later calls do nothing. Nothing on other
/// platforms. A watcher that cannot start is logged and only loses the callback.
pub fn watch(on_end: impl Fn() + Send + Sync + 'static) {
    #[cfg(windows)]
    win32::watch(Box::new(on_end));
    #[cfg(not(windows))]
    drop(on_end);
}

#[cfg(windows)]
mod win32 {
    use std::sync::OnceLock;

    use ::windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use ::windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW,
        TranslateMessage, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };
    use ::windows::core::{PCWSTR, w};

    use super::{WM_QUERYENDSESSION, ends_session};

    const CLASS: PCWSTR = w!("FlaxativeSessionEnd");

    /// The callback, set once by the first [`watch`].
    static ON_END: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

    pub(super) fn watch(on_end: Box<dyn Fn() + Send + Sync>) {
        if ON_END.set(on_end).is_err() {
            return;
        }
        let started = std::thread::Builder::new()
            .name("session-end".to_owned())
            .spawn(run);
        if let Err(error) = started {
            tracing::warn!(%error, "the session end watcher did not start");
        }
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_QUERYENDSESSION {
            // The session may end: the client never holds it up.
            return LRESULT(1);
        }
        if ends_session(message, wparam.0) {
            if let Some(on_end) = ON_END.get() {
                on_end();
            }
            return LRESULT(0);
        }
        // SAFETY: the window procedure's own arguments, passed on as Windows requires.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// The watcher's thread: the hidden window, then its message loop for the process's life.
    fn run() {
        // SAFETY: no module name: the handle of this process's executable, not refcounted.
        let Some(instance) = unsafe { GetModuleHandleW(None) }.ok().map(HINSTANCE::from) else {
            tracing::warn!("the session end watcher has no module handle");
            return;
        };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        // SAFETY: `class` is a valid WNDCLASSW whose name is static and whose window procedure
        // lives for the process; registering it twice fails harmlessly.
        let _atom = unsafe { RegisterClassW(&raw const class) };
        // SAFETY: the class is registered; the names are static; no parent (a top-level window,
        // which the session messages reach, unlike a message-only one), menu or creation data.
        // The window is never shown.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS,
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
        };
        if let Err(error) = window {
            tracing::warn!(%error, "the session end watcher has no window");
            return;
        }
        let mut message = MSG::default();
        loop {
            // SAFETY: `message` is a valid MSG; every message of this thread, its window's
            // included.
            let got = unsafe { GetMessageW(&raw mut message, None, 0, 0) };
            if got.0 <= 0 {
                break;
            }
            // SAFETY: a message this thread's queue returned, dispatched to its window.
            unsafe {
                let _ = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_session_that_really_ends_counts() {
        assert!(ends_session(WM_ENDSESSION, 1));
        // The end was cancelled.
        assert!(!ends_session(WM_ENDSESSION, 0));
        assert!(!ends_session(WM_QUERYENDSESSION, 1));
    }
}
