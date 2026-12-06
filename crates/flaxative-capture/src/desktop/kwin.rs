//! KDE Plasma's own window list and screencasts (Wayland, KWin 6.8 and later): the sources of
//! the in-app picker and of "Stream <game>" on KDE, each window with its process id, captured
//! without the portal's dialog.
//!
//! KWin offers two protocols to clients it trusts:
//!
//! - `org_kde_plasma_window_management` (the task manager's): every window with its title,
//!   application id, **process id** (for an X11 window from XRes `LocalClientPID`, the
//!   host's id, `kwin/src/x11window.cpp` `fetchPid`), state (active, minimized, fullscreen,
//!   skip-taskbar) and geometry;
//! - `zkde_screencast_unstable_v1` (the KDE portal's own): `stream_window(uuid, pointer)` and
//!   `stream_output(wl_output, pointer)` answer with a PipeWire node id, which
//!   [`PwVideo`] reads.
//!
//! **Who gets them.** From KWin 6.8.0 these "restricted" interfaces are hidden only from
//! sandboxed clients: `kwin/src/wayland_server.cpp` (v6.8.2) `KWinDisplay::allowInterface`
//! returns `!restrictedInterfaces.contains(name)` only when `client->isSandboxed()`, which is
//! a Flatpak or Snap unit (`kwin/src/wayland/clientconnection.cpp`, `isSandboxed`: user slice
//! `app.slice` and unit `app-flatpak-*` or `snap.*`) or a `wp_security_context_v1` client.
//! Up to KWin 6.7 a client needed its executable's canonical path to be the first word of
//! the `Exec=` of an installed desktop file whose `X-KDE-Wayland-Interfaces` listed them
//! (`kwin/src/utils/serviceutils.h` v6.7.0, `fetchProcessServiceField`), which an AppImage
//! (running from a new `/tmp/.mount_*` each time) never matches. So: whether the globals are
//! there is the whole check ([`probe`]); without them the portal stays.

use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols_plasma::plasma_window_management::client::org_kde_plasma_window::{
    self, OrgKdePlasmaWindow,
};
use wayland_protocols_plasma::plasma_window_management::client::org_kde_plasma_window_management::{
    self, OrgKdePlasmaWindowManagement,
};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_stream_unstable_v1::{
    self, ZkdeScreencastStreamUnstableV1,
};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_unstable_v1::{
    self, ZkdeScreencastUnstableV1,
};

use super::pw_video::PwVideo;
use super::{Grab, Grabber, bgra_to_i420_fit};
use crate::error::CaptureError;
use crate::source::{CaptureSource, SourceKind, WindowHints};

const WINDOW_MANAGEMENT: &str = "org_kde_plasma_window_management";
const SCREENCAST: &str = "zkde_screencast_unstable_v1";
/// `get_window_by_uuid` and `window_with_uuid` are versions 12 and 13.
const MIN_WINDOW_MANAGEMENT: u32 = 13;
/// What the protocol files this build has describe.
const MAX_WINDOW_MANAGEMENT: u32 = 18;
const MAX_SCREENCAST: u32 = 4;
/// `wl_output.name` is version 4.
const MAX_OUTPUT: u32 = 4;

/// `zkde_screencast_unstable_v1::pointer::embedded`: the cursor drawn into the picture (the
/// original's default, spec §7.1).
const POINTER_EMBEDDED: u32 = 2;

/// How long a listing or a stream's start waits for KWin.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// The prefix of a KWin window's [`CaptureSource::id`]; the rest is KWin's window uuid.
pub(crate) const WINDOW_PREFIX: &str = "kwin-window:";
/// The prefix of a KWin output's [`CaptureSource::id`]; the rest is the output's name.
pub(crate) const SCREEN_PREFIX: &str = "kwin-screen:";

/// `org_kde_plasma_window_management::state`.
mod state {
    pub const ACTIVE: u32 = 0x1;
    pub const MINIMIZED: u32 = 0x2;
    pub const FULLSCREEN: u32 = 0x8;
    pub const SKIP_TASKBAR: u32 = 0x1000;
}

/// Set to anything but `0`, [`probe`] answers `false` without connecting: `cargo xtask ci`
/// sets it, so no test talks to the compositor of the desktop it runs on.
pub const FORBID_ENV: &str = "FLUXER_KWIN_FORBID";

