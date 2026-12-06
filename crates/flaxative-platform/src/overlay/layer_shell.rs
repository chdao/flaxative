//! The overlay on Wayland (Overlay spec §6.1): a `zwlr_layer_shell_v1` surface on the
//! **overlay** layer, anchored to its corner with the margin, exclusive zone −1, keyboard
//! interactivity none and an **empty input region** (click-through: observed on sway by
//! spike 2, spikes §2 Q1), showing one `wl_shm` ARGB8888 buffer per frame.
//!
//! The pure half (this file's top level) is compiled and tested on every OS: the anchor and
//! margin per corner ([`anchor_and_margin`]), the buffer's size ([`buffer_layout`]), the
//! surface's set-up as data ([`setup_requests`], which the back end executes request by
//! request, so the test of the list is a test of what is sent), the output choice
//! ([`output_for`]) and the scale ([`surface_scale`], [`surface_scale_120`], [`layout_for`]).
//!
//! **Fractional scale (#1061).** Where the compositor offers `wp_fractional_scale_v1` and
//! `wp_viewporter`, the panel is drawn at the scale the compositor prefers for the surface
//! (in 120ths: 150 % is 180), handed over as a buffer of scale 1 and given its logical size
//! with `wp_viewport.set_destination`: on a 125 % or 150 % desktop the compositor shows the
//! pixels as drawn instead of scaling down a bitmap drawn for the next integer. Without
//! them, the integer buffer scale as before.
//!
//! The back end itself ([`LayerShellOverlay`], Linux) owns its own `wl_display` connection
//! and one thread that reads it; it never shares winit's connection or event loop. It commits
//! only for a new frame or a configure, requests no frame callbacks and runs no timer: between
//! changes its thread is blocked on the socket.

use flaxative_core::overlay::OverlayCorner;

use super::Placement;

/// The layer surface's namespace (`zwlr_layer_shell_v1.get_layer_surface`), which the
/// compositor may use in its rules.
pub const NAMESPACE: &str = "flaxative-overlay";

/// The edges a layer surface is anchored to (`zwlr_layer_surface_v1.anchor`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one bit each, as the protocol's bitfield"
)]
pub struct Anchor {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl Anchor {
    /// The protocol's bitfield: top 1, bottom 2, left 4, right 8.
    #[must_use]
    pub fn bits(self) -> u32 {
        u32::from(self.top)
            | u32::from(self.bottom) << 1
            | u32::from(self.left) << 2
            | u32::from(self.right) << 3
    }
}

/// The distance to each anchored edge, in surface-local (logical) pixels
/// (`zwlr_layer_surface_v1.set_margin`, in the protocol's order).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Margins {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

/// The layer (`zwlr_layer_shell_v1.layer`): only the overlay layer, above fullscreen
/// windows, is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Layer {
    Overlay = 3,
}

/// The keyboard interactivity (`zwlr_layer_surface_v1.keyboard_interactivity`): only none,
/// the surface never takes the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum KeyboardInteractivity {
    None = 0,
}

/// The input region (`wl_surface.set_input_region`): only empty, the surface never takes
/// pointer or touch input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputRegion {
    Empty,
}

/// One request of the surface's set-up, in the order [`setup_requests`] gives and the back
/// end sends them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SetupRequest {
    /// `zwlr_layer_shell_v1.get_layer_surface` on the named output (`None`: the
    /// compositor's choice).
    GetLayerSurface {
        layer: Layer,
        namespace: &'static str,
        output: Option<String>,
    },
    SetAnchor(Anchor),
    SetMargin(Margins),
    /// The surface's logical size.
    SetSize(u32, u32),
    /// −1: neither moved by other surfaces' exclusive zones nor reserving one.
    SetExclusiveZone(i32),
    SetKeyboardInteractivity(KeyboardInteractivity),
    SetInputRegion(InputRegion),
    /// `wl_surface.commit` without a buffer: asks the compositor for a configure.
    Commit,
}

/// The anchor and margins of a panel in `corner`, `margins` (horizontal, vertical) logical
/// pixels from the edges (a margin beyond the protocol's `int` is held at its largest value).
#[must_use]
pub fn anchor_and_margin(corner: OverlayCorner, margins: (u32, u32)) -> (Anchor, Margins) {
    let horizontal = i32::try_from(margins.0).unwrap_or(i32::MAX);
    let vertical = i32::try_from(margins.1).unwrap_or(i32::MAX);
    let top = matches!(corner, OverlayCorner::TopLeft | OverlayCorner::TopRight);
    let left = matches!(corner, OverlayCorner::TopLeft | OverlayCorner::BottomLeft);
    let anchor = Anchor {
        top,
        bottom: !top,
        left,
        right: !left,
    };
    let edge = |anchored: bool, margin: i32| if anchored { margin } else { 0 };
    let margins = Margins {
        top: edge(top, vertical),
        right: edge(!left, horizontal),
        bottom: edge(!top, vertical),
        left: edge(left, horizontal),
    };
    (anchor, margins)
}

/// The unit of `wp_fractional_scale_v1.preferred_scale`: a scale in 120ths.
pub const SCALE_DENOMINATOR: u32 = 120;

/// The shared-memory buffer for a bitmap at an integer buffer scale, or at any scale through
/// a viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferLayout {
    /// The buffer's size in pixels: the bitmap's, padded with transparent pixels on the
    /// right and bottom to a multiple of the scale (a `wl_surface` refuses a buffer whose
    /// size is not one).
    pub width: i32,
    pub height: i32,
    /// Bytes per row: `width × 4`.
    pub stride: i32,
    /// The pool's size: `stride × height`.
    pub pool_size: i32,
    /// The surface's logical size: the buffer's over the scale.
    pub logical_width: u32,
    pub logical_height: u32,
    /// The buffer scale (`wl_surface.set_buffer_scale`), at least 1; 1 with a viewport.
    pub scale: i32,
    /// The logical size is a `wp_viewport` destination, not the buffer's size over the
    /// scale (fractional scale, #1061).
    pub viewport: bool,
}

/// The buffer for a `width × height` bitmap at buffer `scale`, or `None` when there is
/// nothing to show or its size does not fit the protocol's `int`.
#[must_use]
pub fn buffer_layout(width: u32, height: u32, scale: i32) -> Option<BufferLayout> {
    if width == 0 || height == 0 {
        return None;
    }
    let scale = scale.max(1);
    let padded = |length: u32| -> Option<i32> {
        let length = i32::try_from(length).ok()?;
        length.checked_add(scale - 1).map(|n| n / scale * scale)
    };
    let (width, height) = (padded(width)?, padded(height)?);
    let stride = width.checked_mul(4)?;
    let pool_size = stride.checked_mul(height)?;
    Some(BufferLayout {
        width,
        height,
        stride,
        pool_size,
        logical_width: u32::try_from(width / scale).ok()?,
        logical_height: u32::try_from(height / scale).ok()?,
        scale,
        viewport: false,
    })
}

