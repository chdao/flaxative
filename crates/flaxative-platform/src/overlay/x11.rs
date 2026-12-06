//! The overlay on X11 (spec §6.2): an override-redirect window on a 32-bit ARGB visual, on a
//! connection of its own (`x11rb`, never winit's), its **input shape emptied through
//! XFixes** so every click and the pointer go to the window below, never focused (the window
//! manager never sees it), re-raised once a second while mapped.
//!
//! - **Picture.** Each frame is put (`PutImage`, in strips that fit a request) into a pixmap
//!   that becomes the window's background, then the window is cleared to it: the X server
//!   repaints it from there whenever it is uncovered, so nothing listens for `Expose` and
//!   nothing is redrawn between frames.
//! - **Transparency** needs a compositing manager (the `_NET_WM_CM_S<n>` selection has an
//!   owner). The selection is watched through XFixes; its owner leaving or coming is a
//!   [`SurfaceEvent::Transparency`], and the runtime draws the panel opaque meanwhile.
//! - **Output**: RandR monitors by name ([`X11Monitor`]); automatic is the primary, else the
//!   first, else the whole screen. A RandR change is a new [`SurfaceEvent::Outputs`].
//! - **Scale**: `Xft.dpi` / 96 from the root window's `RESOURCE_MANAGER`, read once at
//!   creation ([`scale_from_resources`]).
//! - **Lock screen**: logind's `LockedHint` ([`super::lock_linux`]) as
//!   [`SurfaceEvent::Locked`]; the runtime hides the overlay while locked.
//! - **Events**: a reader thread waits on the connection's events and queues them, then
//!   calls the runtime's wake ([`OverlaySurface::set_wake`], #1062), as the lock watch does;
//!   [`OverlaySurface::events`] handles what was queued. It is stopped by a `ClientMessage`
//!   the surface sends to an unmapped input-only window of its own.
//! - **Capture**: X11 cannot keep a window out of a screen capture
//!   ([`CaptureExclusion::NotSupported`]); the runtime hides the overlay while sharing a
//!   screen (spec §11).
//!
//! The window is created at the first frame, unmapped by [`OverlaySurface::hide`] and
//! destroyed when the surface is dropped. The only periodic work is the re-raise (one
//! `ConfigureWindow` a second while mapped, on a thread that otherwise waits): it draws
//! nothing. No input is grabbed, no input extension is used, and nothing touches another
//! client's window (spec §12.1).

use std::borrow::Cow;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use flaxative_core::overlay::{CaptureExclusion, OverlayBackend, OverlayOutput, Unavailable};
use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::errors::{ConnectionError, ReplyOrIdError};
use x11rb::protocol::Event;
use x11rb::protocol::randr::{ConnectionExt as _, NotifyMask};
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::shape::SK;
use x11rb::protocol::xfixes::{
    ConnectionExt as _, CreateRegionRequest, SelectionEventMask, SetWindowShapeRegionRequest,
};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ColormapAlloc, ConfigureWindowAux,
    ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, ImageFormat, PropMode, StackMode,
    VisualClass, Visualid, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::geometry::{self, Rect};
use super::lock_linux::{self, LockBus, LockWatch};
use super::{
    OverlayBitmap, OverlayError, OverlaySurface, Placement, SurfaceCapabilities, SurfaceEvent,
    SurfaceWake, WakeSlot, forbidden, note_display_connection, pixels,
};

/// The depth of the window's visual: 32 bits, the alpha a compositing manager honours.
pub const ARGB_DEPTH: u8 = 32;

/// How often the window is raised again while mapped: an override-redirect window stays
/// where it was stacked, and a window mapped or raised later (a game going fullscreen) would
/// cover it. A `ConfigureWindow`, not a redraw.
pub const RAISE_PERIOD: Duration = Duration::from_secs(1);

/// The bytes of a `PutImage` request before its data.
const PUT_IMAGE_HEADER: usize = 24;

/// The scale range `Xft.dpi` is brought into.
const MIN_SCALE: f32 = 1.0;
const MAX_SCALE: f32 = 4.0;

/// The window's name and class, for a window rule or `xprop`; never shown (the window is not
/// managed).
const WINDOW_NAME: &[u8] = b"Flaxative overlay";
const WINDOW_CLASS: &[u8] = b"flaxative-overlay\0Flaxative\0";

