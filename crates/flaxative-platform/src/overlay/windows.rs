//! The overlay on Windows (spec §6.3): a layered `WS_POPUP` window of the client's own
//! process, on a thread of its own with its own message loop.
//!
//! - **Click-through and no focus.** The extended styles are [`EX_STYLES`]:
//!   `WS_EX_LAYERED | WS_EX_TRANSPARENT` (hit testing passes through the window),
//!   `WS_EX_TOPMOST`, `WS_EX_NOACTIVATE` (never activated, so a fullscreen game is never
//!   minimised) and `WS_EX_TOOLWINDOW` (not in the task bar or Alt+Tab). The window procedure
//!   also answers `WM_NCHITTEST` with `HTTRANSPARENT` and `WM_MOUSEACTIVATE` with
//!   `MA_NOACTIVATE` ([`answer`]). It is shown with `SW_SHOWNOACTIVATE` only.
//! - **Picture.** Each new frame is copied into a top-down 32-bit DIB section
//!   ([`dib_header`], premultiplied BGRA from [`super::pixels`]) and handed to
//!   `UpdateLayeredWindow(ULW_ALPHA)` with per-pixel alpha ([`BLEND`]), which also moves and
//!   sizes the window. Windows keeps the picture: there is no `WM_PAINT` and nothing is drawn
//!   between frames. A frame identical to the one shown does nothing.
//! - **Topmost.** `HWND_TOPMOST` is re-asserted every [`RAISE_PERIOD`] while shown, by a
//!   window timer (`SetWindowPos` with [`RAISE_FLAGS`]: no move, no size, no activation). It
//!   draws nothing. The timer replaces a foreground-change hook on purpose (spec §12.1).
//! - **DPI.** The thread is per-monitor-v2 aware, so positions and sizes are physical pixels;
//!   the scale is the monitor's (`GetDpiForMonitor`, [`scale_from_dpi`]). A monitor's DPI
//!   changing (`WM_DPICHANGED`) or the panel moving to a monitor of another DPI is a
//!   [`SurfaceEvent::Scale`].
//! - **Outputs.** Monitors by GDI device name (`\\.\DISPLAY1`) from `EnumDisplayMonitors`
//!   ([`WindowsMonitor`]); automatic, or an unknown name, is the primary ([`monitor_for`]).
//!   They are reported at creation and again when they change ([`SurfaceEvent::Outputs`]).
//! - **Capture.** `set_capturable(false)` asks for `WDA_EXCLUDEFROMCAPTURE` from build 19041
//!   (Windows 10 2004) on, and asks for nothing before it ([`affinity_for`]: `WDA_MONITOR`,
//!   a black box in captures, is never used). Until the owner has seen the exclusion work on
//!   a layered window the answer is [`CaptureExclusion::Unknown`] ([`exclusion_for`]), which
//!   the client treats as "cannot exclude".
//! - **Exclusive fullscreen** is not supported and nothing is done to get above it (spec §4,
//!   §12.1). The lock screen is another desktop: nothing to do.
//!
//! The window is created at the first frame (or when the capture exclusion is first asked
//! for, so the answer is the system's), hidden by [`OverlaySurface::hide`] and destroyed when
//! the surface is dropped. Nothing here installs a hook, opens another process or touches
//! another program's window (spec §12.1).
//!
//! The constants and the arithmetic are compiled and tested on every OS
//! (`tests/overlay_windows_pure.rs`); [`LayeredOverlay`] exists on Windows only, where the
//! constants are also checked against the `windows` crate's at compile time.
//!
//! [`OverlaySurface::hide`]: super::OverlaySurface::hide
//! [`SurfaceEvent::Scale`]: super::SurfaceEvent::Scale
//! [`SurfaceEvent::Outputs`]: super::SurfaceEvent::Outputs

use std::time::Duration;

use flaxative_core::overlay::{CaptureExclusion, OverlayOutput};

use super::geometry::{self, Rect};
use super::{OverlayBitmap, Placement, pixels};

/// `WS_EX_LAYERED`: per-pixel alpha through `UpdateLayeredWindow`.
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
/// `WS_EX_TRANSPARENT`: with `WS_EX_LAYERED`, hit testing passes through the window.
pub const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
/// `WS_EX_TOPMOST`: above every window that is not topmost.
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
/// `WS_EX_NOACTIVATE`: never the foreground window, even when clicked.
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
/// `WS_EX_TOOLWINDOW`: not in the task bar or Alt+Tab.
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
/// The overlay window's extended styles (spec §6.3).
pub const EX_STYLES: u32 =
    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;

/// `WS_POPUP`: no caption, frame or system menu.
pub const WS_POPUP: u32 = 0x8000_0000;
/// The overlay window's style.
pub const STYLE: u32 = WS_POPUP;

/// `WM_NCHITTEST`: what part of the window is under the pointer.
pub const WM_NCHITTEST: u32 = 0x0084;
/// `WM_MOUSEACTIVATE`: a click would activate the window.
pub const WM_MOUSEACTIVATE: u32 = 0x0021;
/// `HTTRANSPARENT`: covered by another window of the same thread; the system goes on to the
/// window below.
pub const HTTRANSPARENT: isize = -1;
/// `MA_NOACTIVATE`: do not activate the window.
pub const MA_NOACTIVATE: isize = 3;

/// What the overlay's window procedure answers itself, without the default procedure: every
/// hit test is "transparent" and no click activates it.
#[must_use]
pub const fn answer(message: u32) -> Option<isize> {
    match message {
        WM_NCHITTEST => Some(HTTRANSPARENT),
        WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
        _ => None,
    }
}

/// How often `HWND_TOPMOST` is re-asserted while the window is shown: another topmost window,
/// or a game going "fullscreen", can come above it.
pub const RAISE_PERIOD: Duration = Duration::from_secs(1);
/// `SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE`: the re-raise changes the stacking only.
pub const RAISE_FLAGS: u32 = 0x0001 | 0x0002 | 0x0010;

