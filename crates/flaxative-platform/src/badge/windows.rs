//! The task bar badge on Windows (Desktop shell 24, spec §9): an overlay icon on the window's
//! task bar button, as the original's `D/WindowsBadge.ts` (`win.setOverlayIcon`), through
//! `ITaskbarList3::SetOverlayIcon` on the window's `HWND`.
//!
//! The picture is [`image::render`](super::image::render) at the frame size the task bar's
//! small icons need ([`overlay_size`]), turned into an `HICON` that is destroyed right after
//! the call (the task bar keeps its own copy). Nothing to show removes the overlay (a null
//! icon). As the original, an unchanged picture is not sent again, except by
//! [`Badge::reapply`] (`refreshWindowsBadgeOverlay`, when the window is shown again).
//!
//! `ITaskbarList3` is a COM object of a single-threaded apartment: one thread of the badge's
//! own initialises COM, owns it and makes every call; [`OverlayBadge`] sends it what to show.
//! A failure (Explorer not running, the button not created yet) is logged and the next call
//! tries again.

use std::sync::Mutex;
use std::sync::mpsc::{self, Sender};
use std::thread;

use ::windows::Win32::Foundation::HWND;
use ::windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use ::windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateIcon, DestroyIcon, GetSystemMetrics, HICON, SM_CXSMICON,
};
use ::windows::core::HSTRING;
use iced::window::raw_window_handle::RawWindowHandle;

use flaxative_ui::shell::WindowRef;

use super::image::{description, label, overlay_size, render, shows};
use super::{Badge, BadgeState};

/// What the badge's thread is asked.
enum Op {
    Set(BadgeState),
    Dark(bool),
    Reapply,
}

/// The overlay icon on one window's task bar button. Dropping it ends its thread; the
/// overlay goes with the window.
pub struct OverlayBadge {
    ops: Mutex<Sender<Op>>,
}

impl OverlayBadge {
    /// The badge of `window`; `None` when it is not a Win32 window or the thread cannot start.
    #[must_use]
    pub fn new(window: WindowRef) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = window.window_handle() else {
            return None;
        };
        // The address only: an `HWND` is not `Send`, the thread rebuilds it.
        let hwnd = handle.hwnd.get();
        let (ops, receive) = mpsc::channel();
        thread::Builder::new()
            .name("badge".to_owned())
            .spawn(move || run(hwnd, &receive))
            .ok()?;
        Some(Self {
            ops: Mutex::new(ops),
        })
    }

    fn send(&self, op: Op) {
        let ops = self
            .ops
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The thread only ends when this sender is dropped.
        let _ = ops.send(op);
    }
}

impl Badge for OverlayBadge {
    fn set(&self, state: BadgeState) {
        self.send(Op::Set(state));
    }

    fn reapply(&self) {
        self.send(Op::Reapply);
    }

    fn set_dark(&self, dark: bool) {
        self.send(Op::Dark(dark));
    }
}

/// What was last sent to the task bar, to skip sending it again: the label (or the dot, or
/// nothing) and the colour.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Shown {
    label: Option<&'static str>,
    visible: bool,
    dark: bool,
}

/// The badge's thread: COM, the task bar object, and every call on them.
fn run(hwnd: isize, receive: &mpsc::Receiver<Op>) {
    // SAFETY: called once, first thing on this thread, which no one else uses; balanced by
    // `CoUninitialize` below when it succeeded.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let window = HWND(hwnd as *mut core::ffi::c_void);
    let mut taskbar: Option<ITaskbarList3> = None;
    let mut state = BadgeState::None;
    let mut dark = false;
    let mut shown: Option<Shown> = None;
    while let Ok(op) = receive.recv() {
        let force = match op {
            Op::Set(next) => {
                state = next;
                false
            }
            Op::Dark(next) => {
                dark = next;
                false
            }
            Op::Reapply => true,
        };
        let next = Shown {
            label: label(state),
            visible: shows(state),
            dark,
        };
        if !force && shown == Some(next) {
            continue;
        }
        if taskbar.is_none() {
            taskbar = create_taskbar();
        }
        let Some(list) = taskbar.as_ref() else {
            continue;
        };
        match apply(list, window, state, dark) {
            Ok(()) => shown = Some(next),
            Err(error) => {
                tracing::warn!(%error, "the task bar badge could not be set");
                // Explorer may have restarted: a new object next time.
                taskbar = None;
                shown = None;
            }
        }
    }
    drop(taskbar);
    if com.is_ok() {
        // SAFETY: balances the successful `CoInitializeEx` above, on the same thread, after
        // the last COM object of this thread was released.
        unsafe { CoUninitialize() };
    }
}