/// A RandR monitor, as the "Display" setting names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X11Monitor {
    /// RandR's name for it (`DP-1`, `HDMI-A-1`).
    pub name: String,
    pub primary: bool,
    /// Its rectangle on the screen, in X pixels.
    pub rect: Rect,
}

/// The monitors as the settings list them. On X11 the screen has one coordinate space, so the
/// rectangles are X pixels.
#[must_use]
pub fn outputs(monitors: &[X11Monitor]) -> Vec<OverlayOutput> {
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
pub fn monitor_for<'a>(monitors: &'a [X11Monitor], output: Option<&str>) -> Option<&'a X11Monitor> {
    output
        .and_then(|name| monitors.iter().find(|monitor| monitor.name == name))
        .or_else(|| monitors.iter().find(|monitor| monitor.primary))
        .or_else(|| monitors.first())
}

/// Where a `size` panel drawn at `scale` goes: in the placement's corner of its monitor (the
/// whole `screen` without RandR monitors), the margins turned into device pixels.
#[must_use]
pub fn origin_on(
    monitors: &[X11Monitor],
    screen: Rect,
    placement: &Placement,
    scale: f32,
    size: (u32, u32),
) -> (i32, i32) {
    let area = monitor_for(monitors, placement.output.as_deref()).map_or(screen, |m| m.rect);
    geometry::origin(
        placement.corner,
        (
            device_pixels(placement.margins().0, scale),
            device_pixels(placement.margins().1, scale),
        ),
        area,
        size,
    )
}

/// `logical × scale`, rounded; a scale that is not a positive number counts as 1.
fn device_pixels(logical: u32, scale: f32) -> u32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        f64::from(scale)
    } else {
        1.0
    };
    let device = (f64::from(logical) * scale)
        .round()
        .clamp(0.0, f64::from(u32::MAX));
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped into u32 just above"
    )]
    let device = device as u32;
    device
}

/// The scale `Xft.dpi` in the X resources (`RESOURCE_MANAGER`) gives: dpi / 96, brought into
/// 1–4; 1 when it is missing or not a positive number.
#[must_use]
pub fn scale_from_resources(resources: Option<&str>) -> f32 {
    let dpi = resources.and_then(|resources| {
        resources.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == "Xft.dpi").then(|| value.trim().parse::<f32>().ok())?
        })
    });
    match dpi {
        Some(dpi) if dpi.is_finite() && dpi > 0.0 => (dpi / 96.0).clamp(MIN_SCALE, MAX_SCALE),
        _ => 1.0,
    }
}

/// The window's attributes: override-redirect (never managed, so never decorated, focused or
/// listed), its own colormap and border pixel (its visual is not the root's), and no event
/// asked for: no input of any kind, and no `Expose` (the background pixmap repaints it).
#[must_use]
pub fn window_attributes(colormap: u32) -> CreateWindowAux {
    CreateWindowAux::new()
        .override_redirect(1)
        .colormap(colormap)
        .border_pixel(0)
        .background_pixel(0)
        .event_mask(EventMask::NO_EVENT)
}

/// The region the input shape is set from: no rectangle at all.
#[must_use]
pub fn empty_input_region(region: u32) -> CreateRegionRequest<'static> {
    CreateRegionRequest {
        region,
        rectangles: Cow::Borrowed(&[]),
    }
}

/// The window's **input** shape set from `region` (the empty one): the X server then finds
/// the window under the pointer below it, so clicks, motion and scrolling go there.
#[must_use]
pub fn input_shape_request(window: Window, region: u32) -> SetWindowShapeRegionRequest {
    SetWindowShapeRegionRequest {
        dest: window,
        dest_kind: SK::INPUT,
        x_offset: 0,
        y_offset: 0,
        region,
    }
}

/// How many rows of a `width`-pixel image one `PutImage` may carry when a request may be
/// `max_request_bytes` long: at least one, at most what a request's 16-bit height holds.
#[must_use]
pub fn put_image_rows(max_request_bytes: usize, width: u32) -> u16 {
    let row = usize::try_from(width)
        .unwrap_or(usize::MAX)
        .saturating_mul(4);
    if row == 0 {
        return 1;
    }
    let rows = max_request_bytes.saturating_sub(PUT_IMAGE_HEADER) / row;
    u16::try_from(rows).unwrap_or(u16::MAX).max(1)
}