/// `ULW_ALPHA`: blend with the [`BLEND`] function (per-pixel alpha).
pub const ULW_ALPHA: u32 = 0x0000_0002;

/// A `BLENDFUNCTION`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blend {
    /// `AC_SRC_OVER`.
    pub op: u8,
    pub flags: u8,
    /// Applied on top of the per-pixel alpha.
    pub constant_alpha: u8,
    /// `AC_SRC_ALPHA`: the source has premultiplied per-pixel alpha.
    pub alpha_format: u8,
}

/// The overlay's blend: the bitmap's own premultiplied alpha over the screen, nothing more
/// (the panel's opacity is already in the pixels).
pub const BLEND: Blend = Blend {
    op: 0,
    flags: 0,
    constant_alpha: 255,
    alpha_format: 1,
};

/// The `BITMAPINFOHEADER` of the overlay's DIB section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DibHeader {
    pub width: i32,
    /// Negative: rows run top to bottom, as the renderer stores them.
    pub height: i32,
    pub planes: u16,
    pub bit_count: u16,
    /// `BI_RGB`: uncompressed (with 32 bits, the fourth byte is the alpha).
    pub compression: u32,
}

impl DibHeader {
    /// The bytes of the section's pixels: 32 bits per pixel, so rows need no padding.
    #[must_use]
    pub fn image_bytes(&self) -> usize {
        let width = usize::try_from(self.width.unsigned_abs()).unwrap_or(usize::MAX);
        let height = usize::try_from(self.height.unsigned_abs()).unwrap_or(usize::MAX);
        width.saturating_mul(height).saturating_mul(4)
    }
}

/// The header of a `width × height` top-down 32-bit DIB; `None` for an empty size or one
/// Windows cannot take.
#[must_use]
pub fn dib_header(width: u32, height: u32) -> Option<DibHeader> {
    if width == 0 || height == 0 {
        return None;
    }
    let width = i32::try_from(width).ok()?;
    let height = i32::try_from(height).ok()?;
    // The bytes must fit a `u32` (`biSizeImage`) as well as memory.
    u32::try_from(i64::from(width) * i64::from(height) * 4).ok()?;
    Some(DibHeader {
        width,
        height: -height,
        planes: 1,
        bit_count: 32,
        compression: 0,
    })
}

/// The DIB's pixels for `bitmap`: premultiplied BGRA, what `UpdateLayeredWindow` blends with
/// `AC_SRC_ALPHA`.
#[must_use]
pub fn dib_pixels(bitmap: &OverlayBitmap) -> Vec<u8> {
    pixels::to_premultiplied_bgra(&bitmap.pixels)
}

/// The DPI of a monitor at 100 %.
pub const BASE_DPI: u32 = 96;

/// The scale range a monitor's DPI is brought into.
const MIN_SCALE: f32 = 1.0;
const MAX_SCALE: f32 = 4.0;

/// The scale of a monitor of `dpi`: dpi / 96, brought into 1–4; 1 when Windows gave none.
#[must_use]
pub fn scale_from_dpi(dpi: u32) -> f32 {
    if dpi == 0 {
        return 1.0;
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "a DPI is far below f32's exact integer range"
    )]
    let scale = dpi as f32 / BASE_DPI as f32;
    scale.clamp(MIN_SCALE, MAX_SCALE)
}

/// A monitor, as `EnumDisplayMonitors` and `GetMonitorInfoW` describe it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsMonitor {
    /// The GDI device name (`\\.\DISPLAY1`), as the "Display" setting stores it.
    pub name: String,
    /// `MONITORINFOF_PRIMARY`.
    pub primary: bool,
    /// The whole monitor (`rcMonitor`), in physical virtual-screen pixels.
    pub rect: Rect,
    /// Its effective DPI (`GetDpiForMonitor`, `MDT_EFFECTIVE_DPI`).
    pub dpi: u32,
}

/// A Win32 `RECT` (right and bottom exclusive) as a [`Rect`]; `None` when it is empty,
/// inverted or too large.
#[must_use]
pub fn monitor_rect(left: i32, top: i32, right: i32, bottom: i32) -> Option<Rect> {
    let width = i64::from(right) - i64::from(left);
    let height = i64::from(bottom) - i64::from(top);
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(Rect {
        x: left,
        y: top,
        width: u32::try_from(width)
            .ok()
            .filter(|&w| i32::try_from(w).is_ok())?,
        height: u32::try_from(height)
            .ok()
            .filter(|&h| i32::try_from(h).is_ok())?,
    })
}

/// The monitors as the settings list them, in physical pixels (on Windows the monitors of
/// mixed DPI share one physical coordinate space).
#[must_use]
pub fn outputs(monitors: &[WindowsMonitor]) -> Vec<OverlayOutput> {
    monitors
        .iter()
        .map(|monitor| OverlayOutput {
            name: monitor.name.clone(),
            x: monitor.rect.x,
            y: monitor.rect.y,
            width: monitor.rect.width,
            height: monitor.rect.height,
        })
        .collect()
}

/// The monitor `output` names; automatic (or an unknown name) is the primary, else the first.
#[must_use]
pub fn monitor_for<'a>(
    monitors: &'a [WindowsMonitor],
    output: Option<&str>,
) -> Option<&'a WindowsMonitor> {
    output
        .and_then(|name| monitors.iter().find(|monitor| monitor.name == name))
        .or_else(|| monitors.iter().find(|monitor| monitor.primary))
        .or_else(|| monitors.first())
}