/// The task bar object, initialised; `None` (logged) when Explorer does not answer.
fn create_taskbar() -> Option<ITaskbarList3> {
    // SAFETY: COM is initialised on this thread (or the call fails, which is handled).
    let created: ::windows::core::Result<ITaskbarList3> =
        unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) };
    // SAFETY: `HrInit` is the first call on a freshly created object, as its contract asks.
    match created.and_then(|list| unsafe { list.HrInit() }.map(|()| list)) {
        Ok(list) => Some(list),
        Err(error) => {
            tracing::warn!(%error, "the task bar is not available for the badge");
            None
        }
    }
}

/// Puts `state`'s picture on `window`'s button, or removes it.
fn apply(
    list: &ITaskbarList3,
    window: HWND,
    state: BadgeState,
    dark: bool,
) -> ::windows::core::Result<()> {
    let text = HSTRING::from(description(state));
    if !shows(state) {
        // SAFETY: a null icon removes the overlay; `window` is the client's window, valid
        // while this badge lives (the runtime drops the badge when the window closes).
        return unsafe { list.SetOverlayIcon(window, HICON::default(), &text) };
    }
    // SAFETY: a plain metric query.
    let small_icon = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let size = overlay_size(u32::try_from(small_icon).unwrap_or(0));
    let icon = icon(&render(state, dark, size))?;
    // SAFETY: `icon` is a live icon of ours; the task bar copies it. `window` as above.
    let result = unsafe { list.SetOverlayIcon(window, icon, &text) };
    // SAFETY: `icon` was created above and is no longer used.
    let _ = unsafe { DestroyIcon(icon) };
    result
}

/// An `HICON` of a straight RGBA picture: 32 bits per pixel with alpha (BGRA, top-down rows)
/// and an empty AND mask, as the alpha decides what shows.
fn icon(picture: &::image::RgbaImage) -> ::windows::core::Result<HICON> {
    let (width, height) = picture.dimensions();
    let bgra: Vec<u8> = picture
        .pixels()
        .flat_map(|pixel| {
            let [r, g, b, a] = pixel.0;
            [b, g, r, a]
        })
        .collect();
    // A 1-bit mask, rows padded to 16 bits; all zero.
    let mask_row = usize::try_from(width.div_ceil(16) * 2).unwrap_or(0);
    let mask = vec![0_u8; mask_row * usize::try_from(height).unwrap_or(0)];
    let width = i32::try_from(width).unwrap_or(0);
    let height = i32::try_from(height).unwrap_or(0);
    // SAFETY: `bgra` holds `width × height` 32-bit pixels and `mask` `height` rows of a 1-bit
    // mask padded to a 16-bit boundary, as `CreateIcon` reads them; both outlive the call,
    // which copies them.
    unsafe { CreateIcon(None, width, height, 1, 32, mask.as_ptr(), bgra.as_ptr()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every picture becomes an icon (no window or task bar needed).
    #[test]
    fn icon_of_every_state_is_created() {
        for state in [BadgeState::Count(1), BadgeState::Count(42), BadgeState::Dot] {
            for dark in [false, true] {
                for size in super::super::image::FRAME_SIZES {
                    let made = icon(&render(state, dark, size)).expect("an icon");
                    // SAFETY: created just above, not used after.
                    let _ = unsafe { DestroyIcon(made) };
                }
            }
        }
    }
}
