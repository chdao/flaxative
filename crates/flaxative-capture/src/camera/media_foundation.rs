//! The Windows camera back end, over the Media Foundation source reader (Camera 11, spec
//! §5.2, §7; the choice and the error table are Camera 2's, *spikes §2*).
//!
//! [`MfCamera`] is the [`CameraCapturer`]. It does not call Media Foundation itself: it is
//! generic over [`MfIo`], the few calls it needs (enumerate the video capture sources,
//! activate one and create its source reader, list and set media types, read a sample,
//! register for device notifications). On Windows, `WindowsIo` makes the real calls; on
//! every OS, `memory::MemoryIo` (tests and feature `fake`) replays scripted devices and
//! samples and counts what would have to be released. So everything but the calls themselves
//! (which device to open, the mode, NV12 or the fallback, the first frame, pacing, stalls,
//! device loss, the order things are closed in) is tested on Linux too.
//!
//! What a session does, on a thread of its own:
//!
//! 1. [`MfIo::forbidden`] first (`FLUXER_CAMERA_FORBID`, spec §5.2), before anything is
//!    touched; then the thread initialises COM (multithreaded) and Media Foundation.
//! 2. It enumerates the sources (`MFEnumDeviceSources`, which activates nothing), finds the
//!    one asked for by its symbolic link ([`CameraChoice::Default`]: the first), refuses it
//!    with [`CameraError::Busy`] if another capturer of this process has it open, and
//!    activates it (`IMFActivate::ActivateObject`) with a source reader that may convert
//!    (`MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING`).
//! 3. It picks the native media type with [`format::choose`], sets it, and asks for NV12
//!    output at that size. If the reader refuses NV12 (*spikes §2*: documented only in two
//!    halves for MJPEG cameras), it keeps the native type and converts it itself
//!    ([`frame_from_buffer`] over [`super::decode`]: NV12, YUY2, UYVY, I420, MJPG).
//! 4. It reads samples synchronously. `start` returns after the first read (so that a camera
//!    refused at its first read, which the documentation leaves open for the privacy switch,
//!    is still a start error), or after [`MfIo::first_frame_wait`] if the camera is silent.
//!    Each sample is paced to the target rate by its time stamp, locked, converted to I420
//!    (respecting the stride, and a bottom-up image when the stride is negative), fitted to
//!    the target ([`format::fit`]: scaled down, never cropped, never mirrored) and handed to
//!    the sink.
//! 5. A failed read is mapped by [`super::mf_errors`]: the device gone, the reader's error
//!    flag or the end of the stream end the session with [`CameraEnd::DeviceLost`]; any other
//!    code (another program taking the camera: "in use") is reported as an
//!    [`CameraOutput::Error`] and ends it the same way. The source is shut down and released
//!    before `Ended` is sent.
//!
//! **Release** (#1262). Only the capture thread touches the source and the reader, and it
//! shuts the source down and releases both, then uninitialises COM, on every way out: a stop,
//! a read error, a lost device, a panic (the guards unwind). Nothing shuts the source down
//! under a pending read: `IMFSourceReader::ReadSample` "blocks until the next sample is
//! available" and `IMFMediaSource::Shutdown` documents nothing for a read in progress, so a
//! source shut down from another thread can leave the read, the capture thread, the device and
//! whoever waits for them blocked for good (on Windows: the camera worked once, then not until
//! the app restarted). [`CameraCapturer::stop`] sets the stop flag and cancels the pending
//! read the documented way (`IMFSourceReader::Flush`: "cancels all pending sample requests"),
//! from a helper thread since a synchronous flush blocks, again until the capture thread is
//! out; a camera that delivers ends its read with its next frame anyway. It waits at most
//! [`RELEASE_WAIT`] for the capture thread to release everything, then drops the sink; a
//! thread still blocked after that is left to release the device when its read returns, with
//! a warning, so that the camera worker is never held up. A start (or a mode listing) waits up
//! to [`RELEASE_WAIT`] for a device still being released, by this process or by the system,
//! instead of failing at once. A watchdog thread reports [`CameraOutput::Stalled`] when no
//! sample arrived for [`STALL_AFTER`].
//!
//! Hot-plug ([`CameraCapturer::watch`]): `CM_Register_Notification` for the device interface
//! classes `KSCATEGORY_VIDEO_CAMERA` and `KSCATEGORY_CAPTURE` (the documentation's class,
//! which also covers capture cards), windowless, the alternative *spikes §2* allows; a burst
//! of notifications calls `on_change` once, 250 ms after the last.
//!
//! Nothing assumes a webcam (owner decision of 2026-11-19): every native media type is a
//! mode, whatever its size, aspect ratio or rate; a capture card lists under the same source
//! type. No frame is written anywhere (spec §13.4): logs carry the device's name, the mode,
//! counts and the id as a hash.

#[cfg(any(test, feature = "fake"))]
pub mod memory;
#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::WindowsIo;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flaxative_video::convert::PREFER_UNCOMPRESSED;
use flaxative_video::{FrameError, VideoFrame};

use super::format::{self, FrameInterval, Mode, PixelLayout};
use super::{
    CameraCapturer, CameraChoice, CameraDevice, CameraEnd, CameraError, CameraOutput, CameraSink,
    CameraTarget, decode, id_hash, mf_errors, names,
};
use crate::screen::{Pacer, STALL_AFTER, StallDetector};