/// How an [`X11Overlay`] connects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct X11Options {
    /// The X display (`":0"`); `None` is `DISPLAY`.
    pub display: Option<String>,
    /// The settings say "Experimental" (through XWayland on a Wayland desktop).
    pub experimental: bool,
    /// Where logind's lock state comes from; `None` watches nothing.
    pub lock: Option<LockBus>,
}

/// The window's visual.
#[derive(Clone, Copy, Debug)]
struct Visual {
    id: Visualid,
    depth: u8,
    /// 32-bit TrueColor: alpha shows with a compositing manager. Without one (an X server
    /// offering none) the root visual is used and the panel is always opaque.
    argb: bool,
}

/// The window, once the first frame made it.
#[derive(Debug)]
struct OverlayWindow {
    id: Window,
    colormap: u32,
    gc: u32,
    /// The background pixmap and its size.
    pixmap: Option<(u32, u16, u16)>,
    /// Position and size, as last configured.
    geometry: Option<(i32, i32, u16, u16)>,
    mapped: bool,
}

/// What the re-raise thread and the surface share.
#[derive(Debug, Default)]
struct RaiseState {
    /// The window while it is mapped.
    window: Option<Window>,
    stop: bool,
}

/// The re-raise thread.
struct Raiser {
    shared: Arc<(Mutex<RaiseState>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

fn lock_state(state: &Mutex<RaiseState>) -> MutexGuard<'_, RaiseState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Raiser {
    fn start(conn: Arc<RustConnection>) -> std::io::Result<Self> {
        let shared = Arc::new((Mutex::new(RaiseState::default()), Condvar::new()));
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("flaxative-overlay-raise".to_owned())
            .spawn(move || raise_while_mapped(&conn, &thread_shared))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// The window is mapped (`Some`) or not (`None`).
    fn set(&self, window: Option<Window>) {
        let (state, changed) = &*self.shared;
        let mut state = lock_state(state);
        if state.window != window {
            state.window = window;
            changed.notify_all();
        }
    }
}

impl Drop for Raiser {
    fn drop(&mut self) {
        let (state, changed) = &*self.shared;
        lock_state(state).stop = true;
        changed.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Raises the window every [`RAISE_PERIOD`] while it is mapped; waits without a timeout
/// while it is not. Errors are left to the surface's next [`OverlaySurface::events`].
fn raise_while_mapped(conn: &RustConnection, shared: &(Mutex<RaiseState>, Condvar)) {
    let (state, changed) = shared;
    let mut guard = lock_state(state);
    loop {
        if guard.stop {
            return;
        }
        let Some(window) = guard.window else {
            guard = changed.wait(guard).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let (next, waited) = changed
            .wait_timeout(guard, RAISE_PERIOD)
            .unwrap_or_else(PoisonError::into_inner);
        guard = next;
        if waited.timed_out() && !guard.stop && guard.window == Some(window) {
            let raised = conn
                .configure_window(
                    window,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                )
                .map(drop)
                .and_then(|()| conn.flush());
            if raised.is_err() {
                // The connection is gone: the surface reports `Lost`.
                return;
            }
        }
    }
}

/// What the event reader queued.
#[derive(Debug, Default)]
struct ReadState {
    events: Vec<Event>,
    /// The connection broke.
    failed: bool,
}

/// The event reader thread (#1062).
struct EventReader {
    conn: Arc<RustConnection>,
    /// Unmapped and input-only: where the stop message goes (an event sent with no mask goes
    /// to the window's creator, this connection).
    stop_window: Window,
    shared: Arc<Mutex<ReadState>>,
    thread: Option<JoinHandle<()>>,
}

fn read_state(state: &Mutex<ReadState>) -> MutexGuard<'_, ReadState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl EventReader {
    fn start(
        conn: Arc<RustConnection>,
        root: Window,
        wake: WakeSlot,
    ) -> Result<Self, OverlayError> {
        let stop_window = conn.generate_id().map_err(x_error)?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            stop_window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )
        .map_err(x_error)?;
        conn.flush().map_err(x_error)?;
        let shared = Arc::new(Mutex::new(ReadState::default()));
        let thread = {
            let conn = Arc::clone(&conn);
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("flaxative-overlay-x11".to_owned())
                .spawn(move || read_events(&conn, stop_window, &shared, &wake))
                .map_err(backend)?
        };
        Ok(Self {
            conn,
            stop_window,
            shared,
            thread: Some(thread),
        })
    }

    /// What was queued since the last call, and whether the connection broke.
    fn take(&self) -> (Vec<Event>, bool) {
        let mut state = read_state(&self.shared);
        (std::mem::take(&mut state.events), state.failed)
    }
}

impl Drop for EventReader {
    fn drop(&mut self) {
        let stop = ClientMessageEvent::new(32, self.stop_window, AtomEnum::NONE, [0_u32; 5]);
        // A broken connection has ended the thread already.
        let _ = self
            .conn
            .send_event(false, self.stop_window, EventMask::NO_EVENT, stop)
            .map(drop)
            .and_then(|()| self.conn.flush());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = self.conn.destroy_window(self.stop_window);
        let _ = self.conn.flush();
    }
}

/// Queues the connection's events and wakes the runtime for each, until the stop message
/// comes or the connection breaks.
fn read_events(
    conn: &RustConnection,
    stop_window: Window,
    shared: &Mutex<ReadState>,
    wake: &WakeSlot,
) {
    loop {
        match conn.wait_for_event() {
            Ok(Event::ClientMessage(message)) if message.window == stop_window => return,
            Ok(event) => read_state(shared).events.push(event),
            Err(error) => {
                tracing::info!(%error, "overlay: the X11 connection was lost");
                read_state(shared).failed = true;
                wake.wake();
                return;
            }
        }
        wake.wake();
    }
}

/// The overlay's X11 window (spec §6.2). See the module's documentation.
pub struct X11Overlay {
    conn: Arc<RustConnection>,
    root: Window,
    screen: Rect,
    visual: Visual,
    cm_atom: u32,
    compositor: bool,
    experimental: bool,
    scale: f32,
    monitors: Vec<X11Monitor>,
    randr: bool,
    window: Option<OverlayWindow>,
    raiser: Option<Raiser>,
    pending: Vec<SurfaceEvent>,
    lock: Option<LockWatch>,
    /// The runtime's wake, for the event reader and the lock watch.
    wake: WakeSlot,
    reader: Option<EventReader>,
    lost: bool,
    /// `_NET_ACTIVE_WINDOW` and `_NET_WM_PID`, when the server has them (a window manager
    /// that follows EWMH): the window in front and its process (#1553).
    front_atoms: Option<(u32, u32)>,
    /// X-Resource 1.2: a window's process from the server's own word (`LocalClientPID`).
    xres: bool,
    /// The process of the window in front, as last reported.
    front: Option<u32>,
}

impl std::fmt::Debug for X11Overlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("X11Overlay")
            .field("window", &self.window.as_ref().map(|window| window.id))
            .field("compositor", &self.compositor)
            .field("scale", &self.scale)
            .finish_non_exhaustive()
    }
}

fn backend(error: impl std::fmt::Display) -> OverlayError {
    OverlayError::Backend(error.to_string())
}

/// A connection error is the surface lost; anything else the back end failing.
fn x_error(error: impl Into<ReplyOrIdError>) -> OverlayError {
    match error.into() {
        ReplyOrIdError::ConnectionError(ConnectionError::IoError(_)) => OverlayError::Lost,
        other => backend(other),
    }
}

impl X11Overlay {
    /// Connects to the X server: finds the visual, the compositing manager, the monitors and
    /// the scale. Maps nothing: the window is made at the first frame.
    ///
    /// # Errors
    ///
    /// `FLUXER_OVERLAY_FORBID` is set (nothing is connected), there is no X server, or it
    /// lacks XFixes 2 (without it the window could not be made click-through).
    pub fn connect(options: &X11Options) -> Result<Self, OverlayError> {
        if forbidden() {
            return Err(backend("FLUXER_OVERLAY_FORBID is set"));
        }
        note_display_connection();
        let (conn, screen_number) = x11rb::connect(options.display.as_deref()).map_err(backend)?;
        let screen = conn
            .setup()
            .roots
            .get(screen_number)
            .cloned()
            .ok_or_else(|| backend("the X server has no such screen"))?;
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|depth| depth.depth == ARGB_DEPTH)
            .flat_map(|depth| depth.visuals.iter())
            .find(|visual| visual.class == VisualClass::TRUE_COLOR)
            .map_or(
                Visual {
                    id: screen.root_visual,
                    depth: screen.root_depth,
                    argb: false,
                },
                |visual| Visual {
                    id: visual.visual_id,
                    depth: ARGB_DEPTH,
                    argb: true,
                },
            );
        let root = screen.root;

