//! The in-game overlay's window (Overlay spec §5.2, §6): a small click-through, never-focused
//! top-level window of the client's own process, in a corner above whatever has the screen.
//!
//! As every platform module: a trait ([`OverlaySurface`]), a constructor
//! ([`system_overlay`]), a file per back end, a fake ([`fake::FakeOverlay`], feature `fake`)
//! and pure helpers tested on every OS ([`geometry`], [`pixels`], [`choose`]).
//!
//! The back ends: [`layer_shell`] on Wayland (Overlay 7), `x11` on X11 (Linux and the BSDs,
//! Overlay 8), [`windows`] on Windows (Overlay 9: a layered window; its constants and
//! arithmetic compile everywhere). Whatever happens here never
//! touches another process (spec §12.1): no injection, no hook, no handle in another program.
//!
//! **The forbid switch.** With [`FORBID_ENV`] set, [`system_overlay`] returns
//! [`Unavailable::Forbidden`] before anything connects to a display. `cargo xtask ci` sets it
//! for everything it runs, so no test or gate run shows a window on the desktop it runs on.
//! Every back end counts its display connections ([`note_display_connection`],
//! [`display_connections`]) so a test can show that nothing connected.

pub mod choose;
#[cfg(feature = "fake")]
pub mod fake;
pub mod geometry;
pub mod layer_shell;
#[cfg(all(unix, not(target_os = "macos")))]
pub mod lock_linux;
pub mod pixels;
pub mod windows;
#[cfg(all(unix, not(target_os = "macos")))]
pub mod x11;

use std::ffi::OsStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub use choose::{Choice, DesktopFacts, choose};
pub use flaxative_core::overlay::{
    CaptureExclusion, OverlayBackend, OverlayCorner, OverlayOutput, Unavailable,
};

/// When set (to anything but empty or `0`), no back end touches a display (spec §5.2).
pub const FORBID_ENV: &str = "FLUXER_OVERLAY_FORBID";

/// The distance from the panel to the edges of its corner, in logical pixels (spec §3
/// row 10).
pub const DEFAULT_MARGIN: u32 = 16;

/// Whether this value of [`FORBID_ENV`] forbids the back ends: anything but unset, empty or
/// `0` does, as `FLUXER_CAMERA_FORBID`.
#[must_use]
pub fn forbidden_by(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0")
}

/// Whether the environment forbids the overlay's back ends ([`FORBID_ENV`]).
#[must_use]
pub fn forbidden() -> bool {
    forbidden_by(std::env::var_os(FORBID_ENV).as_deref())
}

/// Display connections the back ends have opened in this process.
static DISPLAY_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

/// Called by every back end right before it connects to a display server (a Wayland or X11
/// connection, a window class on Windows), after it has checked [`forbidden`].
pub fn note_display_connection() {
    DISPLAY_CONNECTIONS.fetch_add(1, Ordering::Relaxed);
}

/// How many display connections the back ends have opened in this process: the tests of the
/// forbid switch check it stays 0.
#[must_use]
pub fn display_connections() -> usize {
    DISPLAY_CONNECTIONS.load(Ordering::Relaxed)
}

/// One frame of the panel, as the renderer hands it over (spikes §1.3): `width × height`
/// device pixels, **premultiplied** RGBA8, row-major, `width × 4` bytes per row, no padding.
/// `scale` is the device pixels per logical pixel it was drawn at.
///
/// Each back end turns it into what its API takes (premultiplied BGRA in all three) with
/// [`pixels::to_premultiplied_bgra`]: a byte swap, no alpha arithmetic.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayBitmap {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub pixels: Vec<u8>,
}

impl OverlayBitmap {
    /// A bitmap of premultiplied RGBA8 `pixels`.
    ///
    /// # Errors
    ///
    /// [`OverlayError::InvalidBitmap`] when `pixels` is not `width × height × 4` bytes.
    pub fn new(width: u32, height: u32, scale: f32, pixels: Vec<u8>) -> Result<Self, OverlayError> {
        let bitmap = Self {
            width,
            height,
            scale,
            pixels,
        };
        bitmap.check()?;
        Ok(bitmap)
    }

    /// A bitmap from straight-alpha RGBA8 pixels, premultiplied here.
    ///
    /// # Errors
    ///
    /// [`OverlayError::InvalidBitmap`] when `pixels` is not `width × height × 4` bytes.
    pub fn from_straight_rgba(
        width: u32,
        height: u32,
        scale: f32,
        pixels: &[u8],
    ) -> Result<Self, OverlayError> {
        Self::new(width, height, scale, pixels::premultiply(pixels))
    }