/// An `HRESULT`, as `windows_core::HRESULT.0`.
pub type Hresult = i32;

/// `MF_E_SHUTDOWN`: what a read returns once the source was shut down.
pub const MF_E_SHUTDOWN: Hresult = 0xC00D_3E85_u32 as i32;

/// `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`: no source has the symbolic link asked for.
pub const E_NOT_FOUND: Hresult = 0x8007_0490_u32 as i32;

/// How long `start` waits for the first read before it returns anyway (a camera that is slow
/// to deliver, or silent: the stall watchdog takes over).
pub const FIRST_FRAME_WAIT: Duration = Duration::from_secs(3);

/// How long `stop` waits for the capture thread to release the device, and a start for a
/// device still being released (#1262).
pub const RELEASE_WAIT: Duration = Duration::from_secs(3);

/// How often `stop` cancels the pending read again until the capture thread is out (a read
/// may begin just after a cancel).
const CANCEL_EVERY: Duration = Duration::from_millis(50);

/// A burst of device notifications shorter than this calls `on_change` once.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(250);

/// How often an activation refused "in use" is tried again while a release is awaited.
const ACTIVATE_RETRY: Duration = Duration::from_millis(50);

/// The FourCC `code` as Media Foundation stores it in the first field of a video subtype
/// GUID (`MFVideoFormat_NV12` is `fourcc(b"NV12")`).
#[must_use]
pub const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*code)
}

/// A video capture source as `MFEnumDeviceSources` lists it: its friendly name (raw, not yet
/// cleaned) and its symbolic link (the stable id). `Debug` prints the link as a hash.
#[derive(Clone, PartialEq, Eq)]
pub struct MfDevice {
    pub name: String,
    pub link: String,
}

impl fmt::Debug for MfDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MfDevice")
            .field("name", &self.name)
            .field("link", &format_args!("{}", id_hash(&self.link)))
            .finish()
    }
}

/// A media type: native (what the device offers) or current (what the reader delivers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MfType {
    /// The FourCC of the subtype ([`fourcc`]); a subtype that is not a FourCC keeps its
    /// number (RGB24, ARGB32 and RGB32 are the D3D formats 20, 21 and 22, read as packed
    /// RGB; others are listed, never chosen).
    pub subtype: u32,
    pub width: u32,
    pub height: u32,
    pub interval: FrameInterval,
    /// `MF_MT_DEFAULT_STRIDE`, in bytes, negative for a bottom-up image; 0 when the type does
    /// not say (the layout's minimum is used).
    pub stride: i32,
}

impl MfType {
    /// A type without a stated stride.
    #[must_use]
    pub const fn new(subtype: u32, width: u32, height: u32, interval: FrameInterval) -> MfType {
        MfType {
            subtype,
            width,
            height,
            interval,
            stride: 0,
        }
    }

    /// The type from its attributes: `MF_MT_FRAME_SIZE` (width in the high 32 bits),
    /// `MF_MT_FRAME_RATE` (frames per second as numerator in the high 32 bits over
    /// denominator) and `MF_MT_DEFAULT_STRIDE` (a signed number stored as a `UINT32`).
    #[must_use]
    pub fn from_attributes(
        subtype: u32,
        frame_size: u64,
        frame_rate: u64,
        default_stride: Option<u32>,
    ) -> MfType {
        MfType {
            subtype,
            width: (frame_size >> 32) as u32,
            height: frame_size as u32,
            interval: FrameInterval {
                numerator: frame_rate as u32,
                denominator: (frame_rate >> 32) as u32,
            },
            // The bit pattern is the signed stride; `as` reinterprets, which is the point.
            stride: default_stride.map_or(0, |s| s as i32),
        }
    }

    /// The pixel layout of the subtype.
    #[must_use]
    pub fn layout(&self) -> PixelLayout {
        PixelLayout::from_fourcc(self.subtype)
    }

    /// The type as a [`Mode`] for [`format::choose`] and a mode menu.
    #[must_use]
    pub fn mode(&self) -> Mode {
        Mode {
            layout: self.layout(),
            width: self.width,
            height: self.height,
            interval: self.interval,
        }
    }
}

/// What a read reported besides a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadFlags {
    /// `MF_SOURCE_READERF_ENDOFSTREAM`.
    pub end_of_stream: bool,
    /// `MF_SOURCE_READERF_ERROR`: the stream failed; nothing more will come.
    pub error: bool,
    /// `MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED`: read the output type again.
    pub type_changed: bool,
}

/// A sample's buffer, locked for the time of the callback.
#[derive(Clone, Copy, Debug)]
pub struct Sample<'a> {
    /// The bytes, from the start of the buffer (for a bottom-up image, its last row).
    pub data: &'a [u8],
    /// The pitch the buffer reported (negative: bottom-up), or 0 for "the type's".
    pub stride: i32,
    /// The sample time, in 100 ns units.
    pub timestamp: i64,
}

/// Cancels the pending read of a source from another thread (`IMFSourceReader::Flush`: what
/// [`CameraCapturer::stop`] calls to end a blocked read). It holds a reference to the reader
/// until dropped; it never shuts the source down.
pub type Cancel = Arc<dyn Fn() + Send + Sync>;

/// Called by an [`MfIo::watch`] registration, on any thread, for each device notification.
pub type Notify = Box<dyn Fn() + Send + Sync>;

