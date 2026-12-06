//! The `desktop` backend: screen and window capture through libwebrtc's `DesktopCapturer`
//! on Linux and Windows (Screen share spec §7.1; findings in *spikes §2* and *§3*).
//!
//! This module is the part every OS shares, written once and unit tested on both with
//! scripted [`Grabber`]s:
//!
//! - [`DesktopScreenCapturer`] over an OS's [`Lister`] and [`Opener`]: one capture thread per
//!   session, which opens the source, pulls a frame at the target rate ([`Pacer`]), and
//!   reports `Started` (again whenever the size changes), `Stalled` (no new frame for 3 s
//!   after the first) and `Resumed`, and `Ended` once.
//! - BGRA → I420 at the target size with libyuv ([`bgra_to_i420_fit`]): odd frames cropped to
//!   even dimensions, scaled down to fit (never up), keeping the aspect.
//! - Picker thumbnails: one frame per source, fit to 480×270.
//!
//! The OS parts sit in their own submodules:
//!
//! - `rtc`: libwebrtc's capturer as a [`Grabber`] (the same calls on both OSes), and on
//!   Linux [`initialize_pipewire`], the one place libwebrtc's PipeWire stubs are filled.
//! - `linux` (Screen share 4): [`DisplaySession`]; Wayland through the ScreenCast portal
//!   (one [`SourceChoice::SystemPicker`], no in-app picker), X11 screen and window lists.
//! - `win` (Screen share 5): WGC/DXGI screens and windows, window owners' pids and names,
//!   this process's windows left out, the capture thread's Win32 message queue.
//!
//! libwebrtc types stay inside this module (Screen share plan, Global Constraints).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flaxative_video::VideoFrame;
use flaxative_video::check::{FrameCheck, StreamCheck, StreamReport};
use libwebrtc::native::yuv_helper;
use libwebrtc::video_frame::I420Buffer;

use crate::error::CaptureError;
use crate::screen::{
    CaptureCapabilities, CaptureOutput, CaptureSink, EndReason, Pacer, STALL_AFTER, ScreenCapturer,
    StallDetector,
};
use crate::source::{
    CaptureSource, CaptureTarget, SourceChoice, SourceKind, THUMBNAIL_HEIGHT, THUMBNAIL_WIDTH,
};

#[cfg(target_os = "linux")]
pub mod kwin;
#[cfg(target_os = "linux")]
mod linux;
pub mod probe;
#[cfg(target_os = "linux")]
mod pw_video;
mod rtc;
#[cfg(windows)]
pub(crate) mod win;

#[cfg(target_os = "linux")]
pub use linux::DisplaySession;
#[cfg(target_os = "linux")]
pub use linux::window_pid;
#[cfg(target_os = "linux")]
pub use rtc::initialize_pipewire;

/// A session on a listed source that has not delivered a single frame after this long is
/// ended (`Error`, then `Ended(SourceClosed)`): `Started` must come first, so a source that
/// never starts cannot be reported `Stalled`. Not for [`SourceChoice::SystemPicker`]: the
/// portal's picker may stay open as long as the person likes.
pub(crate) const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a thumbnail waits for a source's first frame (WGC needs a frame or two).
const THUMBNAIL_WAIT: Duration = Duration::from_millis(500);

/// How many sources get their thumbnail captured at once, each on its own short-lived
/// thread. Windows: four, since each WGC session may wait up to [`THUMBNAIL_WAIT`] for its
/// first frame. Linux (X11): one at a time; X11 delivers on the first pull, the whole list
/// took 55–75 ms serially (*spikes §2.3*), and it keeps Xlib, whose process has not called
/// `XInitThreads`, to one capturer at a time.
const THUMBNAIL_PARALLELISM: usize = if cfg!(windows) { 4 } else { 1 };

/// The longest the capture thread sleeps between looks at its commands and, on Windows, its
/// message queue, so `stop` returns promptly at low frame rates.
const IDLE_TICK: Duration = Duration::from_millis(10);

/// What one pull of a capturer gave.
#[derive(Debug)]
pub(crate) enum Grab {
    /// A frame, already I420 at the size asked for.
    Frame(VideoFrame),
    /// No frame this time: libwebrtc's temporary error, no new frame yet, the portal's
    /// picker still open, or a malformed frame.
    Temporary,
    /// The source cannot go on (libwebrtc's permanent error): window closed, screen
    /// unplugged, portal session ended or its picker cancelled, capture refused.
    Permanent,
}

