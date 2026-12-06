//! An in-memory [`MfIo`] (tests and feature `fake`): scripted video capture sources, scripted
//! failures at any step, scripted reads, and counters of every object the real calls would
//! have to release (COM on a thread, activated sources, locked buffers, notification
//! registrations). Not a camera: it ignores `FLUXER_CAMERA_FORBID` unless scripted
//! ([`MemoryIo::set_forbid_env`]).
//!
//! ```text
//! let io = MemoryIo::new();
//! io.add_device(MemoryDevice::webcam("Integrated Camera", r"\\?\usb#…"));
//! io.push_reads((0..30).map(|n| MemoryRead::frame_at_fps(n, 30)));
//! io.fail_once(MfStep::Activate, E_ACCESSDENIED);
//! let mut camera = MfCamera::with_io(io.clone());
//! // … start, stop …
//! assert_eq!(io.counters().sources_alive, 0);
//! ```
//!
//! When the scripted reads are spent, a read blocks as a camera that sends nothing does (or,
//! with [`MemoryIo::set_live`], gets a frame every interval as a running webcam does).
//!
//! It is strict where Media Foundation's documentation is (#1262):
//!
//! - **A device is held until its source is shut down and every reference to its reader is
//!   released** ("Shut down the capture device", *Audio/Video Capture in Media Foundation*);
//!   activating it again before that fails "in use" (`ERROR_SHARING_VIOLATION`), counted in
//!   [`MemoryCounters::in_use_refusals`]. [`MemoryIo::set_release_delay`] keeps it held a
//!   little longer, as the system may release it after the call returns.
//! - **A pending read ends only with a sample or a flush** (`IMFSourceReader::ReadSample`:
//!   "blocks until the next sample is available"; `IMFSourceReader::Flush`: "cancels all
//!   pending sample requests"). A source shut down while a read is pending delivers nothing
//!   more and the read stays blocked (`IMFMediaSource::Shutdown` documents nothing for a
//!   pending read); a read begun after the shutdown fails with `MF_E_SHUTDOWN`.
//! - **COM is uninitialised after the objects of its thread are released**: a thread whose
//!   COM goes while a source it activated is alive is counted in
//!   [`MemoryCounters::thread_violations`].

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::super::format::{FrameInterval, PixelLayout};
use super::super::{CameraError, forbidden_by};
use super::{
    Cancel, E_NOT_FOUND, FIRST_FRAME_WAIT, Hresult, MF_E_SHUTDOWN, MfDevice, MfIo, MfSource,
    MfType, Notify, OpenDevices, RELEASE_WAIT, ReadFlags, Sample, fourcc, lock, same_link,
};