    /// The bytes the size asks for.
    #[must_use]
    pub fn expected_len(&self) -> usize {
        usize::try_from(u64::from(self.width) * u64::from(self.height) * 4).unwrap_or(usize::MAX)
    }

    /// Whether the pixels match the size. Every back end checks this before drawing.
    ///
    /// # Errors
    ///
    /// [`OverlayError::InvalidBitmap`] when they do not.
    pub fn check(&self) -> Result<(), OverlayError> {
        if self.pixels.len() == self.expected_len() {
            Ok(())
        } else {
            Err(OverlayError::InvalidBitmap {
                width: self.width,
                height: self.height,
                len: self.pixels.len(),
            })
        }
    }
}

/// Where the panel goes (spec §5.2): a corner of an output, `margin` logical pixels from its
/// edges. Wayland needs only the anchor; X11 and Windows compute the origin with
/// [`geometry::origin`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Placement {
    pub corner: OverlayCorner,
    pub margin: u32,
    /// The output's name ("Display" setting); `None` is automatic (the compositor's choice
    /// on Wayland, the primary output on X11 and Windows). An unknown name is automatic.
    pub output: Option<String>,
    /// "Horizontal offset" and "Vertical offset" (#1059): logical pixels beyond the margin,
    /// away from the corner's side edge and from its top or bottom edge.
    pub offset: (u32, u32),
}

impl Placement {
    /// `corner` of the automatic output, with the [`DEFAULT_MARGIN`] and no offset.
    #[must_use]
    pub const fn new(corner: OverlayCorner) -> Self {
        Self {
            corner,
            margin: DEFAULT_MARGIN,
            output: None,
            offset: (0, 0),
        }
    }

    /// The distance from the corner's side edge and from its top or bottom edge, in logical
    /// pixels: the margin plus the offset on each axis.
    #[must_use]
    pub const fn margins(&self) -> (u32, u32) {
        (
            self.margin.saturating_add(self.offset.0),
            self.margin.saturating_add(self.offset.1),
        )
    }
}

/// What a surface reports between frames (spec §5.2, §5.4).
#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceEvent {
    /// The device pixels per logical pixel changed: redraw at this scale.
    Scale(f32),
    /// The outputs the back end knows, for the "Display" list. Replaces the last list.
    Outputs(Vec<OverlayOutput>),
    /// Partial alpha is shown (`true`) or not (`false`: no compositing manager on X11):
    /// redraw, opaque when `false`.
    Transparency(bool),
    /// The session's screen was locked or unlocked (X11, from logind): hide while locked.
    Locked(bool),
    /// The process that owns the window in front changed (X11: `_NET_ACTIVE_WINDOW`;
    /// Windows: the foreground window); `None` when the back end cannot tell (#1553).
    FrontWindow(Option<u32>),
    /// The window is gone (the compositor closed it, its output was unplugged): the runtime
    /// makes a new surface at the next frame.
    Lost,
}

/// What a surface calls when it has news for [`OverlaySurface::events`] (#1062): the runtime
/// wakes and reads them. Called from the back end's own threads; it must not block.
pub type SurfaceWake = Arc<dyn Fn() + Send + Sync>;

/// Where a back end keeps the [`SurfaceWake`] its threads call: empty until
/// [`OverlaySurface::set_wake`], then the runtime's. Cheap to clone; every clone shares the
/// slot.
#[derive(Clone, Default)]
pub struct WakeSlot(Arc<Mutex<Option<SurfaceWake>>>);

impl std::fmt::Debug for WakeSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WakeSlot")
    }
}

impl WakeSlot {
    /// From now on [`wake`](Self::wake) calls `wake`.
    pub fn set(&self, wake: SurfaceWake) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
    }

    /// Wakes the runtime, if it gave a wake.
    pub fn wake(&self) {
        let wake = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

/// What a surface can do, as it is now (spec §5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceCapabilities {
    pub backend: OverlayBackend,
    /// The settings say "Experimental on GNOME" (the X11 back end through XWayland).
    pub experimental: bool,
    /// Partial alpha is shown; when `false` the runtime draws the panel opaque.
    pub transparency: bool,
    /// Whether [`OverlaySurface::set_capturable`]`(false)` keeps the window out of captures.
    pub exclusion: CaptureExclusion,
}