/// One running native capture of one source, owned by the thread that opened it.
pub(crate) trait Grabber {
    /// Pulls one frame, scaled to fit `max_width` × `max_height`.
    fn grab(&mut self, max_width: u32, max_height: u32) -> Grab;

    /// Called between grabs on the capture thread: work the OS needs on that thread (the
    /// Windows message queue).
    fn idle(&mut self) {}
}

/// Opens a [`Grabber`] on the calling thread (a session's capture thread or a thumbnail
/// worker).
pub(crate) type Opener =
    Arc<dyn Fn(&SourceChoice) -> Result<Box<dyn Grabber>, CaptureError> + Send + Sync>;

/// Lists the sources, without thumbnails.
pub(crate) type Lister = Arc<dyn Fn() -> Result<Vec<CaptureSource>, CaptureError> + Send + Sync>;

/// The id of a screen in [`CaptureSource::id`]: `screen:<libwebrtc id>`.
pub(crate) fn screen_id(raw: u64) -> String {
    format!("screen:{raw}")
}

/// The id of a window in [`CaptureSource::id`]: `window:<libwebrtc id>` (the X11 window id,
/// the `HWND` on Windows). libwebrtc numbers screens and windows separately.
pub(crate) fn window_id(raw: u64) -> String {
    format!("window:{raw}")
}

/// Reads an id made by [`screen_id`] or [`window_id`].
pub(crate) fn parse_source_id(id: &str) -> Option<(SourceKind, u64)> {
    let (kind, raw) = id.split_once(':')?;
    let kind = match kind {
        "screen" => SourceKind::Screen,
        "window" => SourceKind::Window,
        _ => return None,
    };
    Some((kind, raw.parse().ok()?))
}

/// The largest even size with the aspect of `width` × `height` that fits in `max_w` ×
/// `max_h` and in the source itself (never upscaled), at least 2 × 2.
fn fit_even(width: u32, height: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (w, h) = (u64::from(width.max(1)), u64::from(height.max(1)));
    let (mw, mh) = (u64::from(max_w.min(width)), u64::from(max_h.min(height)));
    let (dw, dh) = if w * mh >= h * mw {
        (mw, h * mw / w)
    } else {
        (w * mh / h, mh)
    };
    let even = |n: u64| ((n & !1).max(2)) as u32;
    (even(dw), even(dh))
}

/// A BGRA frame (libyuv's ARGB, what `DesktopCapturer` delivers on every OS) of `width` ×
/// `height` with rows `stride` bytes apart, to a tightly packed I420 [`VideoFrame`], through
/// libyuv: an odd last column or row is cropped (what 4:2:0 encoders need, without
/// resampling), then the frame is scaled down to fit `max_w` × `max_h` ([`fit_even`]).
/// `None` when the buffer does not hold the frame or it is smaller than 2 × 2.
fn bgra_to_i420_fit(
    width: u32,
    height: u32,
    stride: u32,
    data: &[u8],
    max_w: u32,
    max_h: u32,
) -> Option<VideoFrame> {
    let needed = u64::from(stride) * u64::from(height);
    if u64::from(stride) < u64::from(width) * 4
        || (data.len() as u64) < needed
        || i32::try_from(width).is_err()
        || i32::try_from(height).is_err()
    {
        return None;
    }
    let (width, height) = (width & !1, height & !1);
    if width == 0 || height == 0 {
        return None;
    }
    let mut full = I420Buffer::new(width, height);
    let (sy, su, sv) = full.strides();
    {
        let (y, u, v) = full.data_mut();
        yuv_helper::argb_to_i420(
            data,
            stride,
            y,
            sy,
            u,
            su,
            v,
            sv,
            width as i32,
            height as i32,
        );
    }
    let (dw, dh) = fit_even(width, height, max_w, max_h);
    let scaled;
    let buffer = if (dw, dh) == (width, height) {
        &full
    } else {
        scaled = full.scale(dw as i32, dh as i32);
        &scaled
    };
    let (sy, su, sv) = buffer.strides();
    let (y, u, v) = buffer.data();
    let (cw, ch) = (dw.div_ceil(2) as usize, dh.div_ceil(2) as usize);
    let pack = |plane: &[u8], stride: u32, w: usize, h: usize| -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h);
        for row in plane.chunks(stride as usize).take(h) {
            out.extend_from_slice(&row[..w.min(row.len())]);
        }
        out
    };
    let frame = VideoFrame::i420(
        dw,
        dh,
        0,
        pack(y, sy, dw as usize, dh as usize),
        pack(u, su, cw, ch),
        pack(v, sv, cw, ch),
    );
    frame.validate().is_ok().then_some(frame)
}

