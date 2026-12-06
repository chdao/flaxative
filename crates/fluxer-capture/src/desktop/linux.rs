//! The Linux side of the `desktop` backend (Screen share 4, *spikes §2*): the display session
//! decides everything. Wayland goes through the ScreenCast portal (`Generic`, one
//! [`SourceChoice::SystemPicker`]; libwebrtc's feature `glib-main-loop` runs the GLib loop
//! its D-Bus calls need); X11 lists screens and windows for the in-app picker, each window
//! with its owner's process id from the X-Resource extension (Game activity 15, [`window_pid`]).
//! On KDE Plasma (KWin 6.8 and later), where KWin grants this process its window list and
//! screencast protocols, Wayland lists screens and windows for the in-app picker too, each
//! window with its process id, and captures them without the portal ([`kwin`]).

use std::sync::Arc;

use super::kwin::{self, KwinGrabber, KwinSource};
use super::rtc::{RtcGrabber, find_source, new_capturer};
use super::{DesktopScreenCapturer, Grabber, parse_source_id, screen_id, window_id};
use crate::error::CaptureError;
use crate::screen::CaptureCapabilities;
use crate::source::{CaptureSource, SourceChoice, SourceKind, WindowHints};

/// The display session the process runs in, which decides how capture works.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisplaySession {
    /// A Wayland session: the ScreenCast portal picks the source.
    Wayland,
    /// An X11 session: screens and windows are listed and captured directly.
    X11,
}

impl DisplaySession {
    /// The session described by these environment variables, as libwebrtc decides it
    /// (`DesktopCapturer::IsRunningUnderWayland`): Wayland when `XDG_SESSION_TYPE` is
    /// `wayland` and `WAYLAND_DISPLAY` is set, else X11 when `DISPLAY` is set, else none.
    pub fn detect(env: impl Fn(&str) -> Option<String>) -> Option<DisplaySession> {
        let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
        let wayland_type = env("XDG_SESSION_TYPE").is_some_and(|t| t.starts_with("wayland"));
        if wayland_type && set("WAYLAND_DISPLAY") {
            Some(DisplaySession::Wayland)
        } else if set("DISPLAY") {
            Some(DisplaySession::X11)
        } else {
            None
        }
    }
}

impl DesktopScreenCapturer {
    /// A capturer for the process's display session; [`CaptureError::Unsupported`] without
    /// one (no `WAYLAND_DISPLAY` or `DISPLAY`, as in a CI container).
    pub fn new() -> Result<Self, CaptureError> {
        Self::with_env(|name| std::env::var(name).ok())
    }

    /// [`DesktopScreenCapturer::new`] with the session read from `env` instead of the
    /// process environment (tests). libwebrtc itself still reads the real environment.
    pub fn with_env(env: impl Fn(&str) -> Option<String>) -> Result<Self, CaptureError> {
        let session = DisplaySession::detect(env)
            .ok_or_else(|| CaptureError::Unsupported("no Wayland or X11 display session".into()))?;
        let kwin = Arc::new(std::sync::OnceLock::new());
        let list_kwin = Arc::clone(&kwin);
        let open_kwin = Arc::clone(&kwin);
        let mut capturer = Self::with_backend(
            CaptureCapabilities {
                // On Wayland: only with KWin's protocols ([`Self::capabilities`]).
                in_app_picker: session == DisplaySession::X11,
                // Window sources carry a pid on X11 (XRes) and with KWin, and PipeWire
                // captures one application's sound (`pipewire_audio`): a window share sends
                // its application's sound by default.
                window_audio: true,
            },
            Arc::new(move || {
                if session == DisplaySession::Wayland && *list_kwin.get_or_init(kwin::probe) {
                    return kwin::list();
                }
                Ok(list(session))
            }),
            Arc::new(move |choice: &SourceChoice| {
                if session == DisplaySession::Wayland
                    && let SourceChoice::Source(id) = choice
                    && let Some(source) = KwinSource::parse(id)
                    && *open_kwin.get_or_init(kwin::probe)
                {
                    return Ok(Box::new(KwinGrabber::start(&source)?) as Box<dyn Grabber>);
                }
                open(session, choice)
            }),
        );
        capturer.display = Some(session);
        capturer.kwin = kwin;
        Ok(capturer)
    }

    /// Wayland: whether KWin grants its window list and screencast to this process, asked
    /// once ([`kwin::probe`]); always `false` elsewhere.
    pub(crate) fn kwin_granted(&self) -> bool {
        self.display == Some(DisplaySession::Wayland) && *self.kwin.get_or_init(kwin::probe)
    }