/// The Media Foundation calls [`MfCamera`] makes. `WindowsIo` makes them; `memory::MemoryIo`
/// replays them.
pub trait MfIo: Clone + Send + Sync + 'static {
    /// COM and Media Foundation initialised on the current thread, undone when dropped.
    type Thread;
    /// An activated source with its reader: shut down and released when dropped.
    type Source: MfSource;
    /// A device notification registration, unregistered when dropped.
    type Watch: Send;

    /// Why real cameras may not be opened now ([`super::forbidden`]).
    fn forbidden(&self) -> Option<CameraError> {
        super::forbidden()
    }

    /// The devices open in this process, by symbolic link.
    fn open_devices(&self) -> &OpenDevices;

    /// How long `start` waits for the first read ([`FIRST_FRAME_WAIT`]).
    fn first_frame_wait(&self) -> Duration {
        FIRST_FRAME_WAIT
    }

    /// How long a stop waits for the release, and a start for a device being released
    /// ([`RELEASE_WAIT`]).
    fn release_wait(&self) -> Duration {
        RELEASE_WAIT
    }

    /// The video capture sources, activating none. Callable from any thread.
    fn enumerate(&self) -> Result<Vec<MfDevice>, Hresult>;

    /// Initialises COM (multithreaded) and Media Foundation on the current thread.
    fn init_thread(&self) -> Result<Self::Thread, Hresult>;

    /// Activates the source with this symbolic link (compared without regard to case) and
    /// creates its reader, on a thread [`MfIo::init_thread`] initialised.
    fn activate(&self, link: &str) -> Result<Self::Source, Hresult>;

    /// Calls `notify` on every camera arrival or removal until the registration is dropped.
    fn watch(&self, notify: Notify) -> Result<Self::Watch, Hresult>;
}

/// An activated source and its reader (first video stream).
pub trait MfSource {
    /// Every native media type, in the device's order.
    fn native_types(&mut self) -> Result<Vec<MfType>, Hresult>;
    /// Sets the native type of index `index` (of [`MfSource::native_types`]).
    fn select(&mut self, index: usize) -> Result<(), Hresult>;
    /// Asks the reader for NV12 output at the selected size.
    fn request_nv12(&mut self) -> Result<(), Hresult>;
    /// What the reader delivers now.
    fn output_type(&mut self) -> Result<MfType, Hresult>;
    /// Reads one sample (blocking), calling `on_sample` with its locked buffer if there is
    /// one. A cancelled read returns no sample and no flag.
    fn read(&mut self, on_sample: &mut dyn FnMut(Sample<'_>)) -> Result<ReadFlags, Hresult>;
    /// Cancels a pending read from another thread (see [`Cancel`]).
    fn canceller(&self) -> Cancel;
}

/// The devices open in this process (spec §5.2: a second consumer of an open device is
/// refused with [`CameraError::Busy`]), by lower-cased symbolic link.
#[derive(Debug, Default)]
pub struct OpenDevices {
    open: Mutex<Vec<String>>,
    /// Signalled when a claim is released.
    released: Condvar,
}

impl OpenDevices {
    pub const fn new() -> OpenDevices {
        OpenDevices {
            open: Mutex::new(Vec::new()),
            released: Condvar::new(),
        }
    }

    /// Claims `link`, or `None` if it is open already.
    #[cfg(test)]
    fn claim(&self, link: &str) -> Option<Claim<'_>> {
        self.claim_by(link, Instant::now())
    }

    /// Claims `link`, waiting until `deadline` for a claim on it to be released (a capture
    /// of this process still releasing it); `None` if it is still open then.
    fn claim_by(&self, link: &str, deadline: Instant) -> Option<Claim<'_>> {
        let key = link.to_lowercase();
        let mut open = lock(&self.open);
        while open.contains(&key) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            open = self
                .released
                .wait_timeout(open, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        open.push(key.clone());
        Some(Claim { devices: self, key })
    }
}

/// A claimed device, released when dropped.
struct Claim<'a> {
    devices: &'a OpenDevices,
    key: String,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        lock(&self.devices.open).retain(|k| k != &self.key);
        self.devices.released.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panicking sink poisons nothing we cannot go on with.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn same_link(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The bytes of a `width`-pixel row of `layout` at the minimum stride.
fn default_stride(layout: PixelLayout, width: u32) -> u32 {
    match layout.min_stride(width) {
        0 => width,
        minimum => minimum,
    }
}

/// The planes of a buffer of `layout`, as (rows, bytes a row) for a luma pitch of `pitch`.
fn plane_rows(layout: PixelLayout, height: u32, pitch: u32) -> Vec<(usize, usize)> {
    let (h, p) = (height as usize, pitch as usize);
    let half = height.div_ceil(2) as usize;
    match layout {
        PixelLayout::Nv12 | PixelLayout::Nv21 | PixelLayout::P010 => vec![(h, p), (half, p)],
        PixelLayout::I420 | PixelLayout::Yv12 => {
            vec![(h, p), (half, p.div_ceil(2)), (half, p.div_ceil(2))]
        }
        _ => vec![(h, p)],
    }
}

/// `data`, a `width` × `height` buffer in `layout` whose rows are `stride` bytes apart, as an
/// I420 frame stamped `timestamp_us`. A negative stride is a bottom-up image: each plane's
/// rows are stored last row first (Media Foundation's *Image Stride*), and come out top-down.
/// Stride 0 means the layout's minimum. MJPEG ignores the stride. Never panics: a short
/// buffer or a stride shorter than a row is a [`FrameError`].
pub fn frame_from_buffer(
    layout: PixelLayout,
    width: u32,
    height: u32,
    stride: i32,
    data: &[u8],
    timestamp_us: i64,
) -> Result<VideoFrame, FrameError> {
    // An RGB type that states no stride is bottom-up (Media Foundation's *Image Stride*:
    // RGB is a DIB unless `MF_MT_DEFAULT_STRIDE` says otherwise, #999).
    let stride = if stride == 0 && layout.is_rgb() {
        i32::try_from(default_stride(layout, width)).map_or(0, |pitch| -pitch)
    } else {
        stride
    };
    if layout == PixelLayout::Mjpeg || stride >= 0 {
        let pitch = if stride == 0 {
            default_stride(layout, width)
        } else {
            stride.unsigned_abs()
        };
        return decode::to_i420(layout, width, height, pitch, data, timestamp_us);
    }
    let pitch = stride.unsigned_abs();
    let mut top_down = Vec::with_capacity(data.len());
    let mut offset = 0usize;
    for (plane, (rows, bytes)) in plane_rows(layout, height, pitch).into_iter().enumerate() {
        let size = rows.saturating_mul(bytes);
        let Some(rows) = data.get(offset..offset.saturating_add(size)) else {
            return Err(FrameError::PlaneTooSmall {
                plane,
                width,
                height,
            });
        };
        for row in rows.chunks_exact(bytes.max(1)).rev() {
            top_down.extend_from_slice(row);
        }
        offset += size;
    }
    decode::to_i420(layout, width, height, pitch, &top_down, timestamp_us)
}

/// The camera back end over Media Foundation (or over any [`MfIo`]). One session at a time.
pub struct MfCamera<Io: MfIo> {
    io: Io,
    stall_after: Duration,
    session: Option<Session>,
    watch: Option<Io::Watch>,
}

impl<Io: MfIo> fmt::Debug for MfCamera<Io> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MfCamera")
            .field("running", &self.session.is_some())
            .field("watching", &self.watch.is_some())
            .finish_non_exhaustive()
    }
}