/// Copies `data` into `copy` (reusing its allocation) and tells whether the copy is one
/// picture: after copying, the bytes are compared with `data` again, and `false` means they
/// differ because something wrote into `data` while it was copied (libwebrtc's PipeWire
/// thread, see `rtc`'s module docs, #589).
///
/// The comparison finds every write that changed a byte between the copy of that byte and
/// the comparison, which is every write that leaves the copy mixed, unless the writer is
/// behind the copy and still behind the comparison when it ends (a writer that stalls in the
/// middle of the frame: descheduled, or waiting for the GPU). `rtc::pull_stable`'s second
/// look catches that one. `data` is foreign memory the writer does not synchronise with;
/// both passes are plain byte reads.
pub(crate) fn stable_copy(data: &[u8], copy: &mut Vec<u8>) -> bool {
    copy.clear();
    copy.extend_from_slice(data);
    copy.as_slice() == data
}

/// Captures one thumbnail per source, [`THUMBNAIL_PARALLELISM`] sources at a time, each on
/// its own short-lived thread (a WGC capture belongs to the thread that made it). A source
/// that gives no frame within [`THUMBNAIL_WAIT`] gets none.
fn capture_thumbnails(open: &Opener, sources: &mut [CaptureSource]) {
    for chunk in sources.chunks_mut(THUMBNAIL_PARALLELISM) {
        std::thread::scope(|scope| {
            for source in chunk.iter_mut() {
                let open = open.clone();
                scope.spawn(move || {
                    source.thumbnail = thumbnail(&open, &SourceChoice::Source(source.id.clone()));
                });
            }
        });
    }
}

/// One frame of `choice`, fit to the thumbnail size.
fn thumbnail(open: &Opener, choice: &SourceChoice) -> Option<VideoFrame> {
    let mut grabber = open(choice).ok()?;
    let deadline = Instant::now() + THUMBNAIL_WAIT;
    loop {
        match grabber.grab(THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT) {
            Grab::Frame(frame) => return Some(frame),
            Grab::Permanent => return None,
            Grab::Temporary if Instant::now() >= deadline => return None,
            Grab::Temporary => {
                grabber.idle();
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

/// What the owner tells a session's thread.
#[derive(Debug)]
enum Command {
    Switch(SourceChoice),
    Update(CaptureTarget),
    Stop,
}

/// How long a session waits for its source's first frame and for a frame after that before
/// it reports the source stalled. The tests shorten them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timeouts {
    pub(crate) first_frame: Duration,
    pub(crate) stall: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            first_frame: FIRST_FRAME_TIMEOUT,
            stall: STALL_AFTER,
        }
    }
}

/// A running capture thread.
struct Session {
    commands: mpsc::Sender<Command>,
    /// Set by the thread before it delivers `Ended`: from then on the session is over even
    /// though the thread may still be running (finishing the sink call, dropping the sink).
    ended: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// Screen and window capture through libwebrtc's `DesktopCapturer`. See the module docs; the
/// constructors are per OS (`new`, and `with_env` on Linux).
pub struct DesktopScreenCapturer {
    capabilities: CaptureCapabilities,
    list: Lister,
    open: Opener,
    timeouts: Timeouts,
    session: Option<Session>,
    /// The display session it was made for (`None` over a scripted backend).
    #[cfg(target_os = "linux")]
    display: Option<DisplaySession>,
    /// Wayland: whether KWin grants its window list and screencast ([`kwin::probe`]),
    /// asked the first time it matters (not when the capturer is made).
    #[cfg(target_os = "linux")]
    kwin: Arc<std::sync::OnceLock<bool>>,
}

impl std::fmt::Debug for DesktopScreenCapturer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopScreenCapturer")
            .field("capabilities", &self.capabilities)
            .field("running", &self.session.is_some())
            .finish_non_exhaustive()
    }
}

impl DesktopScreenCapturer {
    /// A capturer over any lister and opener; the OS constructors and the tests use it.
    pub(crate) fn with_backend(
        capabilities: CaptureCapabilities,
        list: Lister,
        open: Opener,
    ) -> Self {
        DesktopScreenCapturer {
            capabilities,
            list,
            open,
            timeouts: Timeouts::default(),
            session: None,
            #[cfg(target_os = "linux")]
            display: None,
            #[cfg(target_os = "linux")]
            kwin: Arc::new(std::sync::OnceLock::new()),
        }
    }