    /// The display session this capturer works in; `None` only for a capturer over a
    /// scripted backend (the unit tests).
    pub fn session(&self) -> Option<DisplaySession> {
        self.display
    }
}

/// Wayland: nothing (the portal picks). X11: screens (titled by output, "Screen n" when
/// libwebrtc gives no name), then windows ("Window n" when untitled), each with its owner's
/// process id where the X server tells it ([`window_pid`], [`x11_window_facts`]); libwebrtc gives no
/// application name for a window.
fn list(session: DisplaySession) -> Vec<CaptureSource> {
    match session {
        DisplaySession::Wayland => Vec::new(),
        DisplaySession::X11 => {
            let mut sources = list_kind(SourceKind::Screen);
            let mut windows = list_kind(SourceKind::Window);
            let raw: Vec<Option<u32>> = windows
                .iter()
                .map(|w| super::parse_source_id(&w.id).and_then(|(_, raw)| u32::try_from(raw).ok()))
                .collect();
            for (window, (xres, hints)) in windows.iter_mut().zip(x11_window_facts(&raw)) {
                window.pid = window_pid(xres);
                window.hints = hints;
            }
            sources.extend(windows);
            sources
        }
    }
}

fn list_kind(kind: SourceKind) -> Vec<CaptureSource> {
    let Ok(capturer) = new_capturer(kind) else {
        return Vec::new();
    };
    capturer
        .get_source_list()
        .into_iter()
        .enumerate()
        .map(|(n, source)| {
            let title = source.title();
            let (id, title) = match (kind, title.trim().is_empty()) {
                (SourceKind::Screen, true) => (screen_id(source.id()), format!("Screen {}", n + 1)),
                (SourceKind::Screen, false) => (screen_id(source.id()), title),
                (_, true) => (window_id(source.id()), format!("Window {}", n + 1)),
                (_, false) => (window_id(source.id()), title),
            };
            CaptureSource {
                id,
                kind,
                title,
                app_name: None,
                pid: None,
                thumbnail: None,
                hints: Default::default(),
            }
        })
        .collect()
}

/// The process id of an X11 window source, from the X-Resource extension's `LocalClientPID`
/// for the window's client (`xres`; Game activity 15, *activity spikes §3*).
///
/// The X server answers it from the client connection's peer credentials, which the kernel
/// translates into the server's process-id namespace: the host's id, also for a game in a
/// Flatpak or other pid namespace. `_NET_WM_PID` is never used: the client writes it itself,
/// and inside a namespace it is that namespace's id, which on the host is another process.
/// No answer (no extension, an error) or 0 (an X server that cannot see the client, as a
/// nested XWayland in a sandbox) is `None`: quick share then opens the picker rather than
/// guess a window.
pub fn window_pid(xres: Option<u32>) -> Option<u32> {
    xres.filter(|&pid| pid != 0)
}

/// For each of these X11 window ids (`None` for an id that is not one), in order: XRes
/// `LocalClientPID` and the window's state hints ([`x11_hints`]: its size, and from
/// `_NET_WM_STATE` and `_NET_ACTIVE_WINDOW` whether it is fullscreen, hidden or active),
/// asked on one short-lived connection to the session's display (`DISPLAY`, which libwebrtc
/// lists from too). The process ids are all `None` when the X-Resource extension (version
/// 1.2) is missing; everything is unknown without a display. Logs no window or process id.
fn x11_window_facts(windows: &[Option<u32>]) -> Vec<(Option<u32>, WindowHints)> {
    use x11rb::connection::{Connection as _, RequestConnection};
    use x11rb::protocol::res::{self, ClientIdMask, ClientIdSpec, ConnectionExt as _};
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

    let none = || vec![(None, WindowHints::default()); windows.len()];
    if windows.iter().all(Option::is_none) {
        return none();
    }
    let Ok((conn, screen)) = x11rb::connect(None) else {
        tracing::debug!("screen capture: no X connection for window process ids");
        return none();
    };
    let root = conn.setup().roots.get(screen).map(|s| s.root);
    let has_xres = conn
        .extension_information(res::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_some();
    let xres = has_xres
        && conn
            .res_query_version(1, 2)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|v| (v.server_major, v.server_minor) >= (1, 2));
    if !xres {
        tracing::debug!("screen capture: no X-Resource 1.2, windows carry no process id");
    }
    let atom = |name: &[u8]| {
        conn.intern_atom(true, name)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.atom)
            .filter(|atom| *atom != 0)
    };
    let atoms = X11Atoms {
        state: atom(b"_NET_WM_STATE"),
        fullscreen: atom(b"_NET_WM_STATE_FULLSCREEN"),
        hidden: atom(b"_NET_WM_STATE_HIDDEN"),
    };
    let active = root
        .zip(atom(b"_NET_ACTIVE_WINDOW"))
        .and_then(|(root, prop)| {
            let reply = conn
                .get_property(false, root, prop, AtomEnum::WINDOW, 0, 1)
                .ok()?
                .reply()
                .ok()?;
            reply.value32()?.next()
        });
    // Every request first, then the replies: one round trip for the whole list.
    let cookies: Vec<_> = windows
        .iter()
        .map(|window| {
            let window = (*window)?;
            let pid = xres
                .then(|| {
                    conn.res_query_client_ids(&[ClientIdSpec {
                        client: window,
                        mask: ClientIdMask::LOCAL_CLIENT_PID,
                    }])
                    .ok()
                })
                .flatten();
            let geometry = conn.get_geometry(window).ok();
            let state = atoms.state.and_then(|prop| {
                conn.get_property(false, window, prop, AtomEnum::ATOM, 0, 32)
                    .ok()
            });
            Some((window, pid, geometry, state))
        })
        .collect();
    cookies
        .into_iter()
        .map(|cookie| {
            let Some((window, pid, geometry, state)) = cookie else {
                return (None, WindowHints::default());
            };
            let pid = pid.and_then(|cookie| {
                let reply = cookie.reply().ok()?;
                reply
                    .ids
                    .into_iter()
                    .find(|id| id.spec.mask == ClientIdMask::LOCAL_CLIENT_PID)
                    .and_then(|id| id.value.first().copied())
            });
            let size = geometry
                .and_then(|cookie| cookie.reply().ok())
                .map(|g| (u32::from(g.width), u32::from(g.height)));
            let states: Vec<u32> = state
                .and_then(|cookie| cookie.reply().ok())
                .and_then(|reply| reply.value32().map(Iterator::collect))
                .unwrap_or_default();
            (
                pid,
                x11_hints(size, &states, &atoms, active == Some(window)),
            )
        })
        .collect()
}