        // XFixes 2 sets an input shape from a region.
        let xfixes = conn
            .xfixes_query_version(5, 0)
            .map_err(x_error)?
            .reply()
            .map_err(|error| backend(format!("no XFixes: {error}")))?;
        if xfixes.major_version < 2 {
            return Err(backend("XFixes 2 or later is needed"));
        }
        let cm_atom = conn
            .intern_atom(false, format!("_NET_WM_CM_S{screen_number}").as_bytes())
            .map_err(x_error)?
            .reply()
            .map_err(x_error)?
            .atom;
        conn.xfixes_select_selection_input(
            root,
            cm_atom,
            SelectionEventMask::SET_SELECTION_OWNER
                | SelectionEventMask::SELECTION_WINDOW_DESTROY
                | SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )
        .map_err(x_error)?;
        let compositor = conn
            .get_selection_owner(cm_atom)
            .map_err(x_error)?
            .reply()
            .map_err(x_error)?
            .owner
            != x11rb::NONE;

        // RandR 1.5 monitors, and their changes.
        let randr = conn
            .randr_query_version(1, 5)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|version| (version.major_version, version.minor_version) >= (1, 5));
        if randr {
            conn.randr_select_input(
                root,
                NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE,
            )
            .map_err(x_error)?;
        }
        // The window in front (#1553): `_NET_ACTIVE_WINDOW` on the root, whose changes come
        // as property events; its process from X-Resource, else `_NET_WM_PID`.
        let atom = |name: &[u8]| {
            conn.intern_atom(true, name)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .map(|reply| reply.atom)
                .filter(|atom| *atom != x11rb::NONE)
        };
        let front_atoms = atom(b"_NET_ACTIVE_WINDOW").zip(atom(b"_NET_WM_PID"));
        if front_atoms.is_some() {
            conn.change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .map_err(x_error)?;
        }
        let xres = conn
            .res_query_version(1, 2)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|v| (v.server_major, v.server_minor) >= (1, 2));
        let scale = scale_from_resources(resources(&conn, root).as_deref());
        let conn = Arc::new(conn);
        let wake = WakeSlot::default();
        let reader = EventReader::start(Arc::clone(&conn), root, wake.clone())?;
        let mut overlay = Self {
            conn,
            root,
            screen: Rect {
                x: 0,
                y: 0,
                width: u32::from(screen.width_in_pixels),
                height: u32::from(screen.height_in_pixels),
            },
            visual,
            cm_atom,
            compositor,
            experimental: options.experimental,
            scale,
            monitors: Vec::new(),
            randr,
            window: None,
            raiser: None,
            pending: Vec::new(),
            lock: None,
            wake,
            reader: Some(reader),
            lost: false,
            front_atoms,
            xres,
            front: None,
        };
        overlay.monitors = overlay.read_monitors();
        overlay.pending = vec![
            SurfaceEvent::Scale(scale),
            SurfaceEvent::Outputs(outputs(&overlay.monitors)),
        ];
        let mut pending = std::mem::take(&mut overlay.pending);
        overlay.refresh_front(&mut pending);
        overlay.pending = pending;
        overlay.lock = options.lock.clone().and_then(|bus| {
            lock_linux::watch_waking(bus, overlay.wake.clone())
                .map_err(|error| tracing::info!(%error, "overlay: lock watch not started"))
                .ok()
        });
        tracing::info!(
            transparency = overlay.transparency(),
            scale,
            monitors = overlay.monitors.len(),
            "overlay: X11 surface ready"
        );
        Ok(overlay)
    }

    /// The window, once a frame made it (for the tests and the probe).
    #[must_use]
    pub fn window(&self) -> Option<Window> {
        self.window.as_ref().map(|window| window.id)
    }

    fn transparency(&self) -> bool {
        self.visual.argb && self.compositor
    }

    /// The RandR 1.5 active monitors with their names; empty without RandR 1.5.
    fn read_monitors(&self) -> Vec<X11Monitor> {
        if !self.randr {
            return Vec::new();
        }
        let Some(reply) = self
            .conn
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return Vec::new();
        };
        reply
            .monitors
            .iter()
            .map(|monitor| X11Monitor {
                name: self
                    .conn
                    .get_atom_name(monitor.name)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                    .map(|name| String::from_utf8_lossy(&name.name).into_owned())
                    .unwrap_or_default(),
                primary: monitor.primary,
                rect: Rect {
                    x: i32::from(monitor.x),
                    y: i32::from(monitor.y),
                    width: u32::from(monitor.width),
                    height: u32::from(monitor.height),
                },
            })
            .collect()
    }

    /// Makes the window: override-redirect, the empty input shape, not mapped yet.
    fn create_window(
        &self,
        x: i32,
        y: i32,
        width: u16,
        height: u16,
    ) -> Result<OverlayWindow, OverlayError> {
        let conn = &*self.conn;
        let colormap = conn.generate_id().map_err(x_error)?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, self.root, self.visual.id)
            .map_err(x_error)?;
        let id = conn.generate_id().map_err(x_error)?;
        conn.create_window(
            self.visual.depth,
            id,
            self.root,
            clamp_i16(x),
            clamp_i16(y),
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual.id,
            &window_attributes(colormap),
        )
        .map_err(x_error)?;
        conn.change_property8(
            PropMode::REPLACE,
            id,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            WINDOW_NAME,
        )
        .map_err(x_error)?;
        conn.change_property8(
            PropMode::REPLACE,
            id,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            WINDOW_CLASS,
        )
        .map_err(x_error)?;
        // Click-through: the input shape set from a region with no rectangle.
        let region = conn.generate_id().map_err(x_error)?;
        let create = empty_input_region(region);
        conn.xfixes_create_region(create.region, &create.rectangles)
            .map_err(x_error)?;
        let shape = input_shape_request(id, region);
        conn.xfixes_set_window_shape_region(
            shape.dest,
            shape.dest_kind,
            shape.x_offset,
            shape.y_offset,
            shape.region,
        )
        .map_err(x_error)?;
        conn.xfixes_destroy_region(region).map_err(x_error)?;
        let gc = conn.generate_id().map_err(x_error)?;
        conn.create_gc(gc, id, &CreateGCAux::new())
            .map_err(x_error)?;
        Ok(OverlayWindow {
            id,
            colormap,
            gc,
            pixmap: None,
            geometry: None,
            mapped: false,
        })
    }

    /// Puts the frame on the window and maps it.
    fn show(
        &mut self,
        bitmap: &OverlayBitmap,
        width: u16,
        height: u16,
        origin: (i32, i32),
    ) -> Result<(), OverlayError> {
        if self.window.is_none() {
            let window = self.create_window(origin.0, origin.1, width, height)?;
            self.window = Some(window);
        }
        if self.raiser.is_none() {
            self.raiser = Some(Raiser::start(Arc::clone(&self.conn)).map_err(backend)?);
        }
        let conn = &*self.conn;
        let depth = self.visual.depth;
        let Some(window) = self.window.as_mut() else {
            return Err(OverlayError::Lost);
        };

        // The background pixmap, made again when the size changes.
        let pixmap = match window.pixmap {
            Some((pixmap, w, h)) if (w, h) == (width, height) => pixmap,
            old => {
                let pixmap = conn.generate_id().map_err(x_error)?;
                conn.create_pixmap(depth, pixmap, window.id, width, height)
                    .map_err(x_error)?;
                if let Some((old, _, _)) = old {
                    conn.free_pixmap(old).map_err(x_error)?;
                }
                window.pixmap = Some((pixmap, width, height));
                pixmap
            }
        };
        let data = pixels::to_premultiplied_bgra(&bitmap.pixels);
        let rows = put_image_rows(conn.maximum_request_bytes(), bitmap.width);
        let row_bytes = usize::from(width) * 4;
        let mut top = 0u16;
        for strip in data.chunks(row_bytes * usize::from(rows)) {
            let strip_rows = u16::try_from(strip.len() / row_bytes).unwrap_or(rows);
            conn.put_image(
                ImageFormat::Z_PIXMAP,
                pixmap,
                window.gc,
                width,
                strip_rows,
                0,
                clamp_i16(i32::from(top)),
                0,
                depth,
                strip,
            )
            .map_err(x_error)?;
            top = top.saturating_add(strip_rows);
        }
        conn.change_window_attributes(
            window.id,
            &ChangeWindowAttributesAux::new().background_pixmap(pixmap),
        )
        .map_err(x_error)?;
        let geometry = (origin.0, origin.1, width, height);
        let mut configure = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        if window.geometry != Some(geometry) {
            configure = configure
                .x(origin.0)
                .y(origin.1)
                .width(u32::from(width))
                .height(u32::from(height));
            window.geometry = Some(geometry);
        }
        conn.configure_window(window.id, &configure)
            .map_err(x_error)?;
        // Repaint from the new background (no Expose: nobody listens for it).
        conn.clear_area(false, window.id, 0, 0, 0, 0)
            .map_err(x_error)?;
        if !window.mapped {
            conn.map_window(window.id).map_err(x_error)?;
            window.mapped = true;
        }
        conn.flush().map_err(x_error)?;
        let id = window.id;
        if let Some(raiser) = &self.raiser {
            raiser.set(Some(id));
        }
        Ok(())
    }

    fn mark_lost(&mut self, error: OverlayError) -> OverlayError {
        if error == OverlayError::Lost && !self.lost {
            self.lost = true;
            self.pending.push(SurfaceEvent::Lost);
        }
        error
    }

    fn on_event(&mut self, event: Event, events: &mut Vec<SurfaceEvent>) {
        match event {
            Event::XfixesSelectionNotify(notify) if notify.selection == self.cm_atom => {
                let compositor = notify.owner != x11rb::NONE;
                if compositor != self.compositor {
                    let before = self.transparency();
                    self.compositor = compositor;
                    tracing::info!(compositor, "overlay: the X11 compositing manager changed");
                    if self.transparency() != before {
                        events.push(SurfaceEvent::Transparency(self.transparency()));
                    }
                }
            }
            Event::RandrScreenChangeNotify(change) => {
                self.screen.width = u32::from(change.width);
                self.screen.height = u32::from(change.height);
                self.refresh_monitors(events);
            }
            Event::RandrNotify(_) => self.refresh_monitors(events),
            Event::PropertyNotify(notify)
                if notify.window == self.root
                    && self
                        .front_atoms
                        .is_some_and(|(active, _)| active == notify.atom) =>
            {
                self.refresh_front(events);
            }
            Event::Error(error) => {
                tracing::debug!(kind = ?error.error_kind, "overlay: X11 request failed");
            }
            _ => {}
        }
    }

    /// Reads the window in front and its process again, and reports a change (#1553).
    fn refresh_front(&mut self, events: &mut Vec<SurfaceEvent>) {
        let front = self.read_front();
        if front != self.front {
            self.front = front;
            events.push(SurfaceEvent::FrontWindow(front));
        }
    }

    /// The process of `_NET_ACTIVE_WINDOW`: X-Resource's `LocalClientPID` (the server's
    /// word, right across process namespaces), else the window's `_NET_WM_PID`; `None`
    /// without a window manager that says, or for the overlay's own window.
    fn read_front(&self) -> Option<u32> {
        let (active, pid_atom) = self.front_atoms?;
        let conn = &*self.conn;
        let window = conn
            .get_property(false, self.root, active, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
            .filter(|window| *window != x11rb::NONE)?;
        let from_server = self
            .xres
            .then(|| {
                conn.res_query_client_ids(&[ClientIdSpec {
                    client: window,
                    mask: ClientIdMask::LOCAL_CLIENT_PID,
                }])
                .ok()?
                .reply()
                .ok()?
                .ids
                .into_iter()
                .find(|id| id.spec.mask == ClientIdMask::LOCAL_CLIENT_PID)
                .and_then(|id| id.value.first().copied())
            })
            .flatten();
        from_server
            .or_else(|| {
                conn.get_property(false, window, pid_atom, AtomEnum::CARDINAL, 0, 1)
                    .ok()?
                    .reply()
                    .ok()?
                    .value32()?
                    .next()
            })
            .filter(|pid| *pid != 0)
    }

    fn refresh_monitors(&mut self, events: &mut Vec<SurfaceEvent>) {
        let monitors = self.read_monitors();
        if monitors != self.monitors {
            self.monitors = monitors;
            events.push(SurfaceEvent::Outputs(outputs(&self.monitors)));
        }
    }
}