/// Where a `size` panel goes: in the placement's corner of its monitor, the margin turned
/// into that monitor's device pixels. `None` without any monitor.
#[must_use]
pub fn origin_on(
    monitors: &[WindowsMonitor],
    placement: &Placement,
    size: (u32, u32),
) -> Option<(i32, i32)> {
    let monitor = monitor_for(monitors, placement.output.as_deref())?;
    let scale = f64::from(scale_from_dpi(monitor.dpi));
    let device = |logical: u32| {
        let pixels = (f64::from(logical) * scale)
            .round()
            .clamp(0.0, f64::from(u32::MAX));
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped into u32 just above"
        )]
        let pixels = pixels as u32;
        pixels
    };
    let (horizontal, vertical) = placement.margins();
    Some(geometry::origin(
        placement.corner,
        (device(horizontal), device(vertical)),
        monitor.rect,
        size,
    ))
}

/// The first Windows build with `WDA_EXCLUDEFROMCAPTURE`: Windows 10 2004.
pub const EXCLUDE_FROM_CAPTURE_BUILD: u32 = 19041;
/// `WDA_NONE`: the window is captured as shown (the default).
pub const WDA_NONE: u32 = 0x0000_0000;
/// `WDA_MONITOR`: the window is black in captures. Never used.
pub const WDA_MONITOR: u32 = 0x0000_0001;
/// `WDA_EXCLUDEFROMCAPTURE`: the window is left out of captures.
pub const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;

/// Whether the owner has seen `WDA_EXCLUDEFROMCAPTURE` keep this layered window out of a
/// screenshot, a Flaxative monitor share and OBS (spikes §4, spec §14). Until then the
/// exclusion is reported [`CaptureExclusion::Unknown`].
pub const EXCLUSION_CHECKED: bool = false;

/// The display affinity to set for "Show in screen captures" = `capturable` on Windows
/// `build`; `None`: set nothing (the window cannot be left out on that build, and the value
/// would act as `WDA_MONITOR` there).
#[must_use]
pub fn affinity_for(capturable: bool, build: Option<u32>) -> Option<u32> {
    if capturable {
        Some(WDA_NONE)
    } else if build.is_some_and(|build| build >= EXCLUDE_FROM_CAPTURE_BUILD) {
        Some(WDA_EXCLUDEFROMCAPTURE)
    } else {
        None
    }
}

/// What the settings are told about leaving the window out of captures on `build`, when the
/// last `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` `succeeded` (or would be asked).
#[must_use]
pub fn exclusion_for(build: Option<u32>, succeeded: bool) -> CaptureExclusion {
    let supported = build.is_some_and(|build| build >= EXCLUDE_FROM_CAPTURE_BUILD);
    match (supported && succeeded, EXCLUSION_CHECKED) {
        (false, _) => CaptureExclusion::NotSupported,
        (true, true) => CaptureExclusion::Excluded,
        (true, false) => CaptureExclusion::Unknown,
    }
}

/// The build number from the registry's `CurrentBuildNumber` text.
#[must_use]
pub fn parse_build(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(windows)]
pub use system::LayeredOverlay;

/// The Windows surface [`super::system_overlay`] hands out.
#[cfg(windows)]
pub(super) fn system()
-> Result<Box<dyn super::OverlaySurface>, flaxative_core::overlay::Unavailable> {
    match LayeredOverlay::new() {
        Ok(overlay) => Ok(Box::new(overlay)),
        Err(error) => {
            tracing::warn!(%error, "overlay: no layered window");
            Err(flaxative_core::overlay::Unavailable::NoDisplay)
        }
    }
}