/// The atoms [`x11_hints`] reads `_NET_WM_STATE` with (`None` where the server has none).
#[derive(Clone, Copy, Debug, Default)]
struct X11Atoms {
    state: Option<u32>,
    fullscreen: Option<u32>,
    hidden: Option<u32>,
}

/// A window's hints from its size, its `_NET_WM_STATE` atoms and whether it is the
/// `_NET_ACTIVE_WINDOW` (EWMH: `_NET_WM_STATE_HIDDEN` is a minimized window).
fn x11_hints(
    size: Option<(u32, u32)>,
    states: &[u32],
    atoms: &X11Atoms,
    active: bool,
) -> WindowHints {
    let has = |atom: Option<u32>| atom.is_some_and(|atom| states.contains(&atom));
    WindowHints {
        size: size.filter(|(w, h)| *w > 0 && *h > 0),
        fullscreen: has(atoms.fullscreen),
        minimized: has(atoms.hidden),
        active,
    }
}

/// Opens a capture on the calling thread: the portal on Wayland, a listed source on X11.
fn open(session: DisplaySession, choice: &SourceChoice) -> Result<Box<dyn Grabber>, CaptureError> {
    let grabber = match (session, choice) {
        (DisplaySession::Wayland, SourceChoice::SystemPicker) => {
            choose_portal_buffers();
            // The portal's PipeWire frames are rewritten behind our back (#589).
            RtcGrabber::start(new_capturer(SourceKind::SystemPicker)?, None, true)
        }
        (DisplaySession::X11, SourceChoice::SystemPicker) => {
            return Err(CaptureError::Unsupported(
                "X11 has no system picker; choose a listed source".into(),
            ));
        }
        (DisplaySession::Wayland, SourceChoice::Source(id)) => {
            return Err(CaptureError::SourceNotFound(id.clone()));
        }
        (DisplaySession::X11, SourceChoice::Source(id)) => {
            let (kind, raw) =
                parse_source_id(id).ok_or_else(|| CaptureError::SourceNotFound(id.clone()))?;
            let capturer = new_capturer(kind)?;
            let source = find_source(&capturer, raw, id)?;
            RtcGrabber::start(capturer, Some(source), false)
        }
    };
    Ok(Box::new(grabber))
}

/// `FLUXER_CAPTURE_DMABUF=1` or `0` forces DMA-BUF or MemFd portal buffers: an A/B switch for
/// diagnosing #589 in a real session, not a setting.
const DMABUF_ENV: &str = "FLUXER_CAPTURE_DMABUF";

/// The kernel module of the NVIDIA driver's display side: loaded wherever a Wayland compositor
/// draws with the NVIDIA driver.
const NVIDIA_DRM_MODULE: &str = "/sys/module/nvidia_drm";