/// Whether KWin gives this process both protocols ([`module docs`](self)). Connects to the
/// session's compositor (`WAYLAND_DISPLAY`) once, lists its globals and disconnects; logs
/// which way screen capture goes on KDE. `false` under [`FORBID_ENV`].
pub fn probe() -> bool {
    if forbidden(std::env::var(FORBID_ENV).ok().as_deref()) {
        tracing::debug!("screen capture: {FORBID_ENV} is set; KWin's protocols are not asked for");
        return false;
    }
    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };
    let Ok((globals, _queue)) = registry_queue_init::<Lister>(&conn) else {
        return false;
    };
    let (mut wm, mut cast) = (false, false);
    globals.contents().with_list(|list| {
        for global in list {
            wm |= global.interface == WINDOW_MANAGEMENT && global.version >= MIN_WINDOW_MANAGEMENT;
            cast |= global.interface == SCREENCAST;
        }
    });
    let granted = wm && cast;
    tracing::info!(
        window_list = wm,
        screencast = cast,
        "screen capture: KWin's window list and screencast {}",
        if granted {
            "are granted: windows and screens are listed in the app"
        } else {
            "are not granted: the portal's dialog picks"
        }
    );
    granted
}

/// Whether the value of [`FORBID_ENV`] forbids the probe.
fn forbidden(value: Option<&str>) -> bool {
    value.is_some_and(|value| value != "0")
}

/// One window of KWin's list, as it was announced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KwinWindow {
    pub(crate) uuid: String,
    pub(crate) title: String,
    pub(crate) app_id: String,
    pub(crate) pid: u32,
    pub(crate) state: u32,
    pub(crate) size: (u32, u32),
    /// KWin sent `initial_state`: everything above is known.
    done: bool,
    /// The window was unmapped meanwhile.
    gone: bool,
}

/// The windows a picker offers, as sources: not this process's, not KWin's own surfaces
/// (no process), not panels, docks, the desktop or notifications (skip-taskbar), not
/// unmapped or untitled ones. Each with its process id and its state hints.
pub(crate) fn window_sources(windows: &[KwinWindow], own_pid: u32) -> Vec<CaptureSource> {
    windows
        .iter()
        .filter(|w| {
            !w.gone
                && w.pid != 0
                && w.pid != own_pid
                && w.state & state::SKIP_TASKBAR == 0
                && !w.title.trim().is_empty()
        })
        .map(|w| CaptureSource {
            id: format!("{WINDOW_PREFIX}{}", w.uuid),
            kind: SourceKind::Window,
            title: w.title.clone(),
            app_name: (!w.app_id.is_empty()).then(|| w.app_id.clone()),
            pid: Some(w.pid),
            thumbnail: None,
            hints: WindowHints {
                size: (w.size.0 > 0 && w.size.1 > 0).then_some(w.size),
                fullscreen: w.state & state::FULLSCREEN != 0,
                minimized: w.state & state::MINIMIZED != 0,
                active: w.state & state::ACTIVE != 0,
            },
        })
        .collect()
}

/// The screens and windows KWin lists: screens first ("Screen n", by output), then windows
/// ([`window_sources`]).
pub(crate) fn list() -> Result<Vec<CaptureSource>, CaptureError> {
    let conn = Connection::connect_to_env()
        .map_err(|e| CaptureError::Unsupported(format!("no Wayland connection: {e}")))?;
    let (globals, mut queue) = registry_queue_init::<Lister>(&conn)
        .map_err(|e| CaptureError::Backend(format!("Wayland registry: {e}")))?;
    let qh = queue.handle();
    let wm: OrgKdePlasmaWindowManagement = globals
        .bind(&qh, MIN_WINDOW_MANAGEMENT..=MAX_WINDOW_MANAGEMENT, ())
        .map_err(|_| CaptureError::Unsupported("KWin's window list is not granted".into()))?;
    let mut lister = Lister::default();
    let output_globals: Vec<(u32, u32)> = globals.contents().with_list(|list| {
        list.iter()
            .filter(|g| g.interface == WlOutput::interface().name)
            .map(|g| (g.name, g.version))
            .collect()
    });
    for (name, version) in output_globals {
        let index = lister.outputs.len();
        let output: WlOutput =
            globals
                .registry()
                .bind(name, version.min(MAX_OUTPUT), &qh, OutputIndex(index));
        lister.outputs.push((output, String::new(), String::new()));
    }
    // `window_with_uuid` for every window, then each window's state up to `initial_state`.
    let deadline = Instant::now() + ANSWER_TIMEOUT;
    loop {
        roundtrip(&mut queue, &mut lister)?;
        while lister.pending.len() > lister.requested {
            let uuid = lister.pending[lister.requested].clone();
            let index = lister.windows.len();
            lister.windows.push(KwinWindow {
                uuid: uuid.clone(),
                ..KwinWindow::default()
            });
            let window = wm.get_window_by_uuid(uuid, &qh, WindowIndex(index));
            lister.proxies.push(window);
            lister.requested += 1;
        }
        let waiting = lister.windows.iter().any(|w| !w.done && !w.gone)
            || lister.pending.len() > lister.requested;
        if !waiting || Instant::now() >= deadline {
            break;
        }
    }
    for window in lister.proxies.drain(..) {
        window.destroy();
    }
    for (output, _, _) in &lister.outputs {
        if output.version() >= 3 {
            output.release();
        }
    }
    let _ = conn.flush();
    let mut sources: Vec<CaptureSource> = lister
        .outputs
        .iter()
        .filter(|(_, name, _)| !name.is_empty())
        .enumerate()
        .map(|(n, (_, name, description))| CaptureSource {
            id: format!("{SCREEN_PREFIX}{name}"),
            kind: SourceKind::Screen,
            title: if description.trim().is_empty() {
                format!("Screen {}", n + 1)
            } else {
                description.clone()
            },
            app_name: None,
            pid: None,
            thumbnail: None,
            hints: WindowHints::default(),
        })
        .collect();
    sources.extend(window_sources(&lister.windows, std::process::id()));
    Ok(sources)
}