#[cfg(windows)]
mod system {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};

    use ::windows::Win32::Foundation::{
        COLORREF, ERROR_CLASS_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HINSTANCE, HWND, LPARAM,
        LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use ::windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW, HBITMAP, HDC,
        HGDIOBJ, HMONITOR, MONITORINFO, MONITORINFOEXW, SelectObject,
    };
    use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use ::windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use ::windows::Win32::System::Threading::GetCurrentThreadId;
    use ::windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
        SetThreadDpiAwarenessContext,
    };
    use ::windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
        GetMessageW, GetWindowThreadProcessId, HWND_TOPMOST, KillTimer, MONITORINFOF_PRIMARY, MSG,
        PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassExW, SET_WINDOW_POS_FLAGS,
        SW_HIDE, SW_SHOWNOACTIVATE, SetTimer, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
        TranslateMessage, UPDATE_LAYERED_WINDOW_FLAGS, UnregisterClassW, UpdateLayeredWindow,
        WINDOW_DISPLAY_AFFINITY, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_DISPLAYCHANGE,
        WM_DPICHANGED, WM_TIMER, WNDCLASSEXW,
    };
    use ::windows::core::{BOOL, PCWSTR, w};
    use flaxative_core::overlay::{CaptureExclusion, OverlayBackend};

    use super::super::{
        OverlayBitmap, OverlayError, OverlaySurface, Placement, SurfaceCapabilities, SurfaceEvent,
        SurfaceWake, WakeSlot, forbidden, note_display_connection, pixels,
    };
    use super::{
        BASE_DPI, BLEND, EX_STYLES, RAISE_FLAGS, RAISE_PERIOD, STYLE, ULW_ALPHA, WindowsMonitor,
        affinity_for, answer, dib_header, exclusion_for, monitor_for, monitor_rect, origin_on,
        outputs, parse_build, scale_from_dpi,
    };

    // The constants the pure half states, checked against the SDK's.
    const _: () = {
        use ::windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB};
        use ::windows::Win32::UI::WindowsAndMessaging as wm;
        assert!(super::WS_EX_LAYERED == wm::WS_EX_LAYERED.0);
        assert!(super::WS_EX_TRANSPARENT == wm::WS_EX_TRANSPARENT.0);
        assert!(super::WS_EX_TOPMOST == wm::WS_EX_TOPMOST.0);
        assert!(super::WS_EX_NOACTIVATE == wm::WS_EX_NOACTIVATE.0);
        assert!(super::WS_EX_TOOLWINDOW == wm::WS_EX_TOOLWINDOW.0);
        assert!(super::WS_POPUP == wm::WS_POPUP.0);
        assert!(super::WM_NCHITTEST == wm::WM_NCHITTEST);
        assert!(super::WM_MOUSEACTIVATE == wm::WM_MOUSEACTIVATE);
        assert!(super::HTTRANSPARENT == wm::HTTRANSPARENT as isize);
        assert!(super::MA_NOACTIVATE == wm::MA_NOACTIVATE as isize);
        assert!(super::RAISE_FLAGS == wm::SWP_NOSIZE.0 | wm::SWP_NOMOVE.0 | wm::SWP_NOACTIVATE.0);
        assert!(super::ULW_ALPHA == wm::ULW_ALPHA.0);
        assert!(super::WDA_NONE == wm::WDA_NONE.0);
        assert!(super::WDA_MONITOR == wm::WDA_MONITOR.0);
        assert!(super::WDA_EXCLUDEFROMCAPTURE == wm::WDA_EXCLUDEFROMCAPTURE.0);
        assert!(super::BLEND.op as u32 == AC_SRC_OVER);
        assert!(super::BLEND.alpha_format as u32 == AC_SRC_ALPHA);
        assert!(BI_RGB.0 == 0);
    };

    /// The window class.
    const CLASS_NAME: PCWSTR = w!("FlaxativeOverlay");
    /// The window's title: never shown (no caption, not in Alt+Tab), for Spy++ and the like.
    const WINDOW_NAME: PCWSTR = w!("Flaxative overlay");
    /// The re-raise timer's id.
    const RAISE_TIMER: usize = 1;
    /// Posted to the thread: commands are waiting in the channel.
    const WM_OVERLAY_COMMAND: u32 = WM_APP + 0x0f1;
    /// How often the thread looks at the foreground window (#1553): a thread timer, alive
    /// with the thread, mapped or not (no event hook: the hard rule).
    const FRONT_PERIOD_MS: u32 = 500;

    /// What the window procedure saw, for the thread's loop to act on.
    #[derive(Clone, Copy, Debug)]
    enum Note {
        /// `WM_DPICHANGED`: the window's monitor has this DPI now.
        Dpi(u32),
        /// `WM_DISPLAYCHANGE`: monitors came, went or changed.
        Displays,
    }

    thread_local! {
        /// Filled by the window procedure, drained by the loop, on the overlay's thread.
        static NOTES: RefCell<Vec<Note>> = const { RefCell::new(Vec::new()) };
    }

    fn note(note: Note) {
        NOTES.with(|notes| notes.borrow_mut().push(note));
    }

    fn take_notes() -> Vec<Note> {
        NOTES.with(|notes| std::mem::take(&mut *notes.borrow_mut()))
    }

    /// What the caller asks of the thread.
    enum Command {
        Present {
            bitmap: OverlayBitmap,
            placement: Placement,
            reply: Sender<Result<(), OverlayError>>,
        },
        Hide {
            reply: Sender<Result<(), OverlayError>>,
        },
        SetCapturable {
            capturable: bool,
            reply: Sender<CaptureExclusion>,
        },
        Quit,
    }

    fn backend(error: impl std::fmt::Display) -> OverlayError {
        OverlayError::Backend(error.to_string())
    }

    fn lock_events(
        events: &Mutex<Vec<SurfaceEvent>>,
    ) -> std::sync::MutexGuard<'_, Vec<SurfaceEvent>> {
        events.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The overlay's layered window (spec §6.3). See the module's documentation.
    pub struct LayeredOverlay {
        commands: Sender<Command>,
        thread_id: u32,
        thread: Option<JoinHandle<()>>,
        events: Arc<Mutex<Vec<SurfaceEvent>>>,
        /// The runtime's wake: the thread calls it when it queued events or ended (#1062).
        wake: WakeSlot,
        exclusion: CaptureExclusion,
        lost: bool,
        lost_reported: bool,
    }

    impl std::fmt::Debug for LayeredOverlay {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("LayeredOverlay")
                .field("thread_id", &self.thread_id)
                .field("exclusion", &self.exclusion)
                .field("lost", &self.lost)
                .finish_non_exhaustive()
        }
    }

    impl LayeredOverlay {
        /// Starts the overlay's thread: per-monitor-v2 DPI awareness, its message queue, the
        /// window class, the monitors and the Windows build. Shows nothing: the window is
        /// made at the first frame.
        ///
        /// # Errors
        ///
        /// `FLUXER_OVERLAY_FORBID` is set (nothing is started), or the thread or the window
        /// class could not be made.
        pub fn new() -> Result<Self, OverlayError> {
            if forbidden() {
                return Err(backend("FLUXER_OVERLAY_FORBID is set"));
            }
            note_display_connection();
            let (commands, receiver) = mpsc::channel();
            let (ready, started) = mpsc::sync_channel(1);
            let events = Arc::new(Mutex::new(Vec::new()));
            let thread_events = Arc::clone(&events);
            let wake = WakeSlot::default();
            let thread_wake = wake.clone();
            let thread = thread::Builder::new()
                .name("flaxative-overlay-windows".to_owned())
                .spawn(move || {
                    run(&receiver, &ready, thread_events, &thread_wake);
                    // Ended: the runtime sees the surface lost at once.
                    thread_wake.wake();
                })
                .map_err(backend)?;
            match started.recv() {
                Ok(Ok((thread_id, exclusion))) => Ok(Self {
                    commands,
                    thread_id,
                    thread: Some(thread),
                    events,
                    wake,
                    exclusion,
                    lost: false,
                    lost_reported: false,
                }),
                Ok(Err(error)) => {
                    let _ = thread.join();
                    Err(error)
                }
                Err(_) => {
                    let _ = thread.join();
                    Err(backend("the overlay thread ended while starting"))
                }
            }
        }

        /// Hands `command` to the thread and wakes it.
        fn send(&self, command: Command) -> bool {
            if self.commands.send(command).is_err() {
                return false;
            }
            // SAFETY: posting a message with no pointer in it to a thread id this surface
            // started; a thread that is gone makes the call fail, nothing else.
            unsafe { PostThreadMessageW(self.thread_id, WM_OVERLAY_COMMAND, WPARAM(0), LPARAM(0)) }
                .is_ok()
        }

        /// Sends the command `make` builds and waits for its answer; `None` when the thread
        /// is gone (the surface is lost).
        fn request<T>(&mut self, make: impl FnOnce(Sender<T>) -> Command) -> Option<T> {
            if self.lost {
                return None;
            }
            let (reply, answer) = mpsc::channel();
            let answered = if self.send(make(reply)) {
                answer.recv().ok()
            } else {
                None
            };
            if answered.is_none() {
                self.lost = true;
            }
            answered
        }
    }

    impl OverlaySurface for LayeredOverlay {
        fn present(
            &mut self,
            bitmap: &OverlayBitmap,
            placement: &Placement,
        ) -> Result<(), OverlayError> {
            bitmap.check()?;
            let bitmap = bitmap.clone();
            let placement = placement.clone();
            self.request(|reply| Command::Present {
                bitmap,
                placement,
                reply,
            })
            .unwrap_or(Err(OverlayError::Lost))
        }

        fn hide(&mut self) -> Result<(), OverlayError> {
            if self.lost {
                // Nothing of a lost surface is on screen.
                return Ok(());
            }
            self.request(|reply| Command::Hide { reply })
                .unwrap_or(Ok(()))
        }

        fn set_capturable(&mut self, capturable: bool) -> CaptureExclusion {
            if let Some(exclusion) =
                self.request(|reply| Command::SetCapturable { capturable, reply })
            {
                self.exclusion = exclusion;
            }
            self.exclusion
        }

        fn events(&mut self) -> Vec<SurfaceEvent> {
            let mut events = std::mem::take(&mut *lock_events(&self.events));
            if !self.lost && self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
                self.lost = true;
            }
            if self.lost && !self.lost_reported {
                self.lost_reported = true;
                events.push(SurfaceEvent::Lost);
            }
            events
        }

        fn set_wake(&mut self, wake: SurfaceWake) {
            self.wake.set(wake);
        }

        fn capabilities(&self) -> SurfaceCapabilities {
            SurfaceCapabilities {
                backend: OverlayBackend::Windows,
                experimental: false,
                transparency: true,
                exclusion: self.exclusion,
            }
        }
    }

    impl Drop for LayeredOverlay {
        fn drop(&mut self) {
            let _ = self.send(Command::Quit);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// The overlay's thread: sets itself up, reports ready, then runs the message loop until
    /// told to quit or the surface is dropped. Every window and GDI object it made is
    /// released on the way out (RAII).
    fn run(
        commands: &Receiver<Command>,
        ready: &SyncSender<Result<(u32, CaptureExclusion), OverlayError>>,
        events: Arc<Mutex<Vec<SurfaceEvent>>>,
        wake: &WakeSlot,
    ) {
        let mut worker = match Worker::start(events) {
            Ok(worker) => worker,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        // SAFETY: no argument.
        let thread_id = unsafe { GetCurrentThreadId() };
        if ready.send(Ok((thread_id, worker.exclusion))).is_err() {
            return;
        }
        let mut message = MSG::default();
        loop {
            // SAFETY: `message` is a live `MSG` this loop owns; every window of this thread.
            let got = unsafe { GetMessageW(&raw mut message, None, 0, 0) };
            if got.0 == 0 || got.0 == -1 {
                // WM_QUIT, or the queue failed.
                return;
            }
            if message.hwnd.is_invalid()
                && message.message == WM_TIMER
                && worker
                    .front_timer
                    .as_ref()
                    .is_some_and(|timer| timer.0 == message.wParam.0)
            {
                worker.refresh_front();
            } else if message.hwnd.is_invalid() && message.message == WM_OVERLAY_COMMAND {
                while let Ok(command) = commands.try_recv() {
                    if !worker.run(command) {
                        return;
                    }
                }
            } else {
                // SAFETY: a message this thread's queue just returned.
                unsafe {
                    let _ = TranslateMessage(&raw const message);
                    DispatchMessageW(&raw const message);
                }
            }
            worker.after_messages();
            if worker.has_events() {
                wake.wake();
            }
        }
    }

    /// The window class, unregistered when dropped (after every window of it).
    struct Class {
        instance: HINSTANCE,
        /// Registered by this thread (another overlay's thread may have registered it).
        owned: bool,
    }

    impl Class {
        fn register() -> Result<Self, OverlayError> {
            // SAFETY: a null module name is this executable.
            let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }.map_err(backend)?.into();
            let class = WNDCLASSEXW {
                cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(0),
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: CLASS_NAME,
                ..WNDCLASSEXW::default()
            };
            // SAFETY: `class` is a filled `WNDCLASSEXW` whose name is a static string and
            // whose procedure lives for the program.
            if unsafe { RegisterClassExW(&raw const class) } != 0 {
                return Ok(Self {
                    instance,
                    owned: true,
                });
            }
            // SAFETY: no argument; read at once after the failed call.
            let error = unsafe { GetLastError() };
            if error == ERROR_CLASS_ALREADY_EXISTS {
                Ok(Self {
                    instance,
                    owned: false,
                })
            } else {
                Err(backend(format!("RegisterClassExW failed ({})", error.0)))
            }
        }
    }

    impl Drop for Class {
        fn drop(&mut self) {
            if self.owned {
                // SAFETY: the class this thread registered; it fails harmlessly while another
                // thread's window still uses it.
                let _ = unsafe { UnregisterClassW(CLASS_NAME, Some(self.instance)) };
            }
        }
    }

    /// The window, destroyed (its timer first) when dropped, on the thread that made it.
    struct Window {
        hwnd: HWND,
        timer: bool,
    }

    impl Window {
        fn create(
            class: &Class,
            origin: (i32, i32),
            size: (i32, i32),
        ) -> Result<Self, OverlayError> {
            // SAFETY: a registered class and static strings; no parent, menu or creation data.
            // The window is not shown: a layered window shows nothing before its first
            // `UpdateLayeredWindow`, and `ShowWindow` comes after that.
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(EX_STYLES),
                    CLASS_NAME,
                    WINDOW_NAME,
                    WINDOW_STYLE(STYLE),
                    origin.0,
                    origin.1,
                    size.0,
                    size.1,
                    None,
                    None,
                    Some(class.instance),
                    None,
                )
            }
            .map_err(backend)?;
            Ok(Self { hwnd, timer: false })
        }

        /// Starts or stops the re-raise timer.
        fn set_timer(&mut self, on: bool) {
            if on && !self.timer {
                let period = u32::try_from(RAISE_PERIOD.as_millis()).unwrap_or(1000);
                // SAFETY: this thread's live window; no callback (`WM_TIMER` arrives instead).
                self.timer = unsafe { SetTimer(Some(self.hwnd), RAISE_TIMER, period, None) } != 0;
            } else if !on && self.timer {
                // SAFETY: the timer this window started.
                let _ = unsafe { KillTimer(Some(self.hwnd), RAISE_TIMER) };
                self.timer = false;
            }
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            self.set_timer(false);
            // SAFETY: this thread's window, destroyed once.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }

    /// A memory device context, deleted when dropped.
    struct MemoryDc(HDC);

    impl Drop for MemoryDc {
        fn drop(&mut self) {
            // SAFETY: a DC `CreateCompatibleDC` made, deleted once.
            let _ = unsafe { DeleteDC(self.0) };
        }
    }

    /// A DIB section, deleted when dropped (after it is deselected).
    struct DibSection(HBITMAP);

    impl Drop for DibSection {
        fn drop(&mut self) {
            // SAFETY: a bitmap `CreateDIBSection` made, no longer selected, deleted once.
            let _ = unsafe { DeleteObject(HGDIOBJ::from(self.0)) };
        }
    }

    /// A bitmap selected into a DC; the previous object is selected back when dropped.
    struct Selection {
        dc: HDC,
        previous: HGDIOBJ,
    }

    impl Drop for Selection {
        fn drop(&mut self) {
            // SAFETY: the DC is still alive (dropped after this) and `previous` came from it.
            unsafe { SelectObject(self.dc, self.previous) };
        }
    }

    /// Hands `bitmap` to the layered window at `origin`: a top-down 32-bit DIB section of
    /// premultiplied BGRA, blended with per-pixel alpha. The window takes the size of the
    /// bitmap. Every GDI object is released before returning, on every path.
    fn update_layered(
        hwnd: HWND,
        origin: (i32, i32),
        bitmap: &OverlayBitmap,
    ) -> Result<(), OverlayError> {
        let header = dib_header(bitmap.width, bitmap.height)
            .ok_or_else(|| backend("the overlay bitmap cannot be a DIB"))?;
        let bytes = header.image_bytes();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
                biWidth: header.width,
                biHeight: header.height,
                biPlanes: header.planes,
                biBitCount: header.bit_count,
                biCompression: header.compression,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        // SAFETY: a memory DC compatible with the screen; checked for null below.
        let dc = MemoryDc(unsafe { CreateCompatibleDC(None) });
        if dc.0.is_invalid() {
            return Err(backend("CreateCompatibleDC failed"));
        }
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: `info` describes a 32-bit top-down DIB; `bits` receives its memory, owned
        // by the section, which `DibSection` deletes.
        let section = DibSection(
            unsafe {
                CreateDIBSection(
                    Some(dc.0),
                    &raw const info,
                    DIB_RGB_COLORS,
                    &raw mut bits,
                    None,
                    0,
                )
            }
            .map_err(backend)?,
        );
        if bits.is_null() {
            return Err(backend("CreateDIBSection gave no pixels"));
        }
        // SAFETY: the section's memory is `bytes` long (32 bits per pixel, no row padding),
        // lives as long as `section`, and nothing else reads or writes it until
        // `UpdateLayeredWindow` below.
        let target = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), bytes) };
        pixels::to_premultiplied_bgra_into(&bitmap.pixels, target);
        // SAFETY: a live DC and a live bitmap; `Selection` selects the old object back.
        let selection = Selection {
            dc: dc.0,
            previous: unsafe { SelectObject(dc.0, HGDIOBJ::from(section.0)) },
        };
        let position = POINT {
            x: origin.0,
            y: origin.1,
        };
        let size = SIZE {
            cx: header.width,
            cy: header.height.saturating_neg(),
        };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: BLEND.op,
            BlendFlags: BLEND.flags,
            SourceConstantAlpha: BLEND.constant_alpha,
            AlphaFormat: BLEND.alpha_format,
        };
        // SAFETY: this thread's layered window; every pointer is to a local that outlives
        // the call; the source DC has the section selected.
        let result = unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&raw const position),
                Some(&raw const size),
                Some(dc.0),
                Some(&raw const source),
                COLORREF(0),
                Some(&raw const blend),
                UPDATE_LAYERED_WINDOW_FLAGS(ULW_ALPHA),
            )
        };
        drop(selection);
        drop(section);
        drop(dc);
        result.map_err(backend)
    }

    /// `HWND_TOPMOST` again, without moving, sizing or activating the window.
    fn raise(hwnd: HWND) {
        // SAFETY: this thread's live window.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SET_WINDOW_POS_FLAGS(RAISE_FLAGS),
            )
        };
    }

    /// A NUL-terminated UTF-16 buffer as text.
    fn text(wide: &[u16]) -> String {
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..end])
    }

    /// Every monitor, in `EnumDisplayMonitors`' order; empty when Windows does not answer.
    fn read_monitors() -> Vec<WindowsMonitor> {
        /// Adds `monitor` to the `Vec<WindowsMonitor>` that `data` points at; always goes on.
        unsafe extern "system" fn collect(
            monitor: HMONITOR,
            _hdc: HDC,
            _clip: *mut RECT,
            data: LPARAM,
        ) -> BOOL {
            // SAFETY: `data` is the address of the `Vec` below, which outlives the
            // `EnumDisplayMonitors` call that calls this, on this thread, one call at a time.
            let found = unsafe { &mut *(data.0 as *mut Vec<WindowsMonitor>) };
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = u32::try_from(size_of::<MONITORINFOEXW>()).unwrap_or(0);
            // SAFETY: `monitor` comes from this enumeration; `info` is as large as `cbSize`
            // says and starts with the `MONITORINFO` the call fills.
            let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
            if ok.as_bool() {
                let edges = info.monitorInfo.rcMonitor;
                if let Some(rect) = monitor_rect(edges.left, edges.top, edges.right, edges.bottom) {
                    let mut dpi_x = 0u32;
                    let mut dpi_y = 0u32;
                    // SAFETY: as above; the two out-values are locals.
                    let dpi = unsafe {
                        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y)
                    }
                    .map_or(BASE_DPI, |()| dpi_x);
                    found.push(WindowsMonitor {
                        name: text(&info.szDevice),
                        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                        rect,
                        dpi,
                    });
                }
            }
            BOOL::from(true)
        }

        let mut found: Vec<WindowsMonitor> = Vec::new();
        // SAFETY: no DC and no clip: every monitor of the virtual screen. `collect` only
        // reads the monitor's information and pushes onto `found`, which outlives the call.
        let listed = unsafe {
            EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut found as isize))
        };
        if listed.as_bool() { found } else { Vec::new() }
    }

    /// The Windows build (`CurrentBuildNumber`); `None` when the registry does not say.
    fn os_build() -> Option<u32> {
        let mut data = [0u16; 32];
        let mut size = u32::try_from(size_of_val(&data)).ok()?;
        // SAFETY: static NUL-terminated names; `data` is `size` bytes long and `size` says so,
        // so the call writes at most that many bytes into it.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
                w!("CurrentBuildNumber"),
                RRF_RT_REG_SZ,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&raw mut size),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        parse_build(&text(&data))
    }

    /// What is shown: the frame and where.
    #[derive(PartialEq)]
    struct Shown {
        bitmap: OverlayBitmap,
        origin: (i32, i32),
    }

    /// The thread's state. Lives and dies on the overlay's thread.
    struct Worker {
        // Dropped in this order: the window before its class.
        window: Option<Window>,
        class: Class,
        monitors: Vec<WindowsMonitor>,
        build: Option<u32>,
        capturable: bool,
        exclusion: CaptureExclusion,
        scale: f32,
        last: Option<Shown>,
        shown: bool,
        events: Arc<Mutex<Vec<SurfaceEvent>>>,
        /// The foreground window's timer, while the thread lives (#1553).
        front_timer: Option<FrontTimer>,
        /// The process of the foreground window, as last reported.
        front: Option<u32>,
    }

    /// The thread's foreground timer (`SetTimer` without a window: `WM_TIMER` comes to the
    /// thread's queue), killed on drop.
    struct FrontTimer(usize);

    impl FrontTimer {
        fn set() -> Option<Self> {
            // SAFETY: a thread timer of this thread, no callback; killed on drop, here.
            let id = unsafe { SetTimer(None, 0, FRONT_PERIOD_MS, None) };
            if id == 0 {
                tracing::info!("overlay: the foreground window cannot be followed");
                None
            } else {
                Some(Self(id))
            }
        }
    }

    impl Drop for FrontTimer {
        fn drop(&mut self) {
            // SAFETY: the thread timer this thread set, killed once.
            let _ = unsafe { KillTimer(None, self.0) };
        }
    }

    /// The process of the foreground window; `None` without one.
    fn foreground_pid() -> Option<u32> {
        // SAFETY: no argument.
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0_u32;
        // SAFETY: a window handle (a stale one makes the call return 0) and a local out
        // value; reads the window's owner without a message to it.
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
        (thread != 0 && pid != 0).then_some(pid)
    }

    impl Worker {
        fn start(events: Arc<Mutex<Vec<SurfaceEvent>>>) -> Result<Self, OverlayError> {
            // SAFETY: changes this thread's own DPI awareness, before it has any window.
            let previous =
                unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            if previous.0.is_null() {
                tracing::warn!("overlay: per-monitor-v2 DPI awareness refused");
            }
            let mut message = MSG::default();
            // SAFETY: makes this thread's message queue exist, so posted commands are kept;
            // removes nothing.
            let _ = unsafe { PeekMessageW(&raw mut message, None, 0, 0, PM_NOREMOVE) };
            let class = Class::register()?;
            let monitors = read_monitors();
            let build = os_build();
            let scale = monitor_for(&monitors, None).map_or(1.0, |m| scale_from_dpi(m.dpi));
            tracing::info!(
                monitors = monitors.len(),
                build = build.unwrap_or(0),
                "overlay: layered window back end ready"
            );
            {
                let mut pending = lock_events(&events);
                pending.push(SurfaceEvent::Scale(scale));
                pending.push(SurfaceEvent::Outputs(outputs(&monitors)));
            }
            let mut worker = Self {
                window: None,
                class,
                monitors,
                build,
                capturable: true,
                exclusion: exclusion_for(build, true),
                scale,
                last: None,
                shown: false,
                events,
                front_timer: FrontTimer::set(),
                front: None,
            };
            worker.refresh_front();
            Ok(worker)
        }

        fn push(&self, event: SurfaceEvent) {
            lock_events(&self.events).push(event);
        }

        /// Whether events wait for the runtime's `events()`.
        fn has_events(&self) -> bool {
            !lock_events(&self.events).is_empty()
        }

        /// Runs one command; `false` ends the thread.
        fn run(&mut self, command: Command) -> bool {
            match command {
                Command::Present {
                    bitmap,
                    placement,
                    reply,
                } => {
                    let _ = reply.send(self.present(bitmap, &placement));
                }
                Command::Hide { reply } => {
                    let _ = reply.send(self.hide());
                }
                Command::SetCapturable { capturable, reply } => {
                    let _ = reply.send(self.set_capturable(capturable));
                }
                Command::Quit => return false,
            }
            self.after_messages();
            true
        }

        /// Acts on what the window procedure noted.
        fn after_messages(&mut self) {
            for note in take_notes() {
                match note {
                    Note::Dpi(dpi) => self.set_scale(scale_from_dpi(dpi)),
                    Note::Displays => self.refresh_monitors(),
                }
            }
        }

        /// Reads the foreground window's process again, and reports a change (#1553).
        fn refresh_front(&mut self) {
            let front = foreground_pid();
            if front != self.front {
                self.front = front;
                self.push(SurfaceEvent::FrontWindow(front));
            }
        }

        fn set_scale(&mut self, scale: f32) {
            if (scale - self.scale).abs() > f32::EPSILON {
                self.scale = scale;
                self.push(SurfaceEvent::Scale(scale));
            }
        }

        fn refresh_monitors(&mut self) {
            let monitors = read_monitors();
            if monitors != self.monitors {
                self.monitors = monitors;
                self.push(SurfaceEvent::Outputs(outputs(&self.monitors)));
            }
        }

        fn ensure_window(
            &mut self,
            origin: (i32, i32),
            size: (i32, i32),
        ) -> Result<HWND, OverlayError> {
            if let Some(window) = &self.window {
                return Ok(window.hwnd);
            }
            let window = Window::create(&self.class, origin, size)?;
            let hwnd = window.hwnd;
            self.window = Some(window);
            self.apply_affinity(hwnd);
            Ok(hwnd)
        }

        /// Sets the display affinity "Show in screen captures" asks for, where it can.
        fn apply_affinity(&mut self, hwnd: HWND) {
            let Some(affinity) = affinity_for(self.capturable, self.build) else {
                self.exclusion = exclusion_for(self.build, false);
                return;
            };
            // SAFETY: this thread's live window; a value `affinity_for` allows on this build.
            let set = unsafe { SetWindowDisplayAffinity(hwnd, WINDOW_DISPLAY_AFFINITY(affinity)) };
            if let Err(error) = &set {
                tracing::warn!(%error, affinity, "overlay: SetWindowDisplayAffinity failed");
            }
            if !self.capturable {
                self.exclusion = exclusion_for(self.build, set.is_ok());
            }
        }

        fn present(
            &mut self,
            bitmap: OverlayBitmap,
            placement: &Placement,
        ) -> Result<(), OverlayError> {
            bitmap.check()?;
            if bitmap.width == 0 || bitmap.height == 0 {
                return self.hide();
            }
            self.refresh_monitors();
            let size = (bitmap.width, bitmap.height);
            let origin = origin_on(&self.monitors, placement, size).unwrap_or((0, 0));
            if let Some(monitor) = monitor_for(&self.monitors, placement.output.as_deref()) {
                self.set_scale(scale_from_dpi(monitor.dpi));
            }
            let shown = Shown { bitmap, origin };
            if self.shown && self.last.as_ref() == Some(&shown) {
                return Ok(());
            }
            let window_size = (
                i32::try_from(size.0).map_err(backend)?,
                i32::try_from(size.1).map_err(backend)?,
            );
            let hwnd = self.ensure_window(origin, window_size)?;
            update_layered(hwnd, origin, &shown.bitmap)?;
            self.last = Some(shown);
            if self.shown {
                raise(hwnd);
            } else {
                // SAFETY: this thread's live window; shown without activating it.
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                raise(hwnd);
                if let Some(window) = &mut self.window {
                    window.set_timer(true);
                }
                self.shown = true;
            }
            Ok(())
        }

        fn hide(&mut self) -> Result<(), OverlayError> {
            if let Some(window) = &mut self.window
                && self.shown
            {
                window.set_timer(false);
                // SAFETY: this thread's live window.
                let _ = unsafe { ShowWindow(window.hwnd, SW_HIDE) };
            }
            self.shown = false;
            Ok(())
        }

        fn set_capturable(&mut self, capturable: bool) -> CaptureExclusion {
            self.capturable = capturable;
            if let Some(hwnd) = self.window.as_ref().map(|window| window.hwnd) {
                self.apply_affinity(hwnd);
            } else if !capturable {
                // Made now (not shown) so the answer is the system's, not a guess.
                match Window::create(&self.class, (0, 0), (1, 1)) {
                    Ok(window) => {
                        let hwnd = window.hwnd;
                        self.window = Some(window);
                        self.apply_affinity(hwnd);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "overlay: no window for the capture exclusion");
                        self.exclusion = exclusion_for(self.build, false);
                    }
                }
            }
            self.exclusion
        }
    }

    /// The overlay window's procedure: no hit, no activation, the re-raise timer, and DPI
    /// and display changes noted for the loop. Everything else is the default.
    extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(answer) = answer(message) {
            return LRESULT(answer);
        }
        match message {
            WM_TIMER if wparam.0 == RAISE_TIMER => {
                raise(hwnd);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                // The new DPI is in the low word (x and y are always equal).
                note(Note::Dpi(
                    u32::try_from(wparam.0 & 0xffff).unwrap_or(BASE_DPI),
                ));
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                note(Note::Displays);
                // SAFETY: called by the system on this thread with its own live `hwnd`.
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
            // SAFETY: as above.
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }
}