#[cfg(windows)]
impl MfCamera<WindowsIo> {
    /// The real back end.
    #[must_use]
    pub fn new() -> Self {
        MfCamera::with_io(WindowsIo)
    }
}

#[cfg(windows)]
impl Default for MfCamera<WindowsIo> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Io: MfIo> MfCamera<Io> {
    /// A camera back end over `io`.
    pub fn with_io(io: Io) -> Self {
        MfCamera {
            io,
            stall_after: STALL_AFTER,
            session: None,
            watch: None,
        }
    }

    /// How long without a sample counts as a stall, for sessions started after this
    /// (default [`STALL_AFTER`]).
    pub fn set_stall_after(&mut self, after: Duration) {
        self.stall_after = after;
    }

    /// Joins a session that ended by itself.
    fn reap(&mut self) {
        if self.session.as_ref().is_some_and(Session::finished) {
            self.stop();
        }
    }
}

/// What the sink and the stall watchdog share.
struct Delivery {
    sink: Option<CameraSink>,
    stall: StallDetector,
    /// `Started` was sent.
    started: bool,
    /// `Ended` was sent: nothing follows.
    ended: bool,
}

impl Delivery {
    fn send(&mut self, output: CameraOutput) {
        if let Some(sink) = self.sink.as_mut() {
            sink(output);
        }
    }
}

/// A session's state, shared by the capturer, the capture thread and the watchdog.
struct Shared {
    stop: AtomicBool,
    /// The pending read's cancel, while the capture thread has a reader.
    cancel: Mutex<Option<Cancel>>,
    delivery: Mutex<Delivery>,
    /// Wakes the watchdog (with `delivery`).
    wake: Condvar,
    /// The capture thread released everything and is ending (set on every way out).
    exited: Mutex<bool>,
    /// Signalled with `exited`.
    exit: Condvar,
}

impl Shared {
    fn new(sink: CameraSink, stall_after: Duration) -> Shared {
        Shared {
            stop: AtomicBool::new(false),
            cancel: Mutex::new(None),
            delivery: Mutex::new(Delivery {
                sink: Some(sink),
                stall: StallDetector::new(stall_after, Instant::now()),
                started: false,
                ended: false,
            }),
            wake: Condvar::new(),
            exited: Mutex::new(false),
            exit: Condvar::new(),
        }
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Whether the capture thread is out by `deadline`.
    fn exited_by(&self, deadline: Instant) -> bool {
        let mut exited = lock(&self.exited);
        while !*exited {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            exited = self
                .exit
                .wait_timeout(exited, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }

    /// Cancels the pending read, if the capture thread has a reader. The cancel is called
    /// outside the lock: a synchronous flush may take a while.
    fn cancel_read(&self) {
        let cancel = lock(&self.cancel).clone();
        if let Some(cancel) = cancel {
            cancel();
        }
    }
}

/// Marks the capture thread out when dropped: last, after it released everything, on every
/// way out (a panic included).
struct ExitGuard<'a>(&'a Shared);

impl Drop for ExitGuard<'_> {
    fn drop(&mut self) {
        *lock(&self.0.exited) = true;
        self.0.exit.notify_all();
    }
}

/// Takes the cancel back when dropped, on the capture thread and before the source (it holds
/// a reference to the reader), on every way out.
struct CancelSlot<'a>(&'a Shared);