fn roundtrip<S: 'static>(queue: &mut EventQueue<S>, state: &mut S) -> Result<(), CaptureError> {
    queue
        .roundtrip(state)
        .map(|_| ())
        .map_err(|e| CaptureError::Backend(format!("Wayland: {e}")))
}

#[derive(Default)]
struct Lister {
    /// Window uuids in announcement order.
    pending: Vec<String>,
    /// How many of `pending` have a window object.
    requested: usize,
    windows: Vec<KwinWindow>,
    proxies: Vec<OrgKdePlasmaWindow>,
    /// Each output with its name and description.
    outputs: Vec<(WlOutput, String, String)>,
}

#[derive(Clone, Copy, Debug)]
struct WindowIndex(usize);
#[derive(Clone, Copy, Debug)]
struct OutputIndex(usize);

impl Dispatch<WlRegistry, GlobalListContents> for Lister {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgKdePlasmaWindowManagement, ()> for Lister {
    fn event(
        state: &mut Self,
        _: &OrgKdePlasmaWindowManagement,
        event: org_kde_plasma_window_management::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let org_kde_plasma_window_management::Event::WindowWithUuid { uuid, .. } = event
            && !state.pending.contains(&uuid)
        {
            state.pending.push(uuid);
        }
    }
}

impl Dispatch<OrgKdePlasmaWindow, WindowIndex> for Lister {
    fn event(
        state: &mut Self,
        _: &OrgKdePlasmaWindow,
        event: org_kde_plasma_window::Event,
        index: &WindowIndex,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(window) = state.windows.get_mut(index.0) else {
            return;
        };
        match event {
            org_kde_plasma_window::Event::TitleChanged { title } => window.title = title,
            org_kde_plasma_window::Event::AppIdChanged { app_id } => window.app_id = app_id,
            org_kde_plasma_window::Event::PidChanged { pid } => window.pid = pid,
            org_kde_plasma_window::Event::StateChanged { flags } => window.state = flags,
            org_kde_plasma_window::Event::Geometry { width, height, .. } => {
                window.size = (width, height);
            }
            org_kde_plasma_window::Event::InitialState => window.done = true,
            org_kde_plasma_window::Event::Unmapped => window.gone = true,
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, OutputIndex> for Lister {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        index: &OutputIndex,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some((_, name, description)) = state.outputs.get_mut(index.0) else {
            return;
        };
        match event {
            wl_output::Event::Name { name: n } => *name = n,
            wl_output::Event::Description { description: d } => *description = d,
            _ => {}
        }
    }
}

/// What a running KWin screencast reports.
#[derive(Debug, Default)]
struct Cast {
    node: Option<u32>,
    failed: Option<String>,
    closed: bool,
    /// The output to stream, while it is looked for by name.
    output: Option<WlOutput>,
    want_output: Option<String>,
}

/// A started KWin screencast of one window or output, read through [`PwVideo`].
pub(crate) struct KwinGrabber {
    conn: Connection,
    queue: EventQueue<Cast>,
    cast: Cast,
    stream: ZkdeScreencastStreamUnstableV1,
    video: PwVideo,
    logged_first: bool,
    /// The last picture, converted, and the size it was fit to: KWin sends a window's
    /// picture only when it changes (damage), so a still window repeats it, as libwebrtc's
    /// portal capturer does.
    last: Option<(flaxative_video::VideoFrame, u32, u32)>,
}

impl std::fmt::Debug for KwinGrabber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KwinGrabber")
            .field("closed", &self.cast.closed)
            .finish_non_exhaustive()
    }
}

/// Which KWin source [`KwinGrabber::start`] streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KwinSource {
    Window(String),
    Output(String),
}