/// The root window's X resources (`RESOURCE_MANAGER`), where `Xft.dpi` is.
fn resources(conn: &RustConnection, root: Window) -> Option<String> {
    let reply = conn
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            1 << 16,
        )
        .ok()?
        .reply()
        .ok()?;
    Some(String::from_utf8_lossy(&reply.value).into_owned())
}

fn clamp_i16(value: i32) -> i16 {
    i16::try_from(value).unwrap_or(if value < 0 { i16::MIN } else { i16::MAX })
}

impl OverlaySurface for X11Overlay {
    fn present(
        &mut self,
        bitmap: &OverlayBitmap,
        placement: &Placement,
    ) -> Result<(), OverlayError> {
        bitmap.check()?;
        if self.lost {
            return Err(OverlayError::Lost);
        }
        let (Ok(width), Ok(height)) = (u16::try_from(bitmap.width), u16::try_from(bitmap.height))
        else {
            return Err(OverlayError::InvalidBitmap {
                width: bitmap.width,
                height: bitmap.height,
                len: bitmap.pixels.len(),
            });
        };
        if width == 0 || height == 0 {
            // Nothing to show.
            return self.hide();
        }
        let origin = origin_on(
            &self.monitors,
            self.screen,
            placement,
            bitmap.scale,
            (bitmap.width, bitmap.height),
        );
        self.show(bitmap, width, height, origin)
            .map_err(|error| self.mark_lost(error))
    }