impl Drop for CancelSlot<'_> {
    fn drop(&mut self) {
        drop(lock(&self.0.cancel).take());
    }
}

struct Session {
    shared: Arc<Shared>,
    capture: Option<JoinHandle<()>>,
    watchdog: Option<JoinHandle<()>>,
}

impl Session {
    fn finished(&self) -> bool {
        lock(&self.shared.delivery).ended
            || self.capture.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

/// What the capture thread tells `start`.
enum Report {
    /// The device is open and set up: what `Started` will say.
    Opened(Result<(u32, u32, u32), CameraError>),
    /// The first read: a sample (`Started` was sent) or the error that fails the start.
    FirstRead(Result<(), CameraError>),
}

impl<Io: MfIo> CameraCapturer for MfCamera<Io> {
    fn list(&mut self) -> Result<Vec<CameraDevice>, CameraError> {
        let devices = self.io.enumerate().map_err(mf_errors::to_camera_error)?;
        Ok(devices
            .into_iter()
            .map(|d| CameraDevice {
                name: names::display(&d.name, &d.link),
                id: d.link,
            })
            .collect())
    }

    fn watch(&mut self, on_change: Box<dyn Fn() + Send>) -> Result<(), CameraError> {
        // The old registration goes first, so its notifications stop.
        self.watch = None;
        let (tx, rx) = mpsc::channel::<()>();
        let registration = self
            .io
            .watch(Box::new(move || {
                let _ = tx.send(());
            }))
            .map_err(mf_errors::to_camera_error)?;
        // The debounce thread ends when the registration (holding the sender) is dropped.
        // It is not joined: `on_change` may be what drops it.
        std::thread::Builder::new()
            .name("mf-camera-watch".into())
            .spawn(move || debounce(&rx, on_change.as_ref()))
            .map_err(|e| CameraError::Backend(e.to_string()))?;
        self.watch = Some(registration);
        Ok(())
    }

    fn modes(&mut self, device: &CameraChoice) -> Result<Vec<Mode>, CameraError> {
        if let Some(error) = self.io.forbidden() {
            return Err(error);
        }
        let io = &self.io;
        // On a thread of its own, as a session: COM is initialised there and nowhere else.
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let open = open_device(io, device)?;
                    let types = open.source_types;
                    tracing::info!(
                        camera = %open.name,
                        id = %id_hash(&open.link),
                        modes = types.len(),
                        "camera modes listed"
                    );
                    Ok(types.iter().map(MfType::mode).collect())
                })
                .join()
                .unwrap_or_else(|_| Err(CameraError::Backend("the camera thread panicked".into())))
        })
    }

    fn start(
        &mut self,
        device: &CameraChoice,
        target: CameraTarget,
        sink: CameraSink,
    ) -> Result<(), CameraError> {
        self.reap();
        if self.session.is_some() {
            return Err(CameraError::AlreadyStarted);
        }
        if let Some(error) = self.io.forbidden() {
            return Err(error);
        }
        let shared = Arc::new(Shared::new(sink, self.stall_after));
        let (tx, rx) = mpsc::channel();
        let capture = {
            let (io, device, shared) = (self.io.clone(), device.clone(), shared.clone());
            std::thread::Builder::new()
                .name("mf-camera".into())
                .spawn(move || capture_thread(&io, &device, target, &shared, &tx))
                .map_err(|e| CameraError::Backend(e.to_string()))?
        };
        // On failure: the thread has closed everything; joining it drops its share of the
        // sink, and ours goes with `shared` when this returns.
        let fail = |capture: JoinHandle<()>, error: CameraError| -> Result<(), CameraError> {
            let _ = capture.join();
            Err(error)
        };
        let gone = || CameraError::Backend("the camera thread ended".into());
        let started = match rx.recv() {
            Ok(Report::Opened(Ok(started))) => started,
            Ok(Report::Opened(Err(error)) | Report::FirstRead(Err(error))) => {
                return fail(capture, error);
            }
            Ok(Report::FirstRead(Ok(()))) | Err(_) => return fail(capture, gone()),
        };
        match rx.recv_timeout(self.io.first_frame_wait()) {
            Ok(Report::FirstRead(Ok(()))) => {}
            Ok(Report::FirstRead(Err(error))) => return fail(capture, error),
            Ok(Report::Opened(_)) | Err(RecvTimeoutError::Disconnected) => {
                return fail(capture, gone());
            }
            Err(RecvTimeoutError::Timeout) => {
                // A camera slow to deliver, or silent: announce it now. The capture thread
                // decides its first read under the same lock, so exactly one side wins.
                let mut delivery = lock(&shared.delivery);
                match rx.try_recv() {
                    Ok(Report::FirstRead(Err(error))) => {
                        drop(delivery);
                        return fail(capture, error);
                    }
                    Ok(_) => {}
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                        if !delivery.started {
                            let (width, height, fps) = started;
                            delivery.send(CameraOutput::Started { width, height, fps });
                            delivery.started = true;
                            delivery.stall = StallDetector::new(self.stall_after, Instant::now());
                        }
                    }
                }
            }
        }
        let tick =
            (self.stall_after / 4).clamp(Duration::from_millis(10), Duration::from_millis(250));
        let watchdog = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("mf-camera-stall".into())
                .spawn(move || watchdog(&shared, tick))
        };
        let mut session = Session {
            shared,
            capture: Some(capture),
            watchdog: None,
        };
        match watchdog {
            Ok(watchdog) => {
                session.watchdog = Some(watchdog);
                self.session = Some(session);
                Ok(())
            }
            Err(e) => {
                self.session = Some(session);
                self.stop();
                Err(CameraError::Backend(e.to_string()))
            }
        }
    }

    fn stop(&mut self) {
        let Some(mut session) = self.session.take() else {
            return;
        };
        let shared = Arc::clone(&session.shared);
        shared.stop.store(true, Ordering::SeqCst);
        {
            let _delivery = lock(&shared.delivery);
            shared.wake.notify_all();
        }
        let deadline = Instant::now() + self.io.release_wait();
        // The pending read is cancelled from a thread of its own (a synchronous flush blocks
        // until done), again until the capture thread is out: a read may begin just after a
        // cancel. Never a shutdown of the source under the read (see the module).
        let (canceller_done, canceller_ended) = mpsc::channel::<()>();
        let canceller = {
            let (io, shared) = (self.io.clone(), Arc::clone(&shared));
            std::thread::Builder::new()
                .name("mf-camera-cancel".into())
                .spawn(move || {
                    // COM on this thread for the time of the calls.
                    let com = io.init_thread();
                    loop {
                        shared.cancel_read();
                        let next = (Instant::now() + CANCEL_EVERY).min(deadline);
                        if shared.exited_by(next) || Instant::now() >= deadline {
                            break;
                        }
                    }
                    drop(com);
                    let _ = canceller_done.send(());
                })
        };
        let released = shared.exited_by(deadline);
        if released {
            for thread in [session.capture.take(), session.watchdog.take()]
                .into_iter()
                .flatten()
            {
                // A panic in the sink ends that session only.
                let _ = thread.join();
            }
            if let Ok(canceller) = canceller {
                // It ends within one cancel of the exit; a flush that blocks is left behind.
                let left = deadline.saturating_duration_since(Instant::now()) + CANCEL_EVERY;
                if canceller_ended.recv_timeout(left).is_ok() {
                    let _ = canceller.join();
                }
            }
        } else {
            tracing::warn!(
                waited_ms = self.io.release_wait().as_millis() as u64,
                "camera: the capture did not end in time; its device is released when its read returns"
            );
        }
        // No output of this session after stop, released or not.
        lock(&shared.delivery).sink = None;
    }
}