impl KwinSource {
    /// The source an id made by [`list`] names.
    pub(crate) fn parse(id: &str) -> Option<KwinSource> {
        if let Some(uuid) = id.strip_prefix(WINDOW_PREFIX) {
            return (!uuid.is_empty()).then(|| KwinSource::Window(uuid.to_owned()));
        }
        id.strip_prefix(SCREEN_PREFIX)
            .filter(|name| !name.is_empty())
            .map(|name| KwinSource::Output(name.to_owned()))
    }
}

impl KwinGrabber {
    /// Asks KWin to stream `source` and connects to its PipeWire node.
    pub(crate) fn start(source: &KwinSource) -> Result<Self, CaptureError> {
        let conn = Connection::connect_to_env()
            .map_err(|e| CaptureError::Unsupported(format!("no Wayland connection: {e}")))?;
        let (globals, mut queue) = registry_queue_init::<Cast>(&conn)
            .map_err(|e| CaptureError::Backend(format!("Wayland registry: {e}")))?;
        let qh = queue.handle();
        let screencast: ZkdeScreencastUnstableV1 = globals
            .bind(&qh, 1..=MAX_SCREENCAST, ())
            .map_err(|_| CaptureError::Unsupported("KWin's screencast is not granted".into()))?;
        let mut cast = Cast::default();
        let stream = match source {
            KwinSource::Window(uuid) => {
                screencast.stream_window(uuid.clone(), POINTER_EMBEDDED, &qh, ())
            }
            KwinSource::Output(name) => {
                cast.want_output = Some(name.clone());
                let outputs: Vec<(u32, u32)> = globals.contents().with_list(|list| {
                    list.iter()
                        .filter(|g| g.interface == WlOutput::interface().name)
                        .map(|g| (g.name, g.version))
                        .collect()
                });
                for (global, version) in outputs {
                    let _: WlOutput =
                        globals
                            .registry()
                            .bind(global, version.min(MAX_OUTPUT), &qh, ());
                }
                roundtrip(&mut queue, &mut cast)?;
                let output = cast
                    .output
                    .clone()
                    .ok_or_else(|| CaptureError::SourceNotFound(name.clone()))?;
                screencast.stream_output(&output, POINTER_EMBEDDED, &qh, ())
            }
        };
        let deadline = Instant::now() + ANSWER_TIMEOUT;
        while cast.node.is_none() && cast.failed.is_none() && !cast.closed {
            if Instant::now() >= deadline {
                stream.close();
                return Err(CaptureError::Backend(
                    "KWin did not start the stream".into(),
                ));
            }
            roundtrip(&mut queue, &mut cast)?;
        }
        if let Some(error) = cast.failed.take() {
            stream.close();
            let _ = conn.flush();
            return Err(match source {
                KwinSource::Window(_) => CaptureError::SourceNotFound(error),
                KwinSource::Output(_) => CaptureError::Backend(error),
            });
        }
        let Some(node) = cast.node else {
            return Err(CaptureError::SourceNotFound("the window closed".into()));
        };
        let video = match PwVideo::start(node) {
            Ok(video) => video,
            Err(error) => {
                stream.close();
                let _ = conn.flush();
                return Err(error);
            }
        };
        tracing::info!(
            kind = match source {
                KwinSource::Window(_) => "window",
                KwinSource::Output(_) => "screen",
            },
            "screen capture: KWin screencast started"
        );
        Ok(KwinGrabber {
            conn,
            queue,
            cast,
            stream,
            video,
            logged_first: false,
            last: None,
        })
    }

    /// Reads KWin's events without waiting.
    fn poll_wayland(&mut self) {
        let _ = self.conn.flush();
        if let Some(guard) = self.queue.prepare_read() {
            // libwayland reads with MSG_DONTWAIT: nothing to read is not an error to act on.
            let _ = guard.read();
        }
        let _ = self.queue.dispatch_pending(&mut self.cast);
    }
}