/// `MF_E_INVALIDMEDIATYPE`: what a reader that cannot convert answers.
const MF_E_INVALIDMEDIATYPE: Hresult = 0xC00D_36B4_u32 as i32;
/// `E_INVALIDARG`.
const E_INVALIDARG: Hresult = 0x8007_0057_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_SHARING_VIOLATION)`: the device is still held.
pub const E_SHARING_VIOLATION: Hresult = 0x8007_0020_u32 as i32;

/// A step a failure can be scripted at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfStep {
    /// `CoInitializeEx` / `MFStartup`.
    InitThread,
    /// `MFEnumDeviceSources`.
    Enumerate,
    /// `IMFActivate::ActivateObject` / `MFCreateSourceReaderFromMediaSource`.
    Activate,
    /// `IMFSourceReader::GetNativeMediaType`.
    NativeTypes,
    /// `IMFSourceReader::SetCurrentMediaType` with a native type.
    Select,
    /// `IMFSourceReader::SetCurrentMediaType` with NV12.
    RequestNv12,
    /// `IMFSourceReader::GetCurrentMediaType`.
    OutputType,
}

/// A scripted video capture source.
#[derive(Clone, Debug)]
pub struct MemoryDevice {
    pub name: String,
    pub link: String,
    /// Its native media types.
    pub types: Vec<MfType>,
    /// Whether its reader converts to NV12 (else `request_nv12` fails).
    pub nv12: bool,
}

impl MemoryDevice {
    pub fn new(name: impl Into<String>, link: impl Into<String>, types: Vec<MfType>) -> Self {
        MemoryDevice {
            name: name.into(),
            link: link.into(),
            types,
            nv12: true,
        }
    }

    /// A webcam: YUY2 640×360 and 640×480 at 30 fps, MJPG 1280×720 and 1920×1080 at 30 fps.
    pub fn webcam(name: impl Into<String>, link: impl Into<String>) -> Self {
        let t =
            |code, width, height| MfType::new(fourcc(code), width, height, FrameInterval::fps(30));
        MemoryDevice::new(
            name,
            link,
            vec![
                t(b"YUY2", 640, 360),
                t(b"YUY2", 640, 480),
                t(b"MJPG", 1280, 720),
                t(b"MJPG", 1920, 1080),
            ],
        )
    }
}

/// What one read returns.
#[derive(Clone, Debug)]
pub enum MemoryRead {
    /// A sample with these bytes and pitch (0: the type's), at `timestamp` (100 ns).
    Sample {
        data: Vec<u8>,
        stride: i32,
        timestamp: i64,
    },
    /// A mid-grey sample of the current output type, at `timestamp` (100 ns).
    Frame { timestamp: i64 },
    /// No sample (a stream tick).
    Tick,
    /// `MF_SOURCE_READERF_ENDOFSTREAM`.
    EndOfStream,
    /// `MF_SOURCE_READERF_ERROR`.
    StreamError,
    /// `ReadSample` fails with this `HRESULT`.
    Fail(Hresult),
}

impl MemoryRead {
    /// Frame `n` of a capture at `fps`.
    #[must_use]
    pub fn frame_at_fps(n: u32, fps: u32) -> MemoryRead {
        MemoryRead::Frame {
            timestamp: i64::from(n) * 10_000_000 / i64::from(fps.max(1)),
        }
    }
}

/// What was done, and what is alive now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryCounters {
    pub enumerations: u64,
    /// Threads that initialised COM.
    pub thread_inits: u64,
    /// Threads with COM initialised now.
    pub threads_alive: usize,
    pub activations: u64,
    /// Activated sources not yet released.
    pub sources_alive: usize,
    /// Sources shut down and released.
    pub shutdowns: u64,
    /// Buffers locked now.
    pub locks_alive: usize,
    /// Notification registrations alive.
    pub watches_alive: usize,
    /// Pending reads cancelled by a flush (`IMFSourceReader::Flush`).
    pub flushes: u64,
    /// Activations refused because the device was still held.
    pub in_use_refusals: u64,
    /// Threads whose COM was uninitialised while a source they activated was alive.
    pub thread_violations: u64,
    /// Reads waiting now.
    pub reads_pending: usize,
}

/// What the fake knows of a live source.
struct SourceState {
    /// Lower-cased symbolic link.
    link: String,
    /// The thread that activated it.
    thread: ThreadId,
    /// `IMFMediaSource::Shutdown` was called: it delivers nothing more.
    shut_down: bool,
    /// A read is waiting.
    pending: bool,
    /// A flush cancelled the pending read.
    flushed: bool,
}

struct State {
    devices: Vec<MemoryDevice>,
    fails: Vec<(MfStep, Hresult)>,
    reads: VecDeque<MemoryRead>,
    forbid: Option<String>,
    first_frame_wait: Duration,
    counters: MemoryCounters,
    selected: Option<usize>,
    nv12_requested: bool,
    watchers: Vec<(u64, Arc<Notify>)>,
    sources: HashMap<u64, SourceState>,
    /// What holds each device (lower-cased link): its source and references to its reader.
    holders: HashMap<String, usize>,
    /// Devices released, held until then by the system.
    releasing: HashMap<String, Instant>,
    release_delay: Duration,
    live: Option<Duration>,
    live_frames: u64,
    release_wait: Option<Duration>,
    next_id: u64,
}

impl State {
    fn fail(&mut self, step: MfStep) -> Result<(), Hresult> {
        match self.fails.iter().position(|(s, _)| *s == step) {
            Some(at) => Err(self.fails.remove(at).1),
            None => Ok(()),
        }
    }

    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Whether `link` is held: by a live source, a reader reference, or the system releasing
    /// it.
    fn held(&mut self, link: &str) -> bool {
        if self.holders.get(link).is_some_and(|n| *n > 0) {
            return true;
        }
        match self.releasing.get(link) {
            Some(until) if Instant::now() < *until => true,
            Some(_) => {
                self.releasing.remove(link);
                false
            }
            None => false,
        }
    }

    fn hold(&mut self, link: &str) {
        *self.holders.entry(link.to_owned()).or_default() += 1;
    }

    fn unhold(&mut self, link: &str) {
        let left = self.holders.get_mut(link).map(|n| {
            *n = n.saturating_sub(1);
            *n
        });
        if left == Some(0) {
            self.holders.remove(link);
            if !self.release_delay.is_zero() {
                self.releasing
                    .insert(link.to_owned(), Instant::now() + self.release_delay);
            }
        }
    }
}

struct Inner {
    state: Mutex<State>,
    wake: Condvar,
    open: OpenDevices,
}

/// The in-memory Media Foundation. `Clone`: every clone is the same.
#[derive(Clone)]
pub struct MemoryIo(Arc<Inner>);

impl std::fmt::Debug for MemoryIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryIo")
            .field("counters", &self.counters())
            .finish_non_exhaustive()
    }
}

impl Default for MemoryIo {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryIo {
    /// No device; reads block until pushed.
    pub fn new() -> Self {
        MemoryIo(Arc::new(Inner {
            state: Mutex::new(State {
                devices: Vec::new(),
                fails: Vec::new(),
                reads: VecDeque::new(),
                forbid: None,
                first_frame_wait: FIRST_FRAME_WAIT,
                counters: MemoryCounters::default(),
                selected: None,
                nv12_requested: false,
                watchers: Vec::new(),
                sources: HashMap::new(),
                holders: HashMap::new(),
                releasing: HashMap::new(),
                release_delay: Duration::ZERO,
                live: None,
                live_frames: 0,
                release_wait: None,
                next_id: 0,
            }),
            wake: Condvar::new(),
            open: OpenDevices::new(),
        }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.0.state)
    }

    /// Lists `device` last, without notifying.
    pub fn add_device(&self, device: MemoryDevice) {
        self.state().devices.push(device);
    }

    /// Lists `device` last and notifies every registration twice (as Windows does, once per
    /// device interface class).
    pub fn plug(&self, device: MemoryDevice) {
        let watchers: Vec<Arc<Notify>> = {
            let mut state = self.state();
            state.devices.push(device);
            state.watchers.iter().map(|(_, w)| w.clone()).collect()
        };
        for notify in watchers {
            notify();
            notify();
        }
    }

    /// The next call at `step` fails with `hr`.
    pub fn fail_once(&self, step: MfStep, hr: Hresult) {
        self.state().fails.push((step, hr));
    }

    /// Forgets the scripted failures not yet used.
    pub fn clear_fails(&self) {
        self.state().fails.clear();
    }

    /// Appends to the scripted reads, waking a blocked read.
    pub fn push_reads(&self, reads: impl IntoIterator<Item = MemoryRead>) {
        self.state().reads.extend(reads);
        self.0.wake.notify_all();
    }

    /// The value `FLUXER_CAMERA_FORBID` is taken to have (default: unset).
    pub fn set_forbid_env(&self, value: Option<&str>) {
        self.state().forbid = value.map(str::to_owned);
    }

    /// How long `start` waits for the first read.
    pub fn set_first_frame_wait(&self, wait: Duration) {
        self.state().first_frame_wait = wait;
    }

    /// How long a stop waits for the release, and a start for a held device (default
    /// [`RELEASE_WAIT`]).
    pub fn set_release_wait(&self, wait: Duration) {
        self.state().release_wait = Some(wait);
    }

    /// Once the scripted reads are spent, a read gets a frame every `interval` (a running
    /// webcam) instead of blocking; `None`: it blocks (a silent camera).
    pub fn set_live(&self, interval: Option<Duration>) {
        self.state().live = interval;
        self.0.wake.notify_all();
    }

    /// How long a device stays held after its source and reader were released (the system
    /// releasing it after the call returned); default none.
    pub fn set_release_delay(&self, delay: Duration) {
        self.state().release_delay = delay;
    }

    /// Whether the device `link` is held now (activating it would fail "in use").
    pub fn held(&self, link: &str) -> bool {
        self.state().held(&link.to_lowercase())
    }

    pub fn counters(&self) -> MemoryCounters {
        self.state().counters
    }

    /// The index of the native type last selected.
    pub fn selected_type(&self) -> Option<usize> {
        self.state().selected
    }

    /// Whether NV12 output was asked for.
    pub fn nv12_requested(&self) -> bool {
        self.state().nv12_requested
    }
}

impl MfIo for MemoryIo {
    type Thread = MemoryThread;
    type Source = MemorySource;
    type Watch = MemoryWatch;

    fn forbidden(&self) -> Option<CameraError> {
        forbidden_by(self.state().forbid.as_deref().map(OsStr::new))
    }

    fn open_devices(&self) -> &OpenDevices {
        &self.0.open
    }

    fn first_frame_wait(&self) -> Duration {
        self.state().first_frame_wait
    }

    fn release_wait(&self) -> Duration {
        self.state().release_wait.unwrap_or(RELEASE_WAIT)
    }

    fn enumerate(&self) -> Result<Vec<MfDevice>, Hresult> {
        let mut state = self.state();
        state.fail(MfStep::Enumerate)?;
        state.counters.enumerations += 1;
        Ok(state
            .devices
            .iter()
            .map(|d| MfDevice {
                name: d.name.clone(),
                link: d.link.clone(),
            })
            .collect())
    }

    fn init_thread(&self) -> Result<MemoryThread, Hresult> {
        let mut state = self.state();
        state.fail(MfStep::InitThread)?;
        state.counters.thread_inits += 1;
        state.counters.threads_alive += 1;
        Ok(MemoryThread(self.clone(), std::marker::PhantomData))
    }

    fn activate(&self, link: &str) -> Result<MemorySource, Hresult> {
        let mut state = self.state();
        state.fail(MfStep::Activate)?;
        let device = state
            .devices
            .iter()
            .find(|d| same_link(&d.link, link))
            .cloned()
            .ok_or(E_NOT_FOUND)?;
        let key = device.link.to_lowercase();
        if state.held(&key) {
            state.counters.in_use_refusals += 1;
            return Err(E_SHARING_VIOLATION);
        }
        state.hold(&key);
        state.counters.activations += 1;
        state.counters.sources_alive += 1;
        let id = state.next_id();
        state.sources.insert(
            id,
            SourceState {
                link: key,
                thread: std::thread::current().id(),
                shut_down: false,
                pending: false,
                flushed: false,
            },
        );
        Ok(MemorySource {
            io: self.clone(),
            id,
            device,
            current: None,
            nv12: false,
        })
    }

    fn watch(&self, notify: Notify) -> Result<MemoryWatch, Hresult> {
        let mut state = self.state();
        let id = state.next_id();
        state.watchers.push((id, Arc::new(notify)));
        state.counters.watches_alive += 1;
        Ok(MemoryWatch {
            io: self.clone(),
            id,
        })
    }
}

/// COM on a thread, as counted. Not `Send`, as the real one: it is dropped on the thread
/// that made it.
pub struct MemoryThread(MemoryIo, std::marker::PhantomData<*const ()>);

impl Drop for MemoryThread {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.counters.threads_alive -= 1;
        let here = std::thread::current().id();
        if state.sources.values().any(|s| s.thread == here) {
            state.counters.thread_violations += 1;
        }
    }
}

/// A notification registration, as counted.
pub struct MemoryWatch {
    io: MemoryIo,
    id: u64,
}

impl Drop for MemoryWatch {
    fn drop(&mut self) {
        let mut state = self.io.state();
        state.watchers.retain(|(id, _)| *id != self.id);
        state.counters.watches_alive -= 1;
    }
}

/// An activated source, as counted.
pub struct MemorySource {
    io: MemoryIo,
    id: u64,
    device: MemoryDevice,
    current: Option<MfType>,
    nv12: bool,
}

impl Drop for MemorySource {
    fn drop(&mut self) {
        let mut state = self.io.state();
        state.counters.sources_alive -= 1;
        state.counters.shutdowns += 1;
        if let Some(source) = state.sources.remove(&self.id) {
            state.unhold(&source.link);
        }
    }
}

/// A mid-grey buffer of `kind` at its minimum stride.
fn grey(kind: &MfType) -> Vec<u8> {
    let (w, h) = (kind.width as usize, kind.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let len = match kind.layout() {
        PixelLayout::Yuyv | PixelLayout::Uyvy | PixelLayout::Yvyu | PixelLayout::Vyuy => cw * 4 * h,
        PixelLayout::Nv12 | PixelLayout::Nv21 => w * h + w * ch,
        PixelLayout::P010 => 2 * (w * h + w * ch),
        PixelLayout::I420 | PixelLayout::Yv12 => w * h + 2 * cw * ch,
        PixelLayout::Grey | PixelLayout::Bayer(_) => w * h,
        PixelLayout::Rgb24 | PixelLayout::Bgr24 => w * 3 * h,
        PixelLayout::Bgrx => w * 4 * h,
        // Not a JPEG: a frame that does not decode.
        PixelLayout::Mjpeg | PixelLayout::Other(_) => 16,
    };
    vec![128; len]
}

impl MfSource for MemorySource {
    fn native_types(&mut self) -> Result<Vec<MfType>, Hresult> {
        self.io.state().fail(MfStep::NativeTypes)?;
        Ok(self.device.types.clone())
    }

    fn select(&mut self, index: usize) -> Result<(), Hresult> {
        let mut state = self.io.state();
        state.fail(MfStep::Select)?;
        let kind = *self.device.types.get(index).ok_or(E_INVALIDARG)?;
        state.selected = Some(index);
        self.current = Some(kind);
        self.nv12 = false;
        Ok(())
    }

    fn request_nv12(&mut self) -> Result<(), Hresult> {
        let mut state = self.io.state();
        state.nv12_requested = true;
        state.fail(MfStep::RequestNv12)?;
        if !self.device.nv12 || self.current.is_none() {
            return Err(MF_E_INVALIDMEDIATYPE);
        }
        self.nv12 = true;
        Ok(())
    }

    fn output_type(&mut self) -> Result<MfType, Hresult> {
        self.io.state().fail(MfStep::OutputType)?;
        let current = self.current.or_else(|| self.device.types.first().copied());
        let current = current.ok_or(E_INVALIDARG)?;
        Ok(if self.nv12 {
            MfType {
                subtype: fourcc(b"NV12"),
                stride: current.width as i32,
                ..current
            }
        } else {
            current
        })
    }

    fn read(&mut self, on_sample: &mut dyn FnMut(Sample<'_>)) -> Result<ReadFlags, Hresult> {
        let next = {
            let mut state = self.io.state();
            if state.sources.get(&self.id).is_none_or(|s| s.shut_down) {
                return Err(MF_E_SHUTDOWN);
            }
            if let Some(source) = state.sources.get_mut(&self.id) {
                source.pending = true;
                source.flushed = false;
            }
            state.counters.reads_pending += 1;
            let mut since = Instant::now();
            let next = loop {
                let Some(source) = state.sources.get_mut(&self.id) else {
                    break None;
                };
                if std::mem::take(&mut source.flushed) {
                    break None;
                }
                // A source shut down delivers nothing: the read waits for a flush.
                let shut_down = source.shut_down;
                if !shut_down && let Some(next) = state.reads.pop_front() {
                    break Some(next);
                }
                let live = state.live.filter(|_| !shut_down);
                if let Some(interval) = live
                    && since.elapsed() >= interval
                {
                    let n = state.live_frames;
                    state.live_frames += 1;
                    break Some(MemoryRead::frame_at_fps(
                        u32::try_from(n).unwrap_or(u32::MAX),
                        30,
                    ));
                }
                state = match live {
                    Some(interval) => {
                        let left = interval.saturating_sub(since.elapsed());
                        self.io
                            .0
                            .wake
                            .wait_timeout(state, left)
                            .unwrap_or_else(|e| e.into_inner())
                            .0
                    }
                    None => {
                        since = Instant::now();
                        self.io
                            .0
                            .wake
                            .wait(state)
                            .unwrap_or_else(|e| e.into_inner())
                    }
                };
            };
            state.counters.reads_pending -= 1;
            if let Some(source) = state.sources.get_mut(&self.id) {
                source.pending = false;
            }
            match next {
                Some(next) => next,
                // Flushed: no sample, no flag.
                None => return Ok(ReadFlags::default()),
            }
        };
        let (data, stride, timestamp) = match next {
            MemoryRead::Sample {
                data,
                stride,
                timestamp,
            } => (data, stride, timestamp),
            MemoryRead::Frame { timestamp } => {
                let kind = self.output_type()?;
                (grey(&kind), 0, timestamp)
            }
            MemoryRead::Tick => return Ok(ReadFlags::default()),
            MemoryRead::EndOfStream => {
                return Ok(ReadFlags {
                    end_of_stream: true,
                    ..ReadFlags::default()
                });
            }
            MemoryRead::StreamError => {
                return Ok(ReadFlags {
                    error: true,
                    ..ReadFlags::default()
                });
            }
            MemoryRead::Fail(hr) => return Err(hr),
        };
        self.io.state().counters.locks_alive += 1;
        on_sample(Sample {
            data: &data,
            stride,
            timestamp,
        });
        self.io.state().counters.locks_alive -= 1;
        Ok(ReadFlags::default())
    }

    fn canceller(&self) -> Cancel {
        // `IMFSourceReader::Flush` from another thread: a pending read returns, without a
        // sample. The cancel holds a reference to the reader, so the device, until dropped.
        struct ReaderRef {
            io: MemoryIo,
            link: String,
        }
        impl Drop for ReaderRef {
            fn drop(&mut self) {
                self.io.state().unhold(&self.link);
            }
        }
        let link = {
            let mut state = self.io.state();
            let link = state
                .sources
                .get(&self.id)
                .map_or_else(|| self.device.link.to_lowercase(), |s| s.link.clone());
            state.hold(&link);
            link
        };
        let reader = ReaderRef {
            io: self.io.clone(),
            link,
        };
        let id = self.id;
        Arc::new(move || {
            let io = &reader.io;
            let mut state = io.state();
            if let Some(source) = state.sources.get_mut(&id)
                && source.pending
            {
                source.flushed = true;
                state.counters.flushes += 1;
                io.0.wake.notify_all();
            }
        })
    }
}