/// A surface failed. None of these ends the client or the call: the runtime reports
/// `OverlayAvailability::Failed` and stops the overlay (spec §5.4). No message carries a
/// name, an avatar or a pixel.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OverlayError {
    /// The pixels do not match the size.
    #[error("overlay bitmap of {width}×{height} has {len} bytes")]
    InvalidBitmap { width: u32, height: u32, len: usize },
    /// The window is gone; make a new surface.
    #[error("the overlay surface was lost")]
    Lost,
    /// The display server or the OS refused.
    #[error("overlay back end: {0}")]
    Backend(String),
}

/// The overlay's window (spec §5.2). It takes no input and no focus, and offers no way to
/// receive any. Each back end owns its display connection and its thread-side state; none
/// shares winit's.
pub trait OverlaySurface: Send {
    /// Shows `bitmap` at `placement`, replacing what was shown. Maps the window if needed.
    ///
    /// # Errors
    ///
    /// The bitmap is malformed, the surface was lost, or the back end failed.
    fn present(
        &mut self,
        bitmap: &OverlayBitmap,
        placement: &Placement,
    ) -> Result<(), OverlayError>;

    /// Unmaps the window. Nothing of it is left on screen or in the compositor's stack.
    ///
    /// # Errors
    ///
    /// The back end failed.
    fn hide(&mut self) -> Result<(), OverlayError>;

    /// "Show in screen captures": `false` asks the OS to leave the window out, where it can.
    /// Returns whether it can.
    fn set_capturable(&mut self, capturable: bool) -> CaptureExclusion;

    /// What happened since the last call: scale, outputs, transparency lost or regained,
    /// the lock, the surface lost. Each event is returned once.
    fn events(&mut self) -> Vec<SurfaceEvent>;

    /// `wake` is called, from the back end's threads, whenever an event is queued that the
    /// runtime would otherwise only see when it next woke for another reason (#1062): the
    /// Wayland reader, the X11 lock watch, the Windows message thread. Events the surface
    /// queues while the runtime calls it (a `present`) need no wake, but may have one. The
    /// runtime blocks on one receiver, so nothing is polled.
    fn set_wake(&mut self, wake: SurfaceWake);

    /// What the surface can do now.
    fn capabilities(&self) -> SurfaceCapabilities;
}

/// What the client's command line says of the overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OverlayOptions {
    /// `--no-overlay`.
    pub no_overlay: bool,
}

/// The overlay's window on this desktop, or why there is none (spec §6.4).
///
/// The forbid switch is checked first, before anything else is read or connected. On a
/// Wayland desktop that could have a back end, the compositor is then asked whether it
/// announces `zwlr_layer_shell_v1` (one registry round trip; the connection is kept for the
/// surface). Creating a surface maps nothing: the window appears at the first
/// [`OverlaySurface::present`].
///
/// # Errors
///
/// The [`Unavailable`] reason [`choose`] gives; [`Unavailable::NoDisplay`] when the back end
/// cannot connect or fails while the surface is prepared.
pub fn system_overlay(options: &OverlayOptions) -> Result<Box<dyn OverlaySurface>, Unavailable> {
    if forbidden() {
        return Err(Unavailable::Forbidden);
    }
    let mut facts = DesktopFacts::from_env();
    facts.no_overlay = options.no_overlay;
    #[cfg(target_os = "linux")]
    let mut wayland = None;
    #[cfg(target_os = "linux")]
    if facts.wayland && matches!(choose(&facts), Choice::Backend { .. }) {
        match layer_shell::Connected::connect() {
            Ok(connected) => {
                facts.layer_shell = Some(connected.has_layer_shell());
                wayland = Some(connected);
            }
            Err(error) => {
                tracing::warn!(%error, "overlay: no connection to the Wayland compositor");
                facts.layer_shell = Some(false);
            }
        }
    }
    match choose(&facts) {
        Choice::Unavailable(reason) => Err(reason),
        #[cfg(all(unix, not(target_os = "macos")))]
        Choice::Backend {
            backend: OverlayBackend::X11,
            experimental,
        } => x11::system(experimental),
        #[cfg(target_os = "linux")]
        Choice::Backend {
            backend: OverlayBackend::LayerShell,
            ..
        } => {
            let connected = wayland.ok_or(Unavailable::NoDisplay)?;
            match layer_shell::LayerShellOverlay::from_connected(connected) {
                Ok(surface) => Ok(Box::new(surface)),
                Err(error) => {
                    tracing::warn!(%error, "overlay: the layer-shell surface could not be prepared");
                    Err(Unavailable::NoDisplay)
                }
            }
        }
        #[cfg(windows)]
        Choice::Backend {
            backend: OverlayBackend::Windows,
            ..
        } => windows::system(),
        // A back end this OS does not build.
        Choice::Backend { .. } => Err(Unavailable::NoDisplay),
    }
}