    /// Forgets a session that ended by itself. A session that has sent (or is sending)
    /// `Ended` counts as ended: a caller that got `Ended` may start again at once. Joining
    /// it waits only for the thread to return from that last sink call and drop the sink.
    fn reap(&mut self) {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.ended.load(Ordering::Acquire) || s.thread.is_finished())
            && let Some(session) = self.session.take()
        {
            let _ = session.thread.join();
        }
    }

    fn send(&mut self, command: Command) {
        self.reap();
        if let Some(session) = &self.session {
            let _ = session.commands.send(command);
        }
    }
}

impl ScreenCapturer for DesktopScreenCapturer {
    fn capabilities(&self) -> CaptureCapabilities {
        #[cfg(target_os = "linux")]
        if self.display == Some(DisplaySession::Wayland) {
            return CaptureCapabilities {
                in_app_picker: self.kwin_granted(),
                ..self.capabilities
            };
        }
        self.capabilities
    }

    fn list_sources(&mut self, thumbnails: bool) -> Result<Vec<CaptureSource>, CaptureError> {
        let mut sources = (self.list)()?;
        if thumbnails {
            capture_thumbnails(&self.open, &mut sources);
        }
        Ok(sources)
    }

    fn start(
        &mut self,
        source: &SourceChoice,
        target: CaptureTarget,
        sink: CaptureSink,
    ) -> Result<(), CaptureError> {
        self.reap();
        if self.session.is_some() {
            return Err(CaptureError::AlreadyStarted);
        }
        let (commands, inbox) = mpsc::channel();
        let (opened_tx, opened_rx) = mpsc::sync_channel(1);
        let open = self.open.clone();
        let choice = source.clone();
        let timeouts = self.timeouts;
        let ended = Arc::new(AtomicBool::new(false));
        let ended_flag = ended.clone();
        let thread = std::thread::Builder::new()
            .name("desktop-capture".into())
            .spawn(move || {
                // libwebrtc capturers live and die on the thread that pulls their frames.
                let grabber = match open(&choice) {
                    Ok(grabber) => {
                        let _ = opened_tx.send(Ok(()));
                        grabber
                    }
                    Err(e) => {
                        let _ = opened_tx.send(Err(e));
                        return;
                    }
                };
                capture_loop(
                    grabber,
                    choice,
                    &open,
                    target,
                    timeouts,
                    inbox,
                    sink,
                    &ended_flag,
                );
            })
            .map_err(|e| CaptureError::Backend(e.to_string()))?;
        match opened_rx.recv() {
            Ok(Ok(())) => {
                self.session = Some(Session {
                    commands,
                    ended,
                    thread,
                });
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(CaptureError::Backend("the capture thread died".into()))
            }
        }
    }

    fn switch(&mut self, source: &SourceChoice) {
        self.send(Command::Switch(source.clone()));
    }

    fn update(&mut self, target: CaptureTarget) {
        self.send(Command::Update(target));
    }

    fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            let _ = session.commands.send(Command::Stop);
            // A panic in the sink ends that session only.
            let _ = session.thread.join();
        }
    }
}