impl Grabber for KwinGrabber {
    fn grab(&mut self, max_width: u32, max_height: u32) -> Grab {
        self.poll_wayland();
        if self.cast.closed || self.video.has_ended() {
            return Grab::Permanent;
        }
        let Some(picture) = self.video.take() else {
            return match &self.last {
                Some((frame, w, h)) if (*w, *h) == (max_width, max_height) => {
                    Grab::Frame(frame.clone())
                }
                _ => Grab::Temporary,
            };
        };
        match bgra_to_i420_fit(
            picture.width,
            picture.height,
            picture.stride,
            &picture.data,
            max_width,
            max_height,
        ) {
            Some(frame) => {
                if !self.logged_first {
                    self.logged_first = true;
                    tracing::info!(
                        width = picture.width,
                        height = picture.height,
                        "screen capture: first frame from KWin"
                    );
                }
                self.last = Some((frame.clone(), max_width, max_height));
                Grab::Frame(frame)
            }
            None => Grab::Temporary,
        }
    }
}

impl Drop for KwinGrabber {
    fn drop(&mut self) {
        if !self.cast.closed {
            self.stream.close();
        }
        let _ = self.conn.flush();
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Cast {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZkdeScreencastUnstableV1, ()> for Cast {
    fn event(
        _: &mut Self,
        _: &ZkdeScreencastUnstableV1,
        _: zkde_screencast_unstable_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZkdeScreencastStreamUnstableV1, ()> for Cast {
    fn event(
        state: &mut Self,
        _: &ZkdeScreencastStreamUnstableV1,
        event: zkde_screencast_stream_unstable_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zkde_screencast_stream_unstable_v1::Event::Created { node } => state.node = Some(node),
            zkde_screencast_stream_unstable_v1::Event::Failed { error } => {
                state.failed = Some(error);
            }
            zkde_screencast_stream_unstable_v1::Event::Closed => {
                if !state.closed {
                    tracing::debug!("screen capture: KWin closed the stream");
                }
                state.closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, ()> for Cast {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && state.want_output.as_deref() == Some(name.as_str())
        {
            state.output = Some(output.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(uuid: &str, title: &str, pid: u32, state: u32) -> KwinWindow {
        KwinWindow {
            uuid: uuid.into(),
            title: title.into(),
            app_id: "org.example.app".into(),
            pid,
            state,
            size: (800, 600),
            done: true,
            gone: false,
        }
    }

    #[test]
    fn windows_offered_leave_out_own_panels_and_untitled() {
        let windows = vec![
            window("a", "Game", 10, state::FULLSCREEN | state::ACTIVE),
            window("b", "Flaxative", 99, 0),
            window("c", "Panel", 20, state::SKIP_TASKBAR),
            window("d", "  ", 30, 0),
            window("e", "No process", 0, 0),
            KwinWindow {
                gone: true,
                ..window("f", "Closed", 40, 0)
            },
            window("g", "Launcher", 10, state::MINIMIZED),
        ];
        let sources = window_sources(&windows, 99);
        let ids: Vec<&str> = sources.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["kwin-window:a", "kwin-window:g"]);
        assert_eq!(sources[0].pid, Some(10));
        assert_eq!(sources[0].kind, SourceKind::Window);
        assert_eq!(sources[0].app_name.as_deref(), Some("org.example.app"));
        assert!(sources[0].hints.fullscreen && sources[0].hints.active);
        assert_eq!(sources[0].hints.size, Some((800, 600)));
        assert!(sources[1].hints.minimized && !sources[1].hints.fullscreen);
    }

    #[test]
    fn the_forbid_switch_stops_the_probe() {
        assert!(forbidden(Some("1")));
        assert!(forbidden(Some("")));
        assert!(!forbidden(Some("0")));
        assert!(!forbidden(None));
    }

    #[test]
    fn source_ids_round_trip() {
        assert_eq!(
            KwinSource::parse("kwin-window:{1234-abcd}"),
            Some(KwinSource::Window("{1234-abcd}".into()))
        );
        assert_eq!(
            KwinSource::parse("kwin-screen:DP-1"),
            Some(KwinSource::Output("DP-1".into()))
        );
        assert_eq!(KwinSource::parse("kwin-window:"), None);
        assert_eq!(KwinSource::parse("window:12"), None);
    }
}