/// The buffer for a `width × height` bitmap drawn at `scale_120` (in 120ths) and shown
/// through a viewport: the buffer is the bitmap, unpadded, at buffer scale 1, and the
/// logical size is its size over the scale, rounded to the nearest pixel and at least 1
/// (`wp_fractional_scale_v1`: "the size of the buffer should be rounded" from the logical
/// size, so the rounding back gives the size it was drawn for). `None` as [`buffer_layout`].
#[must_use]
pub fn viewport_layout(width: u32, height: u32, scale_120: u32) -> Option<BufferLayout> {
    let mut layout = buffer_layout(width, height, 1)?;
    let scale = u64::from(scale_120.max(1));
    let logical = |length: i32| -> Option<u32> {
        let length = u64::try_from(length).ok()?;
        let rounded = (length * u64::from(SCALE_DENOMINATOR) + scale / 2) / scale;
        u32::try_from(rounded.max(1)).ok()
    };
    layout.logical_width = logical(layout.width)?;
    layout.logical_height = logical(layout.height)?;
    layout.viewport = true;
    Some(layout)
}

/// The buffer for a bitmap drawn at `scale_120`: through a viewport when the compositor
/// offers one ([`viewport_layout`]), else at the integer buffer scale ([`buffer_layout`];
/// the scale is then a whole number of 120ths, see [`surface_scale_120`]).
#[must_use]
pub fn layout_for(width: u32, height: u32, scale_120: u32, viewport: bool) -> Option<BufferLayout> {
    if viewport {
        viewport_layout(width, height, scale_120)
    } else {
        let scale = scale_120.div_ceil(SCALE_DENOMINATOR).max(1);
        buffer_layout(width, height, i32::try_from(scale).unwrap_or(i32::MAX))
    }
}

/// The surface's set-up for `placement`, on `output` (the name of a known output, or `None`
/// for automatic: see [`output_for`]), at `logical_size`.
#[must_use]
pub fn setup_requests(
    placement: &Placement,
    output: Option<&str>,
    logical_size: (u32, u32),
) -> Vec<SetupRequest> {
    let (anchor, margins) = anchor_and_margin(placement.corner, placement.margins());
    vec![
        SetupRequest::GetLayerSurface {
            layer: Layer::Overlay,
            namespace: NAMESPACE,
            output: output.map(str::to_owned),
        },
        SetupRequest::SetAnchor(anchor),
        SetupRequest::SetMargin(margins),
        SetupRequest::SetSize(logical_size.0, logical_size.1),
        SetupRequest::SetExclusiveZone(-1),
        SetupRequest::SetKeyboardInteractivity(KeyboardInteractivity::None),
        SetupRequest::SetInputRegion(InputRegion::Empty),
        SetupRequest::Commit,
    ]
}

/// `placement` with its offset cut so that a panel of logical `size` stays on an output of
/// logical size `output` (#1059): the compositor places a layer surface where its margins
/// say, on the output or not. The margin itself is kept. `None` (no output known yet): as
/// it is.
#[must_use]
pub fn fit_offset(
    placement: &Placement,
    size: (u32, u32),
    output: Option<(u32, u32)>,
) -> Placement {
    let Some((width, height)) = output else {
        return placement.clone();
    };
    let room = |length: u32, panel: u32| {
        length
            .saturating_sub(panel)
            .saturating_sub(placement.margin)
    };
    Placement {
        offset: (
            placement.offset.0.min(room(width, size.0)),
            placement.offset.1.min(room(height, size.1)),
        ),
        ..placement.clone()
    }
}

/// Which of the `known` outputs (by `wl_output.name`, in order) the panel goes on: the
/// `wanted` one when it is known, else `None`, which is automatic (the compositor chooses;
/// KWin: the active output).
#[must_use]
pub fn output_for<'a>(
    wanted: Option<&str>,
    known: impl IntoIterator<Item = &'a str>,
) -> Option<usize> {
    let wanted = wanted.filter(|name| !name.is_empty())?;
    known.into_iter().position(|name| name == wanted)
}

/// What [`present`](LayerShellOverlay) does with the layer surface it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceAction {
    /// Use it: shown, or hidden on a chosen output (mapped again where it was).
    Keep,
    /// There is none: make one.
    Create,
    /// Destroy it and make a new one: it was made for another output, or it is hidden and
    /// the output is automatic.
    Recreate,
}

/// The rule for the surface at a present, given the surface there is (`None`: none; else the
/// output it was made for, `None` for automatic, and whether it is mapped) and the output
/// wanted now (a known output's name, `None` for automatic: see [`output_for`]).
///
/// The compositor picks an automatic surface's output once, when the surface is made (KWin:
/// its active output, the one with the active window or the pointer; sway: the focused one),
/// and KWin picks again when the surface is unmapped — at the moment the panel is hidden,
/// which with "only while Flaxative is not focused" is when Flaxative's own window was just
/// focused. Mapping it again would show the panel on Flaxative's monitor, not the game's
/// (#705). So a hidden automatic surface is made anew at every show: it lands on the output
/// that is active then, the one the user just went to. A chosen output always wins and is
/// kept through hide and show.
#[must_use]
pub fn surface_action(
    existing: Option<(Option<&str>, bool)>,
    wanted: Option<&str>,
) -> SurfaceAction {
    match existing {
        None => SurfaceAction::Create,
        Some((made_for, _)) if made_for != wanted => SurfaceAction::Recreate,
        Some((None, false)) => SurfaceAction::Recreate,
        Some(_) => SurfaceAction::Keep,
    }
}

/// The surface's integer buffer scale: the compositor's `wl_surface.preferred_buffer_scale`
/// when it sent one, else the largest scale of the outputs the surface is on, else `guess`;
/// at least 1. On a fractional desktop this is the next integer and the compositor scales
/// the buffer down, unless [`surface_scale_120`] has the fractional one.
#[must_use]
pub fn surface_scale(preferred: Option<i32>, entered: &[i32], guess: i32) -> i32 {
    preferred
        .or_else(|| entered.iter().copied().max())
        .unwrap_or(guess)
        .max(1)
}

/// The scale the panel is drawn at, in 120ths: the compositor's
/// `wp_fractional_scale_v1.preferred_scale` for the surface when it sent one (a scale of 0 is
/// ignored), else `fractional_guess` (an output's fractional scale before the surface has
/// one), else [`surface_scale`] in whole numbers.
#[must_use]
pub fn surface_scale_120(
    fractional: Option<u32>,
    fractional_guess: Option<u32>,
    preferred: Option<i32>,
    entered: &[i32],
    guess: i32,
) -> u32 {
    fractional
        .filter(|scale| *scale > 0)
        .or_else(|| fractional_guess.filter(|scale| *scale > 0))
        .unwrap_or_else(|| {
            let whole = u32::try_from(surface_scale(preferred, entered, guess)).unwrap_or(1);
            whole.saturating_mul(SCALE_DENOMINATOR)
        })
}