/// Whether the portal's PipeWire stream may hand libwebrtc DMA-BUFs (#589, the black band).
///
/// libwebrtc reads a DMA-BUF (EGL import, `glReadPixels`) as soon as PipeWire hands it over,
/// and negotiates no `SPA_META_SyncTimeline`, so the compositor queues the buffer without
/// waiting for its GPU (KWin: `ScreenCastStream::record` queues right after `render`, the
/// render's sync file reaches only a SyncTimeline consumer) and relies on implicit sync, which
/// the NVIDIA driver does not give. The capture then reads a frame the compositor is still
/// drawing: black where it cleared and has not painted yet. With MemFd buffers the compositor
/// reads its picture back itself once drawn, and libwebrtc copies finished pixels. Measured
/// with `tools/capture-consistency/run.sh --dmabuf` and `DMABUF_SOURCE_SYNC=none` on an
/// RTX 5090: DMA-BUFs gave 127 frames of 601 with black rows, MemFd none.
///
/// `forced` is [`DMABUF_ENV`]; otherwise MemFd while the NVIDIA driver is loaded, and DMA-BUF
/// (libwebrtc's default) elsewhere: Mesa's drivers give implicit sync.
pub(crate) fn portal_dmabuf(forced: Option<&str>, nvidia_driver: bool) -> bool {
    match forced {
        Some("1") => true,
        Some("0") => false,
        _ => !nvidia_driver,
    }
}

/// Sets libwebrtc's portal capturer to DMA-BUF or MemFd ([`portal_dmabuf`]) before one is made,
/// and logs which.
fn choose_portal_buffers() {
    let forced = std::env::var(DMABUF_ENV).ok();
    let nvidia_driver = std::path::Path::new(NVIDIA_DRM_MODULE).exists();
    let dmabuf = portal_dmabuf(forced.as_deref(), nvidia_driver);
    webrtc_sys::pipewire_capture::ffi::set_pipewire_dmabuf(dmabuf);
    tracing::info!(
        buffers = if dmabuf { "DMA-BUF or MemFd" } else { "MemFd" },
        nvidia_driver,
        forced = forced.as_deref().unwrap_or(""),
        "screen capture: PipeWire buffers the portal stream accepts (#589)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_facts_of_no_windows_connect_to_nothing() {
        // Nothing to ask: no connection is made (no window ids, or none that is an X id).
        assert!(x11_window_facts(&[]).is_empty());
        assert_eq!(
            x11_window_facts(&[None, None]),
            vec![(None, WindowHints::default()); 2]
        );
    }

    #[test]
    fn x11_hints_read_ewmh_state() {
        let atoms = X11Atoms {
            state: Some(1),
            fullscreen: Some(10),
            hidden: Some(11),
        };
        let hints = x11_hints(Some((1920, 1080)), &[5, 10], &atoms, true);
        assert_eq!(
            hints,
            WindowHints {
                size: Some((1920, 1080)),
                fullscreen: true,
                minimized: false,
                active: true,
            }
        );
        let hidden = x11_hints(Some((0, 10)), &[11], &atoms, false);
        assert!(hidden.minimized && !hidden.fullscreen && hidden.size.is_none());
        // A server without the atoms: nothing is known.
        assert_eq!(
            x11_hints(None, &[10, 11], &X11Atoms::default(), false),
            WindowHints::default()
        );
    }

    #[test]
    fn portal_buffers_are_memfd_on_the_nvidia_driver() {
        // #589: no implicit sync on NVIDIA, so no DMA-BUF.
        assert!(!portal_dmabuf(None, true));
        assert!(portal_dmabuf(None, false));
        // The A/B switch wins either way; anything else is ignored.
        assert!(portal_dmabuf(Some("1"), true));
        assert!(!portal_dmabuf(Some("0"), false));
        assert!(!portal_dmabuf(Some("yes"), true));
        assert!(portal_dmabuf(Some(""), false));
    }

    #[test]
    fn detect_session_follows_libwebrtc() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                vars.iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert_eq!(DisplaySession::detect(env(&[])), None);
        assert_eq!(
            DisplaySession::detect(env(&[
                ("XDG_SESSION_TYPE", "wayland"),
                ("WAYLAND_DISPLAY", "wayland-1"),
                ("DISPLAY", ":0"),
            ])),
            Some(DisplaySession::Wayland)
        );
        assert_eq!(
            DisplaySession::detect(env(&[("WAYLAND_DISPLAY", "wayland-1"), ("DISPLAY", ":0")])),
            Some(DisplaySession::X11)
        );
        assert_eq!(
            DisplaySession::detect(env(&[("XDG_SESSION_TYPE", "wayland")])),
            None
        );
    }
}