impl<Io: MfIo> Drop for MfCamera<Io> {
    fn drop(&mut self) {
        self.stop();
        self.watch = None;
    }
}

/// Calls `on_change` once per burst of notifications, until the sender is dropped.
fn debounce(rx: &mpsc::Receiver<()>, on_change: &(dyn Fn() + Send)) {
    while rx.recv().is_ok() {
        loop {
            match rx.recv_timeout(WATCH_DEBOUNCE) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        on_change();
    }
}

/// Reports `Stalled` once when no sample arrived for the stall timeout.
fn watchdog(shared: &Shared, tick: Duration) {
    let mut delivery = lock(&shared.delivery);
    loop {
        if shared.stopping() || delivery.ended {
            return;
        }
        if delivery.started && delivery.stall.poll(Instant::now()).is_some() {
            delivery.send(CameraOutput::Stalled);
        }
        delivery = shared
            .wake
            .wait_timeout(delivery, tick)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// An open device. Dropped in field order: the reader and source (shut down, released), the
/// claim, then COM and Media Foundation for the thread.
struct Open<'io, Io: MfIo> {
    source: Io::Source,
    _claim: Claim<'io>,
    _thread: Io::Thread,
    source_types: Vec<MfType>,
    name: String,
    link: String,
}

/// Initialises the thread, finds `choice`, claims it and activates it. A device still being
/// released (by a capture of this process, or by the system after its source was shut down)
/// is waited for, up to [`MfIo::release_wait`], before it counts as busy.
fn open_device<'io, Io: MfIo>(
    io: &'io Io,
    choice: &CameraChoice,
) -> Result<Open<'io, Io>, CameraError> {
    let error = mf_errors::to_camera_error;
    let thread = io.init_thread().map_err(error)?;
    let devices = io.enumerate().map_err(error)?;
    let device = match choice {
        CameraChoice::Default => devices.into_iter().next(),
        CameraChoice::Device(id) => devices.into_iter().find(|d| same_link(&d.link, id)),
    }
    .ok_or(CameraError::NotFound)?;
    let began = Instant::now();
    let deadline = began + io.release_wait();
    let Some(claim) = io.open_devices().claim_by(&device.link, deadline) else {
        tracing::warn!(
            id = %id_hash(&device.link),
            "camera: the device is still open in this app"
        );
        return Err(CameraError::Busy);
    };
    let mut source = loop {
        match io.activate(&device.link) {
            Ok(source) => break source,
            Err(hr) if error(hr) == CameraError::Busy && Instant::now() < deadline => {
                std::thread::sleep(ACTIVATE_RETRY);
            }
            Err(hr) => {
                tracing::warn!(
                    id = %id_hash(&device.link),
                    code = format_args!("0x{:08X}", hr as u32),
                    "camera: the device could not be activated"
                );
                return Err(error(hr));
            }
        }
    };
    if began.elapsed() >= ACTIVATE_RETRY {
        tracing::info!(
            id = %id_hash(&device.link),
            waited_ms = began.elapsed().as_millis() as u64,
            "camera: waited for the device to be released"
        );
    }
    let source_types = source.native_types().map_err(error)?;
    Ok(Open {
        source,
        _claim: claim,
        _thread: thread,
        source_types,
        name: names::display(&device.name, &device.link),
        link: device.link,
    })
}