/// An output's fractional scale in 120ths from its current mode's width and its logical
/// width (`zxdg_output_v1.logical_size`, already rotated): `None` when either is unknown.
/// A 2880-pixel mode shown 1920 logical pixels wide is 180 (150 %).
#[must_use]
pub fn output_scale_120(mode_width: i32, logical_width: i32) -> Option<u32> {
    let mode = u64::try_from(mode_width).ok().filter(|w| *w > 0)?;
    let logical = u64::try_from(logical_width).ok().filter(|w| *w > 0)?;
    let scale = (mode * u64::from(SCALE_DENOMINATOR) + logical / 2) / logical;
    u32::try_from(scale).ok().filter(|scale| *scale > 0)
}

#[cfg(target_os = "linux")]
pub use wayland::{LayerShellOverlay, LayerShellStats};

#[cfg(target_os = "linux")]
pub(crate) use wayland::Connected;

#[cfg(target_os = "linux")]
mod wayland {
    use std::fs::File;
    use std::io::Write;
    use std::os::fd::AsFd;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
    use std::time::Duration;

    use flaxative_core::overlay::{CaptureExclusion, OverlayBackend, OverlayOutput};
    use nix::sys::memfd::{MFdFlags, memfd_create};
    use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_buffer::{self, WlBuffer};
    use wayland_client::protocol::wl_callback::WlCallback;
    use wayland_client::protocol::wl_compositor::WlCompositor;
    use wayland_client::protocol::wl_output::{self, WlOutput};
    use wayland_client::protocol::wl_region::WlRegion;
    use wayland_client::protocol::wl_registry::{self, WlRegistry};
    use wayland_client::protocol::wl_shm::{self, WlShm};
    use wayland_client::protocol::wl_shm_pool::WlShmPool;
    use wayland_client::protocol::wl_surface::{self, WlSurface};
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    };
    use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
    use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
        self, WpFractionalScaleV1,
    };
    use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
    use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
    use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
    use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::{
        self, ZwlrLayerShellV1,
    };
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
        self, ZwlrLayerSurfaceV1,
    };

    use super::super::{
        OverlayBitmap, OverlayError, OverlaySurface, Placement, SurfaceCapabilities, SurfaceEvent,
        SurfaceWake, WakeSlot, forbidden, note_display_connection, pixels,
    };
    use super::{
        BufferLayout, InputRegion, KeyboardInteractivity, Layer, SCALE_DENOMINATOR, SetupRequest,
        SurfaceAction, fit_offset, layout_for, output_for, output_scale_120, setup_requests,
        surface_action, surface_scale_120,
    };

    /// How long `present` waits for the compositor's configure when it maps the surface.
    /// Not a timer: the thread waits on a condition the reader signals.
    const CONFIGURE_WAIT: Duration = Duration::from_secs(2);

    /// A connection to the compositor and its globals, before a surface exists:
    /// `system_overlay` asks it whether the compositor announces layer-shell (one registry
    /// round trip) and hands it to [`LayerShellOverlay`] when it does.
    pub(crate) struct Connected {
        conn: Connection,
        globals: GlobalList,
        queue: EventQueue<Reader>,
    }

    impl Connected {
        /// Connects to `WAYLAND_DISPLAY` and reads the registry once. Refuses under the
        /// forbid switch, before connecting.
        pub(crate) fn connect() -> Result<Self, OverlayError> {
            if forbidden() {
                return Err(OverlayError::Backend(
                    "FLUXER_OVERLAY_FORBID is set".to_owned(),
                ));
            }
            note_display_connection();
            let conn = Connection::connect_to_env().map_err(backend)?;
            let (globals, queue) = registry_queue_init::<Reader>(&conn).map_err(backend)?;
            Ok(Self {
                conn,
                globals,
                queue,
            })
        }

        /// Whether the compositor announces `zwlr_layer_shell_v1`.
        pub(crate) fn has_layer_shell(&self) -> bool {
            let name = ZwlrLayerShellV1::interface().name;
            self.globals
                .contents()
                .with_list(|list| list.iter().any(|global| global.interface == name))
        }
    }

    fn backend(error: impl std::fmt::Display) -> OverlayError {
        OverlayError::Backend(error.to_string())
    }

    /// What the overlay counted, for the opt-in tests and the probe.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct LayerShellStats {
        /// `wl_surface.commit`s sent.
        pub commits: u64,
        /// Configures received.
        pub configures: u64,
        /// Outputs the surface is on (`wl_surface.enter` minus `leave`).
        pub entered_outputs: usize,
        /// Their names (`wl_output.name`), in the order entered.
        pub entered_names: Vec<String>,
        /// Layer surfaces made (`get_layer_surface`), the first one included.
        pub surfaces_created: u64,
        /// A buffer is attached: the panel is on screen.
        pub mapped: bool,
    }

    /// An output the compositor announced.
    struct Output {
        /// The registry name of its global.
        global: u32,
        proxy: WlOutput,
        name: Option<String>,
        x: i32,
        y: i32,
        mode: (i32, i32),
        scale: i32,
        /// Rotated a quarter turn: the logical width is the mode's height.
        rotated: bool,
        done: bool,
        /// `zxdg_output_v1`'s logical position and size, when the compositor has it: right
        /// on a fractionally scaled output, where the mode over the integer scale is not.
        xdg: Option<ZxdgOutputV1>,
        logical_position: Option<(i32, i32)>,
        logical_size: Option<(i32, i32)>,
    }

    impl Output {
        /// The output's fractional scale in 120ths, from its mode and its logical size
        /// (`zxdg_output_v1`), when both are known.
        fn scale_120(&self) -> Option<u32> {
            let mode_width = if self.rotated {
                self.mode.1
            } else {
                self.mode.0
            };
            output_scale_120(mode_width, self.logical_size?.0)
        }

        fn report(&self) -> Option<OverlayOutput> {
            let name = self.name.clone()?;
            let scale = self.scale.max(1);
            let (width, height) = if self.rotated {
                (self.mode.1, self.mode.0)
            } else {
                self.mode
            };
            let (x, y) = self.logical_position.unwrap_or((self.x, self.y));
            let (width, height) = self.logical_size.unwrap_or((width / scale, height / scale));
            Some(OverlayOutput {
                name,
                x,
                y,
                width: u32::try_from(width).unwrap_or(0),
                height: u32::try_from(height).unwrap_or(0),
            })
        }
    }

    /// The panel's surface: a `wl_surface` with the layer role, on one output.
    struct Surface {
        wl: WlSurface,
        layer: ZwlrLayerSurfaceV1,
        /// The output's name it was created for (`None`: automatic).
        output: Option<String>,
        /// The surface's viewport and fractional scale, where the compositor offers both
        /// (#1061).
        viewport: Option<(WpViewport, WpFractionalScaleV1)>,
    }

    impl Surface {
        fn destroy(self) {
            // The viewport's requests raise an error once its surface is gone: first.
            if let Some((viewport, fractional)) = self.viewport {
                viewport.destroy();
                fractional.destroy();
            }
            self.layer.destroy();
            self.wl.destroy();
        }
    }

    /// The last frame on screen, to skip an identical one.
    struct Shown {
        bitmap: OverlayBitmap,
        placement: Placement,
        /// The placement as sent: the offset fitted to the output ([`fit_offset`]).
        fitted: Placement,
        /// In 120ths.
        scale: u32,
    }

    /// The state the reader thread and the caller share.
    #[derive(Default)]
    struct Inner {
        outputs: Vec<Output>,
        events: Vec<SurfaceEvent>,
        surface: Option<Surface>,
        /// A configure arrived since the surface was last asked to map.
        configured: bool,
        mapped: bool,
        lost: bool,
        preferred_scale: Option<i32>,
        /// `wp_fractional_scale_v1.preferred_scale` of the current surface, in 120ths.
        fractional_scale: Option<u32>,
        /// The compositor offers `wp_fractional_scale_v1` and `wp_viewporter`: frames are
        /// drawn at the fractional scale and shown through a viewport (#1061).
        viewports: bool,
        /// Outputs the surface is on.
        entered: Vec<WlOutput>,
        /// The scale last reported (and drawn at), in 120ths.
        scale: u32,
        /// The output named in the last placement, for the scale guess before mapping.
        wanted_output: Option<String>,
        shown: Option<Shown>,
        stats: LayerShellStats,
        /// `zxdg_output_manager_v1`, when the compositor offers it.
        xdg_outputs: Option<ZxdgOutputManagerV1>,
        /// The panel's placement and logical size on the surface now, for the log of the
        /// outputs it enters.
        placed: Option<(Placement, u32, u32)>,
    }

    impl Inner {
        fn output(&self, proxy: &WlOutput) -> Option<&Output> {
            self.outputs.iter().find(|output| output.proxy == *proxy)
        }

        fn output_names(&self) -> Vec<&str> {
            self.outputs
                .iter()
                .map(|output| output.name.as_deref().unwrap_or(""))
                .collect()
        }

        fn report_outputs(&mut self) {
            let outputs = self
                .outputs
                .iter()
                .filter(|output| output.done)
                .filter_map(Output::report)
                .collect();
            self.events.push(SurfaceEvent::Outputs(outputs));
        }

        /// The log line of the surface entering `proxy`: the output (name, logical position
        /// and size, scale) and where the panel is on it.
        fn log_entered(&self, proxy: &WlOutput) {
            let Some(output) = self.output(proxy) else {
                return;
            };
            let Some(report) = output.report() else {
                tracing::info!("overlay: layer surface entered an unnamed output");
                return;
            };
            let (x, y, width, height) =
                self.placed
                    .as_ref()
                    .map_or((0, 0, 0, 0), |(placement, width, height)| {
                        let (x, y) = super::super::geometry::origin(
                            placement.corner,
                            placement.margins(),
                            (&report).into(),
                            (*width, *height),
                        );
                        (x, y, *width, *height)
                    });
            tracing::info!(
                output = %report.name,
                output_x = report.x,
                output_y = report.y,
                output_width = report.width,
                output_height = report.height,
                output_scale = output.scale,
                panel = %format!("{width}x{height}+{x}+{y}"),
                "overlay: layer surface entered an output"
            );
        }

        /// Before the surface is on an output: the named output's scale, else the largest;
        /// with viewports also its fractional scale, where `zxdg_output_v1` tells it.
        fn scale_guess(&self) -> (i32, Option<u32>) {
            let named = self.wanted_output.as_deref().and_then(|wanted| {
                self.outputs
                    .iter()
                    .find(|output| output.name.as_deref() == Some(wanted))
            });
            let output = named.or_else(|| self.outputs.iter().max_by_key(|output| output.scale));
            let whole = output.map_or(1, |output| output.scale);
            let fractional = output
                .and_then(Output::scale_120)
                .filter(|_| self.viewports);
            (whole, fractional)
        }

        /// The logical size of the output a panel for `wanted` lands on, for [`fit_offset`]:
        /// the one the surface is on, else the named one, else the smallest known (the
        /// compositor's choice is not known before it is made).
        fn fit_area(&self, wanted: Option<&str>) -> Option<(u32, u32)> {
            let size = |output: &Output| {
                output
                    .report()
                    .map(|report| (report.width, report.height))
                    .filter(|(width, height)| *width > 0 && *height > 0)
            };
            self.entered
                .iter()
                .filter_map(|proxy| self.output(proxy))
                .find_map(size)
                .or_else(|| {
                    let wanted = wanted?;
                    self.outputs
                        .iter()
                        .find(|output| output.name.as_deref() == Some(wanted))
                        .and_then(size)
                })
                .or_else(|| {
                    self.outputs
                        .iter()
                        .filter_map(size)
                        .min_by_key(|(width, height)| u64::from(*width) * u64::from(*height))
                })
        }

        /// The scale as the caller draws at it.
        #[allow(
            clippy::cast_precision_loss,
            reason = "a scale in 120ths is a small integer, exact in f32"
        )]
        fn scale_f32(&self) -> f32 {
            self.scale as f32 / SCALE_DENOMINATOR as f32
        }

        /// Recomputes the scale and reports a change.
        fn update_scale(&mut self) {
            let entered: Vec<i32> = self
                .entered
                .iter()
                .filter_map(|proxy| {
                    self.outputs
                        .iter()
                        .find(|output| output.proxy == *proxy)
                        .map(|output| output.scale)
                })
                .collect();
            let (guess, fractional_guess) = self.scale_guess();
            // Once on an output, only the compositor's own word is fractional.
            let fractional_guess = fractional_guess.filter(|_| entered.is_empty());
            let scale = surface_scale_120(
                self.fractional_scale.filter(|_| self.viewports),
                fractional_guess,
                self.preferred_scale,
                &entered,
                guess,
            );
            if scale != self.scale {
                self.scale = scale;
                self.events.push(SurfaceEvent::Scale(self.scale_f32()));
            }
        }

        /// The surface is gone for good: report it once and drop it.
        fn lose(&mut self) {
            if !self.lost {
                self.lost = true;
                self.events.push(SurfaceEvent::Lost);
            }
            if let Some(surface) = self.surface.take() {
                surface.destroy();
            }
            self.mapped = false;
            self.stats.mapped = false;
            self.shown = None;
            self.entered.clear();
        }
    }

    struct Shared {
        inner: Mutex<Inner>,
        /// Signalled on a configure and on a loss.
        changed: Condvar,
        /// The runtime's wake: the reader calls it when a dispatch queued events (#1062).
        wake: WakeSlot,
    }

    impl Shared {
        fn lock(&self) -> MutexGuard<'_, Inner> {
            // Nothing is left half-written by a panic under the lock that a refusal would
            // protect: carry on with what is there.
            self.inner.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    /// The reader thread's dispatch state.
    struct Reader {
        shared: Arc<Shared>,
    }

    /// The overlay on a compositor with `zwlr_layer_shell_v1` (spec §6.1).
    ///
    /// Created unmapped: the surface is made and mapped at the first
    /// [`present`](OverlaySurface::present), unmapped by [`hide`](OverlaySurface::hide)
    /// (a null buffer, so the compositor can scan the game out directly again) and destroyed
    /// with the value. The compositor closing it (an output unplugged) reports
    /// [`SurfaceEvent::Lost`] once; every later `present` answers [`OverlayError::Lost`] and
    /// the runtime makes a new one.
    pub struct LayerShellOverlay {
        conn: Connection,
        qh: QueueHandle<Reader>,
        compositor: WlCompositor,
        shm: WlShm,
        layer_shell: ZwlrLayerShellV1,
        /// Empty: nothing is ever added to it.
        region: WlRegion,
        /// `wp_fractional_scale_manager_v1` and `wp_viewporter`, when the compositor offers
        /// both (#1061).
        viewports: Option<(WpFractionalScaleManagerV1, WpViewporter)>,
        shared: Arc<Shared>,
        stop: Arc<AtomicBool>,
    }

    impl std::fmt::Debug for LayerShellOverlay {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("LayerShellOverlay")
                .field("stats", &self.stats())
                .finish_non_exhaustive()
        }
    }

    impl LayerShellOverlay {
        /// Connects to the compositor of `WAYLAND_DISPLAY` and prepares the overlay (nothing
        /// is shown yet).
        ///
        /// # Errors
        ///
        /// [`OverlayError::Backend`] when `FLUXER_OVERLAY_FORBID` is set (checked before
        /// connecting), when there is no compositor, or when it lacks `wl_compositor` 4,
        /// `wl_shm` or `zwlr_layer_shell_v1`.
        pub fn connect() -> Result<Self, OverlayError> {
            Self::from_connected(Connected::connect()?)
        }

        pub(crate) fn from_connected(connected: Connected) -> Result<Self, OverlayError> {
            let Connected {
                conn,
                globals,
                mut queue,
            } = connected;
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).map_err(backend)?;
            let shm: WlShm = globals.bind(&qh, 1..=1, ()).map_err(backend)?;
            let layer_shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).map_err(backend)?;
            let region = compositor.create_region(&qh, ());
            let xdg_outputs: Option<ZxdgOutputManagerV1> = globals.bind(&qh, 1..=3, ()).ok();
            let fractional: Option<WpFractionalScaleManagerV1> = globals.bind(&qh, 1..=1, ()).ok();
            let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
            let viewports = match (fractional, viewporter) {
                (Some(fractional), Some(viewporter)) => Some((fractional, viewporter)),
                (fractional, viewporter) => {
                    if let Some(fractional) = fractional {
                        fractional.destroy();
                    }
                    if let Some(viewporter) = viewporter {
                        viewporter.destroy();
                    }
                    None
                }
            };
            tracing::info!(
                fractional_scale = viewports.is_some(),
                "overlay: layer-shell connected"
            );

            let shared = Arc::new(Shared {
                inner: Mutex::new(Inner {
                    scale: SCALE_DENOMINATOR,
                    viewports: viewports.is_some(),
                    xdg_outputs,
                    ..Inner::default()
                }),
                changed: Condvar::new(),
                wake: WakeSlot::default(),
            });
            let output_interface = WlOutput::interface().name;
            let outputs: Vec<(u32, u32)> = globals.contents().with_list(|list| {
                list.iter()
                    .filter(|global| global.interface == output_interface)
                    .map(|global| (global.name, global.version))
                    .collect()
            });
            {
                let mut inner = shared.lock();
                for (name, version) in outputs {
                    let output = bind_output(
                        globals.registry(),
                        name,
                        version,
                        inner.xdg_outputs.as_ref(),
                        &qh,
                    );
                    inner.outputs.push(output);
                }
            }
            let mut reader = Reader {
                shared: Arc::clone(&shared),
            };
            // The outputs' names, modes and scales.
            queue.roundtrip(&mut reader).map_err(backend)?;
            {
                let mut inner = shared.lock();
                inner.events.clear();
                inner.report_outputs();
                inner.update_scale();
                // The round trip above may already have settled the scale, and its event went
                // with the ones cleared: say it now, or the caller draws at 1 for good and
                // the panel is half its size on a scaled desktop.
                if inner.scale != SCALE_DENOMINATOR
                    && !inner
                        .events
                        .iter()
                        .any(|event| matches!(event, SurfaceEvent::Scale(_)))
                {
                    let scale = inner.scale_f32();
                    inner.events.push(SurfaceEvent::Scale(scale));
                }
            }

            let stop = Arc::new(AtomicBool::new(false));
            let reader_stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("overlay-wayland".to_owned())
                .spawn(move || read(queue, reader, &reader_stop))
                .map_err(backend)?;
            Ok(Self {
                conn,
                qh,
                compositor,
                shm,
                layer_shell,
                region,
                viewports,
                shared,
                stop,
            })
        }

        /// What the overlay counted so far.
        #[must_use]
        pub fn stats(&self) -> LayerShellStats {
            let inner = self.shared.lock();
            LayerShellStats {
                entered_outputs: inner.entered.len(),
                entered_names: inner
                    .entered
                    .iter()
                    .filter_map(|proxy| inner.output(proxy))
                    .map(|output| output.name.clone().unwrap_or_default())
                    .collect(),
                ..inner.stats.clone()
            }
        }

        fn flush(&self) -> Result<(), OverlayError> {
            self.conn.flush().map_err(backend)
        }

        /// Makes the surface for `output` (a known output's name, `None` for automatic) and
        /// sends its set-up, as [`setup_requests`] lists it.
        fn create_surface(
            &self,
            inner: &mut Inner,
            placement: &Placement,
            output: Option<(&str, WlOutput)>,
            layout: &BufferLayout,
        ) {
            let wl = self.compositor.create_surface(&self.qh, ());
            let mut layer = None;
            let requests = setup_requests(
                placement,
                output.as_ref().map(|(name, _)| *name),
                (layout.logical_width, layout.logical_height),
            );
            for request in &requests {
                if let SetupRequest::GetLayerSurface {
                    layer: Layer::Overlay,
                    namespace,
                    ..
                } = request
                {
                    layer = Some(self.layer_shell.get_layer_surface(
                        &wl,
                        output.as_ref().map(|(_, proxy)| proxy),
                        zwlr_layer_shell_v1::Layer::Overlay,
                        (*namespace).to_owned(),
                        &self.qh,
                        (),
                    ));
                }
            }
            let Some(layer) = layer else {
                // `setup_requests` always starts with the layer surface.
                wl.destroy();
                return;
            };
            let viewport = self.viewports.as_ref().map(|(fractional, viewporter)| {
                (
                    viewporter.get_viewport(&wl, &self.qh, ()),
                    fractional.get_fractional_scale(&wl, &self.qh, ()),
                )
            });
            let surface = Surface {
                wl,
                layer,
                output: output.map(|(name, _)| name.to_owned()),
                viewport,
            };
            tracing::info!(
                output = surface
                    .output
                    .as_deref()
                    .unwrap_or("automatic (the compositor's active output)"),
                corner = ?placement.corner,
                margin = placement.margin,
                offset = ?placement.offset,
                width = layout.logical_width,
                height = layout.logical_height,
                "overlay: layer surface created"
            );
            inner.surface = Some(surface);
            inner.stats.surfaces_created += 1;
            inner.entered.clear();
            inner.preferred_scale = None;
            inner.fractional_scale = None;
            self.map(inner, &requests);
        }

        /// Sends the set-up's state and the bufferless commit that asks for a configure.
        fn map(&self, inner: &mut Inner, requests: &[SetupRequest]) {
            let Some(surface) = &inner.surface else {
                return;
            };
            for request in requests {
                match *request {
                    SetupRequest::GetLayerSurface { .. } => {}
                    SetupRequest::SetAnchor(anchor) => {
                        surface
                            .layer
                            .set_anchor(zwlr_layer_surface_v1::Anchor::from_bits_truncate(
                                anchor.bits(),
                            ))
                    }
                    SetupRequest::SetMargin(margins) => surface.layer.set_margin(
                        margins.top,
                        margins.right,
                        margins.bottom,
                        margins.left,
                    ),
                    SetupRequest::SetSize(width, height) => surface.layer.set_size(width, height),
                    SetupRequest::SetExclusiveZone(zone) => surface.layer.set_exclusive_zone(zone),
                    SetupRequest::SetKeyboardInteractivity(KeyboardInteractivity::None) => {
                        surface.layer.set_keyboard_interactivity(
                            zwlr_layer_surface_v1::KeyboardInteractivity::None,
                        )
                    }
                    // Click-through: a region with nothing added.
                    SetupRequest::SetInputRegion(InputRegion::Empty) => {
                        surface.wl.set_input_region(Some(&self.region));
                    }
                    SetupRequest::Commit => {
                        surface.wl.commit();
                        inner.stats.commits += 1;
                    }
                }
            }
            inner.configured = false;
        }

        /// One `wl_shm` buffer holding `bitmap` in `layout`, from a fresh memfd. The pool is
        /// destroyed at once (the buffer keeps the memory); the buffer is destroyed when the
        /// compositor releases it.
        fn buffer(
            &self,
            bitmap: &OverlayBitmap,
            layout: &BufferLayout,
        ) -> Result<WlBuffer, OverlayError> {
            let bytes = argb8888(bitmap, layout);
            let fd = memfd_create(c"flaxative-overlay", MFdFlags::MFD_CLOEXEC).map_err(backend)?;
            let mut file = File::from(fd);
            file.write_all(&bytes).map_err(backend)?;
            let pool: WlShmPool =
                self.shm
                    .create_pool(file.as_fd(), layout.pool_size, &self.qh, ());
            let buffer = pool.create_buffer(
                0,
                layout.width,
                layout.height,
                layout.stride,
                wl_shm::Format::Argb8888,
                &self.qh,
                (),
            );
            pool.destroy();
            Ok(buffer)
        }
    }

    /// The bitmap as `wl_shm` ARGB8888 (premultiplied B, G, R, A in memory), padded to the
    /// layout with transparent pixels.
    fn argb8888(bitmap: &OverlayBitmap, layout: &BufferLayout) -> Vec<u8> {
        let size = usize::try_from(layout.pool_size).unwrap_or(0);
        let stride = usize::try_from(layout.stride).unwrap_or(0);
        let row = usize::try_from(bitmap.width).unwrap_or(0) * 4;
        if row == stride && bitmap.pixels.len() == size {
            return pixels::to_premultiplied_bgra(&bitmap.pixels);
        }
        let mut out = vec![0; size];
        if row == 0 {
            return out;
        }
        for (from, to) in bitmap.pixels.chunks(row).zip(out.chunks_mut(stride)) {
            pixels::to_premultiplied_bgra_into(from, to);
        }
        out
    }

    fn bind_output(
        registry: &WlRegistry,
        global: u32,
        version: u32,
        xdg_outputs: Option<&ZxdgOutputManagerV1>,
        qh: &QueueHandle<Reader>,
    ) -> Output {
        let proxy = registry.bind::<WlOutput, _, _>(global, version.min(4), qh, ());
        let xdg = xdg_outputs.map(|manager| manager.get_xdg_output(&proxy, qh, proxy.clone()));
        Output {
            global,
            proxy,
            name: None,
            x: 0,
            y: 0,
            mode: (0, 0),
            scale: 1,
            rotated: false,
            done: false,
            xdg,
            logical_position: None,
            logical_size: None,
        }
    }

    /// The reader thread: dispatches the compositor's events until the overlay is dropped
    /// or the connection fails. Blocked on the socket in between.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "the thread owns the queue and the state"
    )]
    fn read(mut queue: EventQueue<Reader>, mut reader: Reader, stop: &AtomicBool) {
        while !stop.load(Ordering::Acquire) {
            if let Err(error) = queue.blocking_dispatch(&mut reader) {
                if !stop.load(Ordering::Acquire) {
                    tracing::warn!(%error, "overlay: the Wayland connection failed");
                    let mut inner = reader.shared.lock();
                    inner.lose();
                    drop(inner);
                    reader.shared.changed.notify_all();
                    reader.shared.wake.wake();
                }
                break;
            }
            // Outside the lock: the wake only sends on the runtime's channel.
            let news = !reader.shared.lock().events.is_empty();
            if news {
                reader.shared.wake.wake();
            }
        }
    }

    impl OverlaySurface for LayerShellOverlay {
        fn present(
            &mut self,
            bitmap: &OverlayBitmap,
            placement: &Placement,
        ) -> Result<(), OverlayError> {
            bitmap.check()?;
            let mut inner = self.shared.lock();
            if inner.lost {
                return Err(OverlayError::Lost);
            }
            if inner.wanted_output != placement.output {
                inner.wanted_output.clone_from(&placement.output);
                if inner.surface.is_none() {
                    inner.update_scale();
                }
            }
            let scale = inner.scale;
            let viewports = inner.viewports;
            if inner.mapped
                && inner.shown.as_ref().is_some_and(|shown| {
                    shown.scale == scale && shown.placement == *placement && shown.bitmap == *bitmap
                })
            {
                return Ok(());
            }
            let Some(layout) = layout_for(bitmap.width, bitmap.height, scale, viewports) else {
                // Nothing to show: as hidden.
                drop(inner);
                return self.hide();
            };

            let fitted = fit_offset(
                placement,
                (layout.logical_width, layout.logical_height),
                inner.fit_area(placement.output.as_deref()),
            );
            let names = inner.output_names();
            let output =
                output_for(placement.output.as_deref(), names.iter().copied()).map(|index| {
                    let output = &inner.outputs[index];
                    (
                        output.name.clone().unwrap_or_default(),
                        output.proxy.clone(),
                    )
                });
            let output_name = output.as_ref().map(|(name, _)| name.clone());
            let existing = inner
                .surface
                .as_ref()
                .map(|surface| (surface.output.as_deref(), inner.mapped));
            if surface_action(existing, output_name.as_deref()) == SurfaceAction::Recreate
                && let Some(surface) = inner.surface.take()
            {
                surface.destroy();
                inner.mapped = false;
                inner.stats.mapped = false;
                inner.shown = None;
            }

            let shown_layout = inner.shown.as_ref().map(|shown| {
                (
                    shown.fitted.clone(),
                    layout_for(
                        shown.bitmap.width,
                        shown.bitmap.height,
                        shown.scale,
                        viewports,
                    ),
                )
            });
            if inner.surface.is_none() {
                self.create_surface(
                    &mut inner,
                    &fitted,
                    output
                        .as_ref()
                        .map(|(name, proxy)| (name.as_str(), proxy.clone())),
                    &layout,
                );
            } else if !inner.mapped {
                let requests = setup_requests(
                    &fitted,
                    output_name.as_deref(),
                    (layout.logical_width, layout.logical_height),
                );
                self.map(&mut inner, &requests);
            } else if let Some(surface) = &inner.surface {
                // Mapped: only what changed, applied with the buffer's commit.
                let (old_placement, old_layout) = shown_layout.unwrap_or((fitted.clone(), None));
                if old_placement.corner != fitted.corner
                    || old_placement.margins() != fitted.margins()
                {
                    let (anchor, margins) =
                        super::anchor_and_margin(fitted.corner, fitted.margins());
                    surface
                        .layer
                        .set_anchor(zwlr_layer_surface_v1::Anchor::from_bits_truncate(
                            anchor.bits(),
                        ));
                    surface.layer.set_margin(
                        margins.top,
                        margins.right,
                        margins.bottom,
                        margins.left,
                    );
                }
                if old_layout.map(|old| (old.logical_width, old.logical_height))
                    != Some((layout.logical_width, layout.logical_height))
                {
                    surface
                        .layer
                        .set_size(layout.logical_width, layout.logical_height);
                }
            }

            if !inner.mapped {
                self.flush()?;
                let (waited, _) = self
                    .shared
                    .changed
                    .wait_timeout_while(inner, CONFIGURE_WAIT, |inner| {
                        !inner.configured && !inner.lost
                    })
                    .unwrap_or_else(PoisonError::into_inner);
                inner = waited;
                if inner.lost {
                    return Err(OverlayError::Lost);
                }
                if !inner.configured {
                    return Err(OverlayError::Backend(
                        "the compositor did not configure the overlay".to_owned(),
                    ));
                }
            }

            let buffer = self.buffer(bitmap, &layout)?;
            let Some(surface) = &inner.surface else {
                buffer.destroy();
                return Err(OverlayError::Lost);
            };
            surface.wl.set_buffer_scale(layout.scale);
            if let Some((viewport, _)) = &surface.viewport {
                if layout.viewport {
                    let size = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
                    viewport
                        .set_destination(size(layout.logical_width), size(layout.logical_height));
                } else {
                    // Unset: the buffer's size over its scale.
                    viewport.set_destination(-1, -1);
                }
            }
            surface.wl.attach(Some(&buffer), 0, 0);
            surface.wl.damage_buffer(0, 0, layout.width, layout.height);
            surface.wl.commit();
            inner.stats.commits += 1;
            if !inner.mapped {
                tracing::info!(
                    buffer_width = layout.width,
                    buffer_height = layout.height,
                    buffer_scale = layout.scale,
                    viewport = layout.viewport,
                    scale = f64::from(scale) / f64::from(SCALE_DENOMINATOR),
                    width = layout.logical_width,
                    height = layout.logical_height,
                    "overlay: layer surface mapped"
                );
            }
            inner.placed = Some((fitted.clone(), layout.logical_width, layout.logical_height));
            inner.mapped = true;
            inner.stats.mapped = true;
            inner.shown = Some(Shown {
                bitmap: bitmap.clone(),
                placement: placement.clone(),
                fitted,
                scale,
            });
            drop(inner);
            self.flush()
        }

        fn hide(&mut self) -> Result<(), OverlayError> {
            let mut inner = self.shared.lock();
            if !inner.mapped {
                return Ok(());
            }
            if let Some(surface) = &inner.surface {
                // A null buffer unmaps the layer surface.
                surface.wl.attach(None, 0, 0);
                surface.wl.commit();
                inner.stats.commits += 1;
            }
            inner.mapped = false;
            inner.stats.mapped = false;
            inner.configured = false;
            inner.shown = None;
            drop(inner);
            self.flush()
        }

        fn set_capturable(&mut self, _capturable: bool) -> CaptureExclusion {
            // No Wayland protocol keeps a surface out of screen captures: the runtime hides
            // the overlay while the client shares a screen (spec §11).
            CaptureExclusion::NotSupported
        }

        fn events(&mut self) -> Vec<SurfaceEvent> {
            std::mem::take(&mut self.shared.lock().events)
        }

        fn set_wake(&mut self, wake: SurfaceWake) {
            self.shared.wake.set(wake);
        }

        fn capabilities(&self) -> SurfaceCapabilities {
            SurfaceCapabilities {
                backend: OverlayBackend::LayerShell,
                experimental: false,
                transparency: true,
                exclusion: CaptureExclusion::NotSupported,
            }
        }
    }

    impl Drop for LayerShellOverlay {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            {
                let mut inner = self.shared.lock();
                if let Some(surface) = inner.surface.take() {
                    surface.destroy();
                }
                if let Some(manager) = inner.xdg_outputs.take() {
                    manager.destroy();
                }
                for output in inner.outputs.drain(..) {
                    if let Some(xdg) = &output.xdg {
                        xdg.destroy();
                    }
                    if output.proxy.version() >= 3 {
                        output.proxy.release();
                    }
                }
            }
            self.region.destroy();
            if let Some((fractional, viewporter)) = self.viewports.take() {
                fractional.destroy();
                viewporter.destroy();
            }
            if self.layer_shell.version() >= 3 {
                self.layer_shell.destroy();
            }
            // Wakes the reader, which sees the stop and ends; the connection closes with it.
            // The thread is not joined: a compositor that never answers must not hold up
            // the client's shutdown.
            let _ = self.conn.display().sync(&self.qh, ());
            let _ = self.conn.flush();
        }
    }

    impl Dispatch<WlRegistry, GlobalListContents> for Reader {
        fn event(
            state: &mut Self,
            registry: &WlRegistry,
            event: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            let mut inner = state.shared.lock();
            match event {
                wl_registry::Event::Global {
                    name,
                    interface,
                    version,
                } if interface == WlOutput::interface().name => {
                    let output =
                        bind_output(registry, name, version, inner.xdg_outputs.as_ref(), qh);
                    inner.outputs.push(output);
                }
                wl_registry::Event::GlobalRemove { name } => {
                    if let Some(index) = inner.outputs.iter().position(|o| o.global == name) {
                        let output = inner.outputs.remove(index);
                        inner.entered.retain(|proxy| *proxy != output.proxy);
                        if let Some(xdg) = &output.xdg {
                            xdg.destroy();
                        }
                        if output.proxy.version() >= 3 {
                            output.proxy.release();
                        }
                        inner.report_outputs();
                        inner.update_scale();
                    }
                }
                _ => {}
            }
        }
    }

    impl Dispatch<WlOutput, ()> for Reader {
        fn event(
            state: &mut Self,
            proxy: &WlOutput,
            event: wl_output::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let mut inner = state.shared.lock();
            let Some(output) = inner.outputs.iter_mut().find(|o| o.proxy == *proxy) else {
                return;
            };
            match event {
                wl_output::Event::Geometry {
                    x, y, transform, ..
                } => {
                    output.x = x;
                    output.y = y;
                    output.rotated = matches!(
                        transform,
                        WEnum::Value(
                            wl_output::Transform::_90
                                | wl_output::Transform::_270
                                | wl_output::Transform::Flipped90
                                | wl_output::Transform::Flipped270
                        )
                    );
                }
                wl_output::Event::Mode {
                    flags,
                    width,
                    height,
                    ..
                } => {
                    if let WEnum::Value(flags) = flags
                        && flags.contains(wl_output::Mode::Current)
                    {
                        output.mode = (width, height);
                    }
                }
                wl_output::Event::Scale { factor } => output.scale = factor.max(1),
                wl_output::Event::Name { name } => output.name = Some(name),
                wl_output::Event::Done => {
                    output.done = true;
                    inner.report_outputs();
                    inner.update_scale();
                }
                _ => {}
            }
        }
    }

    impl Dispatch<ZxdgOutputV1, WlOutput> for Reader {
        fn event(
            state: &mut Self,
            _: &ZxdgOutputV1,
            event: zxdg_output_v1::Event,
            output: &WlOutput,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let mut inner = state.shared.lock();
            let Some(output) = inner.outputs.iter_mut().find(|o| o.proxy == *output) else {
                return;
            };
            match event {
                zxdg_output_v1::Event::LogicalPosition { x, y } => {
                    output.logical_position = Some((x, y));
                }
                zxdg_output_v1::Event::LogicalSize { width, height } => {
                    output.logical_size = Some((width, height));
                }
                // Version 3 sends `wl_output.done` instead; before, this one ends a change.
                zxdg_output_v1::Event::Done if output.done => inner.report_outputs(),
                _ => {}
            }
        }
    }

    impl Dispatch<WlSurface, ()> for Reader {
        fn event(
            state: &mut Self,
            proxy: &WlSurface,
            event: wl_surface::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let mut inner = state.shared.lock();
            if inner
                .surface
                .as_ref()
                .is_none_or(|surface| surface.wl != *proxy)
            {
                return;
            }
            match event {
                wl_surface::Event::Enter { output } => {
                    if !inner.entered.contains(&output) {
                        inner.log_entered(&output);
                        inner.entered.push(output);
                    }
                }
                wl_surface::Event::Leave { output } => {
                    inner.entered.retain(|entered| *entered != output);
                }
                wl_surface::Event::PreferredBufferScale { factor } => {
                    inner.preferred_scale = Some(factor);
                }
                _ => return,
            }
            inner.update_scale();
        }
    }

    impl Dispatch<ZwlrLayerSurfaceV1, ()> for Reader {
        fn event(
            state: &mut Self,
            proxy: &ZwlrLayerSurfaceV1,
            event: zwlr_layer_surface_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let mut inner = state.shared.lock();
            let current = inner
                .surface
                .as_ref()
                .is_some_and(|surface| surface.layer == *proxy);
            if !current {
                return;
            }
            match event {
                zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                    proxy.ack_configure(serial);
                    inner.stats.configures += 1;
                    inner.configured = true;
                    // Mapped: the configure is applied with a commit of the buffer shown.
                    if inner.mapped
                        && let Some(surface) = &inner.surface
                    {
                        surface.wl.commit();
                        inner.stats.commits += 1;
                    }
                }
                zwlr_layer_surface_v1::Event::Closed => inner.lose(),
                _ => return,
            }
            drop(inner);
            state.shared.changed.notify_all();
        }
    }

    impl Dispatch<WpFractionalScaleV1, ()> for Reader {
        fn event(
            state: &mut Self,
            proxy: &WpFractionalScaleV1,
            event: wp_fractional_scale_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let mut inner = state.shared.lock();
            let current = inner
                .surface
                .as_ref()
                .and_then(|surface| surface.viewport.as_ref())
                .is_some_and(|(_, fractional)| fractional == proxy);
            if !current {
                return;
            }
            if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
                inner.fractional_scale = Some(scale);
                inner.update_scale();
            }
        }
    }

    impl Dispatch<WlBuffer, ()> for Reader {
        fn event(
            _: &mut Self,
            buffer: &WlBuffer,
            event: wl_buffer::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if matches!(event, wl_buffer::Event::Release) {
                buffer.destroy();
            }
        }
    }

    // Interfaces whose events the overlay does not need (shm formats: ARGB8888 is mandatory;
    // the stop callback only wakes the reader).
    delegate_noop!(Reader: ignore WlCompositor);
    delegate_noop!(Reader: ignore WlShm);
    delegate_noop!(Reader: ignore WlShmPool);
    delegate_noop!(Reader: ignore WlRegion);
    delegate_noop!(Reader: ignore WlCallback);
    delegate_noop!(Reader: ignore ZwlrLayerShellV1);
    delegate_noop!(Reader: ignore ZxdgOutputManagerV1);
    delegate_noop!(Reader: ignore WpFractionalScaleManagerV1);
    delegate_noop!(Reader: ignore WpViewporter);
    delegate_noop!(Reader: ignore WpViewport);
}