    fn hide(&mut self) -> Result<(), OverlayError> {
        if let Some(raiser) = &self.raiser {
            raiser.set(None);
        }
        let Some(window) = self.window.as_mut() else {
            return Ok(());
        };
        if !window.mapped {
            return Ok(());
        }
        window.mapped = false;
        let conn = &*self.conn;
        let id = window.id;
        let result = conn
            .unmap_window(id)
            .map(drop)
            .and_then(|()| conn.flush())
            .map_err(x_error);
        result.map_err(|error| self.mark_lost(error))
    }

    fn set_capturable(&mut self, _capturable: bool) -> CaptureExclusion {
        // No X11 request keeps a window out of a screen capture (spec §11).
        CaptureExclusion::NotSupported
    }

    fn events(&mut self) -> Vec<SurfaceEvent> {
        let mut events = std::mem::take(&mut self.pending);
        let (queued, failed) = self
            .reader
            .as_ref()
            .map_or((Vec::new(), false), EventReader::take);
        if !self.lost {
            for event in queued {
                self.on_event(event, &mut events);
            }
            if failed {
                self.lost = true;
                events.push(SurfaceEvent::Lost);
            }
        }
        if let Some(lock) = &self.lock {
            events.extend(lock.events());
        }
        events
    }

    fn set_wake(&mut self, wake: SurfaceWake) {
        self.wake.set(wake);
    }