/// The output of an open session: what is read and how it is turned into frames.
#[derive(Clone, Copy, Debug)]
struct Output {
    kind: MfType,
    /// What `Started` says: the size after the fit, the rate after pacing.
    started: (u32, u32, u32),
}

/// Sets the mode for `target` and the output (NV12, else the native type).
fn set_up<Io: MfIo>(
    open: &mut Open<'_, Io>,
    target: CameraTarget,
) -> Result<(Mode, Output), CameraError> {
    let error = mf_errors::to_camera_error;
    let modes: Vec<Mode> = open.source_types.iter().map(MfType::mode).collect();
    let chosen = format::choose(&modes, target, PREFER_UNCOMPRESSED)
        .ok_or_else(|| CameraError::Backend("the camera offers no usable mode".into()))?;
    let index = modes.iter().position(|m| *m == chosen).unwrap_or(0);
    open.source.select(index).map_err(error)?;
    if let Err(hr) = open.source.request_nv12() {
        tracing::info!(
            camera = %open.name,
            code = format_args!("0x{:08X}", hr as u32),
            "the reader does not convert this mode to NV12; decoding it here"
        );
        // A refused type leaves the native one; set it again in case it did not.
        open.source.select(index).map_err(error)?;
    }
    let kind = open.source.output_type().map_err(error)?;
    if !kind.layout().is_decodable() || kind.width == 0 || kind.height == 0 {
        return Err(CameraError::Backend(
            "the camera delivers a format this client cannot read".into(),
        ));
    }
    Ok((chosen, output(kind, chosen, target)))
}

fn output(kind: MfType, chosen: Mode, target: CameraTarget) -> Output {
    let (width, height) = format::fitted_size(kind.width, kind.height, target);
    let fps = target.fps.min(chosen.interval.rounded_fps()).max(1);
    Output {
        kind,
        started: (width, height, fps),
    }
}

/// How a session ended.
enum Exit {
    /// [`CameraCapturer::stop`].
    Stopped,
    /// The first read failed; `start` reports it.
    FailedStart,
    /// The device was lost, with the error to report first, if any.
    Lost(Option<String>),
}

fn capture_thread<Io: MfIo>(
    io: &Io,
    choice: &CameraChoice,
    target: CameraTarget,
    shared: &Shared,
    report: &mpsc::Sender<Report>,
) {
    // Dropped last, on every way out: the capture thread released everything.
    let _exit = ExitGuard(shared);
    let opened = open_device(io, choice).and_then(|mut open| {
        let (mode, output) = set_up(&mut open, target)?;
        Ok((open, mode, output))
    });
    let (mut open, mode, output) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            tracing::warn!(%error, "camera: the device could not be opened");
            let _ = report.send(Report::Opened(Err(error)));
            return;
        }
    };
    tracing::info!(
        camera = %open.name,
        id = %id_hash(&open.link),
        mode = ?mode,
        output = ?output.kind.layout(),
        size = ?(output.kind.width, output.kind.height),
        "camera opened"
    );
    *lock(&shared.cancel) = Some(open.source.canceller());
    // Dropped before `open` on every way out (a panic too): the cancel holds the reader.
    let cancel_slot = CancelSlot(shared);
    let _ = report.send(Report::Opened(Ok(output.started)));
    let mut counts = Counts::default();
    let exit = read_loop(&mut open, shared, report, target, mode, output, &mut counts);
    // The cancel goes first, on this thread, then the reader and the source (shut down), the
    // claim, COM.
    drop(cancel_slot);
    let (name, link) = (
        std::mem::take(&mut open.name),
        std::mem::take(&mut open.link),
    );
    drop(open);
    tracing::info!(
        camera = %name,
        id = %id_hash(&link),
        frames = counts.delivered,
        undecodable = counts.undecodable,
        "camera closed"
    );
    if let Exit::Lost(error) = exit {
        // No device name or path: the id as a hash.
        tracing::warn!(
            id = %id_hash(&link),
            error = error.as_deref().unwrap_or("the device was lost"),
            "camera: the capture failed while reading"
        );
        let mut delivery = lock(&shared.delivery);
        if let Some(error) = error {
            delivery.send(CameraOutput::Error(error));
        }
        delivery.send(CameraOutput::Ended(CameraEnd::DeviceLost));
        delivery.ended = true;
        delivery.sink = None;
        shared.wake.notify_all();
    }
}

#[derive(Default)]
struct Counts {
    delivered: u64,
    undecodable: u64,
}

/// What the first read means for the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum First {
    /// The session goes on (an error is then a loss: `start` has returned).
    Go,
    /// The start failed; `start` reports it.
    Failed,
}

/// The first read's outcome, decided under the delivery lock (see `start`'s timeout).
fn first_read(
    shared: &Shared,
    report: &mpsc::Sender<Report>,
    result: Result<(), CameraError>,
    output: &Output,
) -> First {
    let mut delivery = lock(&shared.delivery);
    if delivery.started {
        // `start` gave up waiting and announced the camera.
        return First::Go;
    }
    match result {
        Ok(()) => {
            let (width, height, fps) = output.started;
            delivery.send(CameraOutput::Started { width, height, fps });
            delivery.started = true;
            delivery.stall.frame(Instant::now());
            let _ = report.send(Report::FirstRead(Ok(())));
            First::Go
        }
        Err(error) => {
            let _ = report.send(Report::FirstRead(Err(error)));
            First::Failed
        }
    }
}