impl Drop for DesktopScreenCapturer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A session's capture thread: pulls `grabber` at `target.fps` until [`Command::Stop`], the
/// owner going away, or the source failing (reported as `Ended`, after `ended` is set).
/// `open` makes the grabber of a [`Command::Switch`].
#[allow(clippy::too_many_arguments)]
fn capture_loop(
    mut grabber: Box<dyn Grabber>,
    mut choice: SourceChoice,
    open: &Opener,
    mut target: CaptureTarget,
    timeouts: Timeouts,
    inbox: mpsc::Receiver<Command>,
    mut sink: CaptureSink,
    ended: &AtomicBool,
) {
    // Marks the session over before its owner can see `Ended`, so `start` right after
    // `Ended` is never `AlreadyStarted` (the thread still has to return and drop the sink).
    let end = |sink: &mut CaptureSink, reason: EndReason| {
        ended.store(true, Ordering::Release);
        sink(CaptureOutput::Ended(reason));
    };
    let began = Instant::now();
    let mut pacer = Pacer::new(target.fps, began);
    // Armed by the first frame: before it the portal's picker may still be open.
    let mut stall: Option<StallDetector> = None;
    // The size of the last `Started`; `None` until the first frame.
    let mut size: Option<(u32, u32)> = None;
    // `FLUXER_FRAME_CHECK=1` (#589): the sender's side of the black-top-strip and splice
    // counters, on the frames as converted (what the session and the encoder get).
    let mut check = FrameCheck::enabled().then(StreamCheck::default);
    loop {
        let wait = pacer
            .deadline()
            .saturating_duration_since(Instant::now())
            .min(IDLE_TICK);
        match inbox.recv_timeout(wait) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Command::Switch(new)) => match open(&new) {
                Ok(next) => {
                    grabber = next;
                    choice = new;
                }
                Err(e) => sink(CaptureOutput::Error(e.to_string())),
            },
            Ok(Command::Update(new)) => {
                if new.fps != target.fps {
                    pacer.set_fps(new.fps);
                }
                target = new;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        grabber.idle();
        let now = Instant::now();
        if !pacer.tick(now) {
            continue;
        }
        match grabber.grab(target.max_width, target.max_height) {
            Grab::Frame(mut frame) => {
                match stall.as_mut() {
                    Some(detector) => {
                        if let Some(out) = detector.frame(now) {
                            sink(out);
                        }
                    }
                    None => stall = Some(StallDetector::new(timeouts.stall, now)),
                }
                if size != Some((frame.width, frame.height)) {
                    size = Some((frame.width, frame.height));
                    sink(CaptureOutput::Started {
                        width: frame.width,
                        height: frame.height,
                    });
                }
                frame.timestamp_us =
                    i64::try_from(now.duration_since(began).as_micros()).unwrap_or(i64::MAX);
                if let Some(check) = check.as_mut() {
                    log_frame_check(check, &frame);
                }
                sink(CaptureOutput::Frame(frame));
            }
            Grab::Temporary => match (&stall, &choice) {
                (Some(_), _) => {
                    if let Some(out) = stall.as_mut().and_then(|d| d.poll(now)) {
                        sink(out);
                    }
                }
                // The portal's picker: open as long as the person likes.
                (None, SourceChoice::SystemPicker) => {}
                (None, SourceChoice::Source(_)) => {
                    if now.duration_since(began) >= timeouts.first_frame {
                        sink(CaptureOutput::Error(
                            "the source delivered no frame".to_string(),
                        ));
                        end(&mut sink, EndReason::SourceClosed);
                        return;
                    }
                }
            },
            Grab::Permanent => {
                let reason = match (&choice, size) {
                    (SourceChoice::SystemPicker, None) => EndReason::Cancelled,
                    (SourceChoice::SystemPicker, Some(_)) => EndReason::SessionEnded,
                    (SourceChoice::Source(_), None) => {
                        sink(CaptureOutput::Error(
                            "the source could not be captured".to_string(),
                        ));
                        EndReason::SourceClosed
                    }
                    (SourceChoice::Source(_), Some(_)) => EndReason::SourceClosed,
                };
                end(&mut sink, reason);
                return;
            }
        }
    }
}

/// Feeds one captured frame to the `FLUXER_FRAME_CHECK` counters and logs what they report.
fn log_frame_check(check: &mut StreamCheck, frame: &VideoFrame) {
    for report in check.observe(frame) {
        match report {
            StreamReport::BlackTopAppeared => tracing::warn!(
                side = "captured",
                width = frame.width,
                height = frame.height,
                frames = check.black.frames,
                black_top = check.black.black_top,
                flickers = check.black.flickers,
                "frame check: the top strip of a frame is black while the rest is not"
            ),
            StreamReport::Splice(splice) => tracing::warn!(
                side = "captured",
                row = splice.row,
                rest_rows = splice.rest_rows,
                frames = check.black.frames,
                splices = check.splice.splices,
                "frame check: the top of a frame is a later frame's (torn)"
            ),
            StreamReport::BlackBand { row, rows } => tracing::warn!(
                side = "captured",
                row,
                rows,
                width = frame.width,
                height = frame.height,
                frames = check.band.frames,
                banded = check.band.banded,
                "frame check: a band of black rows inside the frame (#589)"
            ),
            StreamReport::Totals => tracing::info!(
                side = "captured",
                frames = check.black.frames,
                black_top = check.black.black_top,
                flickers = check.black.flickers,
                splices = check.splice.splices,
                banded = check.band.banded,
                "frame check totals"
            ),
        }
    }
}

#[cfg(test)]
mod tests;