    fn capabilities(&self) -> SurfaceCapabilities {
        SurfaceCapabilities {
            backend: OverlayBackend::X11,
            experimental: self.experimental,
            transparency: self.transparency(),
            exclusion: CaptureExclusion::NotSupported,
        }
    }
}

impl Drop for X11Overlay {
    fn drop(&mut self) {
        // The re-raise and the reader stop before the window goes.
        self.raiser.take();
        self.reader.take();
        if let Some(window) = self.window.take() {
            let conn = &*self.conn;
            // Best effort: a lost connection has taken everything with it already.
            let _ = conn.destroy_window(window.id);
            if let Some((pixmap, _, _)) = window.pixmap {
                let _ = conn.free_pixmap(pixmap);
            }
            let _ = conn.free_gc(window.gc);
            let _ = conn.free_colormap(window.colormap);
            let _ = conn.flush();
        }
    }
}

/// The X11 surface [`super::system_overlay`] hands out: `DISPLAY`, the system bus's logind.
pub(super) fn system(experimental: bool) -> Result<Box<dyn OverlaySurface>, Unavailable> {
    match X11Overlay::connect(&X11Options {
        display: None,
        experimental,
        lock: Some(LockBus::System),
    }) {
        Ok(overlay) => Ok(Box::new(overlay)),
        Err(error) => {
            tracing::warn!(%error, "overlay: no X11 surface");
            Err(Unavailable::NoDisplay)
        }
    }
}