fn read_loop<Io: MfIo>(
    open: &mut Open<'_, Io>,
    shared: &Shared,
    report: &mpsc::Sender<Report>,
    target: CameraTarget,
    mode: Mode,
    mut output: Output,
    counts: &mut Counts,
) -> Exit {
    let base = Instant::now();
    let native_fps = mode.interval.rounded_fps();
    // Frames faster than the target are dropped by their time stamps; half a native interval
    // of slack keeps a 30 fps camera's jitter from halving a 30 fps target.
    let mut pacer =
        (target.fps > 0 && target.fps < native_fps).then(|| Pacer::new(target.fps, base));
    let slack = Duration::from_secs(1) / native_fps.max(1) / 2;
    let mut first = true;
    let mut reported_undecodable = false;
    loop {
        if shared.stopping() {
            return Exit::Stopped;
        }
        let kind = output.kind;
        let mut sampled = false;
        let mut produced: Option<Result<VideoFrame, FrameError>> = None;
        let result = open.source.read(&mut |sample: Sample<'_>| {
            sampled = true;
            let at = base
                + Duration::from_nanos(sample.timestamp.max(0).unsigned_abs().saturating_mul(100));
            if pacer.as_mut().is_none_or(|p| p.tick(at + slack)) {
                let stride = if sample.stride != 0 {
                    sample.stride
                } else {
                    kind.stride
                };
                produced = Some(frame_from_buffer(
                    kind.layout(),
                    kind.width,
                    kind.height,
                    stride,
                    sample.data,
                    sample.timestamp / 10,
                ));
            }
        });
        if shared.stopping() {
            // A read cut short by our own shutdown.
            return Exit::Stopped;
        }
        let flags = match result {
            Ok(flags) => flags,
            Err(hr) => {
                let error = mf_errors::to_camera_error(hr);
                if first && first_read(shared, report, Err(error.clone()), &output) == First::Failed
                {
                    return Exit::FailedStart;
                }
                return Exit::Lost((!mf_errors::is_device_lost(hr)).then(|| error.to_string()));
            }
        };
        if first && (sampled || flags.error || flags.end_of_stream) {
            first = false;
            let result = if sampled {
                Ok(())
            } else {
                Err(CameraError::Backend(
                    "the camera stream ended before its first frame".into(),
                ))
            };
            if first_read(shared, report, result, &output) == First::Failed {
                return Exit::FailedStart;
            }
        }
        if sampled {
            deliver(shared, produced, target, counts, &mut reported_undecodable);
        }
        if flags.error || flags.end_of_stream {
            return Exit::Lost(None);
        }
        if flags.type_changed {
            match open.source.output_type() {
                Ok(kind) => output = Output { kind, ..output },
                Err(hr) => return Exit::Lost(Some(mf_errors::to_camera_error(hr).to_string())),
            }
        }
    }
}

/// Hands a sample's frame (if the pacer kept it) to the sink, after the fit.
fn deliver(
    shared: &Shared,
    produced: Option<Result<VideoFrame, FrameError>>,
    target: CameraTarget,
    counts: &mut Counts,
    reported_undecodable: &mut bool,
) {
    let frame = match produced {
        Some(Ok(frame)) => Some(format::fit(&frame, target)),
        Some(Err(error)) => {
            counts.undecodable += 1;
            if !std::mem::replace(reported_undecodable, true) {
                let mut delivery = lock(&shared.delivery);
                delivery.send(CameraOutput::Error(format!(
                    "a camera frame could not be read: {error}"
                )));
            }
            None
        }
        None => None,
    };
    let mut delivery = lock(&shared.delivery);
    // Any sample is a sign of life, kept or not.
    if delivery.stall.frame(Instant::now()).is_some() {
        delivery.send(CameraOutput::Resumed);
    }
    if let Some(frame) = frame {
        counts.delivered += 1;
        delivery.send(CameraOutput::Frame(frame));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_are_exclusive_and_released() {
        let devices = OpenDevices::new();
        let claim = devices.claim(r"\\?\USB#A").expect("first");
        assert!(devices.claim(r"\\?\usb#a").is_none(), "case-insensitive");
        assert!(devices.claim(r"\\?\usb#b").is_some());
        drop(claim);
        assert!(devices.claim(r"\\?\usb#a").is_some());
    }

    #[test]
    fn device_debug_hides_the_link() {
        let device = MfDevice {
            name: "Cam".into(),
            link: r"\\?\usb#vid_046d&pid_0825#SERIAL123".into(),
        };
        let text = format!("{device:?}");
        assert!(!text.contains("SERIAL123"), "{text}");
        assert!(text.contains(&id_hash(&device.link)));
    }

    #[test]
    fn plane_rows_per_layout() {
        assert_eq!(plane_rows(PixelLayout::Nv12, 5, 8), vec![(5, 8), (3, 8)]);
        assert_eq!(
            plane_rows(PixelLayout::I420, 4, 7),
            vec![(4, 7), (2, 4), (2, 4)]
        );
        assert_eq!(plane_rows(PixelLayout::Yuyv, 4, 12), vec![(4, 12)]);
        assert_eq!(default_stride(PixelLayout::Uyvy, 6), 12);
        assert_eq!(default_stride(PixelLayout::Nv12, 6), 6);
    }
}
