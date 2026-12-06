//! The Linux camera back end: V4L2 through the `v4l` crate 0.14 (Camera 10; spec §7; *camera
//! spikes §1*).
//!
//! - **Listing** reads sysfs only ([`super::v4l2_sysfs`]): the `video<N>` nodes with index 0,
//!   their names, and the `/dev/v4l/by-id` link that is a camera's stable id where udev made
//!   one (else the node path). Nothing under `/dev` is opened to list.
//! - **Hot-plug** ([`CameraCapturer::watch`]): no inotify crate is in the tree, so a thread
//!   re-reads the sysfs listing every 2 s ([`WATCH_INTERVAL`]) and calls the callback when it
//!   changed. It opens nothing either.
//! - **Capture** ([`CameraCapturer::start`]): [`super::forbidden`] first; then, on the
//!   session's own thread, `open`, `VIDIOC_QUERYCAP` (a video capture node that streams, or
//!   `Backend("not a video capture device")`), the modes (`VIDIOC_ENUM_FMT`,
//!   `VIDIOC_ENUM_FRAMESIZES`, `VIDIOC_ENUM_FRAMEINTERVALS`), the mode [`format::choose`]
//!   picks, `VIDIOC_S_FMT` and `VIDIOC_S_PARM` (what the driver really gave is what counts),
//!   memory-mapped buffers and `VIDIOC_STREAMON`. Only then does `start` return `Ok`; any
//!   failure before it is mapped by [`super::v4l2_errors`] (`EBUSY` → `Busy`, …) and the
//!   descriptor is closed before `start` returns. The thread then dequeues, drops frames the
//!   driver flagged, paces frames faster than the target, decodes to I420
//!   ([`super::decode`]), fits to the target ([`format::fit`]) and hands them to the sink;
//!   the [`StallDetector`] reports `Stalled` / `Resumed`. `ENODEV` (unplugged) ends the session
//!   with `Ended(DeviceLost)` after the descriptor is closed.
//! - **Stop** signals the thread and joins it: the stream is stopped and the descriptor closed
//!   before [`CameraCapturer::stop`] returns, and in `Drop`.
//!
//! The spike's rules for the `v4l` crate are kept (*spikes §1.3*): `VIDIOC_QUERYCAP`,
//! `VIDIOC_ENUM_FMT`, `VIDIOC_G_FMT` and `VIDIOC_S_FMT` go through the raw ioctl (the crate's
//! wrappers panic on some driver answers); stepwise frame sizes are never expanded; the stream
//! is stopped before it is dropped; and the session body runs under `catch_unwind`, so that a
//! panic in the crate's `Drop` (an unexpected `STREAMOFF`, `munmap` or `close` failure)
//! becomes `Error` then `Ended`, with the descriptor still closed by the unwinding.
//!
//! Nothing assumes a webcam (owner decision of 2026-11-19): every format, size and rate the
//! driver enumerates is a [`Mode`] ([`CameraCapturer::modes`]); frames are never mirrored; the
//! sink does not know who consumes them; a device is opened by id, and a second consumer gets
//! `Busy` from the kernel. No frame is written anywhere: logs carry the device's name, its id
//! as [`super::id_hash`], the mode, counts and timings.
//!
//! The session logic is generic over [`V4l2Io`] / [`V4l2Device`], so that it is tested with
//! `memory::MemoryIo` (feature `fake`), which replays recorded mode lists and buffers and
//! counts what was opened. [`RealIo`] is the kernel's. The V4L2 structures stay private to
//! this file.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flaxative_video::convert::PREFER_UNCOMPRESSED;

use super::format::{self, BayerOrder, FrameInterval, Mode, PixelLayout};
use super::v4l2_errors::{self, EINVAL};
use super::{
    CameraCapturer, CameraChoice, CameraDevice, CameraEnd, CameraError, CameraOutput, CameraSink,
    CameraTarget, decode, id_hash, names, v4l2_sysfs,
};
use crate::screen::{Pacer, STALL_AFTER, StallDetector};

/// `V4L2_CAP_VIDEO_CAPTURE`: the node captures video (single-planar).
pub const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
/// `V4L2_CAP_VIDEO_CAPTURE_MPLANE`: multi-planar capture, which this back end does not do.
pub const CAP_VIDEO_CAPTURE_MPLANE: u32 = 0x0000_1000;
/// `V4L2_CAP_META_CAPTURE`: a metadata node (a UVC camera's second node).
pub const CAP_META_CAPTURE: u32 = 0x0080_0000;
/// `V4L2_CAP_STREAMING`: streaming I/O (memory-mapped buffers).
pub const CAP_STREAMING: u32 = 0x0400_0000;
/// `V4L2_CAP_DEVICE_CAPS`: `device_caps` is filled in.
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;

/// How often [`CameraCapturer::watch`] re-reads the listing.
pub const WATCH_INTERVAL: Duration = Duration::from_secs(2);
/// How long the capture thread waits for a frame before it looks at `stop` and the stall
/// detector again: the most `stop` waits for the thread.
const POLL_SLICE: Duration = Duration::from_millis(100);
/// Buffers asked of the driver (it may give more or fewer).
const BUFFERS: u32 = 4;
/// The rate assumed for a size whose rates the driver does not enumerate.
const ASSUMED_INTERVAL: FrameInterval = FrameInterval::fps(30);
/// At most this many modes are kept from one device (a stepwise driver could list many).
const MAX_MODES: usize = 512;

/// Sizes tried inside a stepwise or continuous size range (never expanded step by step).
const COMMON_SIZES: [(u32, u32); 14] = [
    (160, 120),
    (320, 180),
    (320, 240),
    (640, 360),
    (640, 480),
    (800, 600),
    (960, 540),
    (1024, 576),
    (1280, 720),
    (1280, 960),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];
/// Rates tried inside a stepwise or continuous interval range.
const COMMON_RATES: [u32; 10] = [120, 60, 50, 30, 25, 24, 20, 15, 10, 5];

/// The answer of `VIDIOC_ENUM_FRAMESIZES` for one pixel format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSizes {
    Discrete {
        width: u32,
        height: u32,
    },
    /// A range (continuous when the steps are 1).
    Stepwise {
        min_width: u32,
        max_width: u32,
        step_width: u32,
        min_height: u32,
        max_height: u32,
        step_height: u32,
    },
}

impl FrameSizes {
    fn contains(&self, width: u32, height: u32) -> bool {
        match *self {
            FrameSizes::Discrete {
                width: w,
                height: h,
            } => (w, h) == (width, height),
            FrameSizes::Stepwise {
                min_width,
                max_width,
                step_width,
                min_height,
                max_height,
                step_height,
            } => {
                on_step(width, min_width, max_width, step_width)
                    && on_step(height, min_height, max_height, step_height)
            }
        }
    }
}

/// The answer of `VIDIOC_ENUM_FRAMEINTERVALS` for one pixel format and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameIntervals {
    Discrete(FrameInterval),
    /// A range of intervals: `min` is the fastest rate, `max` the slowest.
    Stepwise {
        min: FrameInterval,
        max: FrameInterval,
        step: FrameInterval,
    },
}

/// What `VIDIOC_S_FMT` answered: the format the driver really uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixFormat {
    pub fourcc: u32,
    pub width: u32,
    pub height: u32,
    /// 0 when the driver leaves it to the format.
    pub bytes_per_line: u32,
}

/// A dequeued buffer's metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferInfo {
    /// The frame's length in the buffer (0: the whole buffer). MJPEG frames are shorter.
    pub bytes_used: u32,
    pub sequence: u32,
    /// `V4L2_BUF_FLAG_ERROR`: the driver says the frame is damaged.
    pub error: bool,
}

/// Opens V4L2 device nodes: the kernel ([`RealIo`]) or a recording
/// (`memory::MemoryIo`).
pub trait V4l2Io: Send + Sync + 'static {
    type Device: V4l2Device;

    /// `open(2)` of the node, read-write, non-blocking. The descriptor closes when the device
    /// is dropped.
    fn open(&self, node: &Path) -> io::Result<Self::Device>;

    /// Whether real cameras are forbidden ([`super::forbidden`] for the kernel's).
    fn forbidden(&self) -> Option<CameraError> {
        super::forbidden()
    }
}

/// An open V4L2 node: the ioctls the back end uses. Closed when dropped.
pub trait V4l2Device: Send + 'static {
    /// `VIDIOC_QUERYCAP`: the node's capabilities (`device_caps` where the driver fills it).
    fn capabilities(&mut self) -> io::Result<u32>;
    /// `VIDIOC_ENUM_FMT`: the capture pixel formats, as FourCCs.
    fn formats(&mut self) -> io::Result<Vec<u32>>;
    /// `VIDIOC_ENUM_FRAMESIZES` for a pixel format.
    fn frame_sizes(&mut self, fourcc: u32) -> io::Result<Vec<FrameSizes>>;
    /// `VIDIOC_ENUM_FRAMEINTERVALS` for a pixel format and size.
    fn frame_intervals(
        &mut self,
        fourcc: u32,
        width: u32,
        height: u32,
    ) -> io::Result<Vec<FrameIntervals>>;
    /// `VIDIOC_S_FMT`; returns what the driver gave.
    fn set_format(&mut self, fourcc: u32, width: u32, height: u32) -> io::Result<PixFormat>;
    /// `VIDIOC_S_PARM`; returns the interval the driver gave.
    fn set_interval(&mut self, interval: FrameInterval) -> io::Result<FrameInterval>;
    /// `VIDIOC_REQBUFS`, `mmap`, `VIDIOC_QBUF`, `VIDIOC_STREAMON`.
    fn stream_on(&mut self, buffers: u32) -> io::Result<()>;
    /// The next filled buffer, waiting at most `timeout`; `None` when none came.
    fn dequeue(&mut self, timeout: Duration) -> io::Result<Option<(BufferInfo, &[u8])>>;
    /// `VIDIOC_STREAMOFF`, buffers unmapped and freed. Harmless when not streaming.
    fn stream_off(&mut self) -> io::Result<()>;
}

/// Whether `v` is in `[min, max]` on the grid of `step` from `min` (step 0 or 1: any value).
fn on_step(v: u32, min: u32, max: u32, step: u32) -> bool {
    v >= min && v <= max && (step <= 1 || (v - min).is_multiple_of(step))
}

/// The sizes kept from one `VIDIOC_ENUM_FRAMESIZES` answer: a discrete size as it is; inside
/// a range, the common sizes and `extra` (the target) that fall on it, and its largest and
/// smallest sizes. Never every step of the range.
fn sizes_in(sizes: &FrameSizes, extra: &[(u32, u32)]) -> Vec<(u32, u32)> {
    match *sizes {
        FrameSizes::Discrete { width, height } => vec![(width, height)],
        FrameSizes::Stepwise {
            min_width,
            max_width,
            min_height,
            max_height,
            ..
        } => {
            let mut out: Vec<(u32, u32)> = COMMON_SIZES
                .iter()
                .chain(extra)
                .copied()
                .chain([(max_width, max_height), (min_width, min_height)])
                .filter(|&(w, h)| w > 0 && h > 0 && sizes.contains(w, h))
                .collect();
            out.sort_unstable();
            out.dedup();
            out
        }
    }
}

/// `a <= b` for two intervals as fractions of a second.
fn interval_le(a: FrameInterval, b: FrameInterval) -> bool {
    u64::from(a.numerator) * u64::from(b.denominator)
        <= u64::from(b.numerator) * u64::from(a.denominator)
}

/// The intervals kept from one `VIDIOC_ENUM_FRAMEINTERVALS` answer: a discrete interval as it
/// is; inside a range, its two ends and the common rates in between.
fn intervals_in(intervals: &FrameIntervals) -> Vec<FrameInterval> {
    match *intervals {
        FrameIntervals::Discrete(interval) => vec![interval],
        FrameIntervals::Stepwise { min, max, .. } => {
            let mut out = vec![min, max];
            out.extend(
                COMMON_RATES
                    .iter()
                    .map(|&fps| FrameInterval::fps(fps))
                    .filter(|&i| interval_le(min, i) && interval_le(i, max)),
            );
            out.retain(|i| i.is_valid());
            out.sort_by_key(|i| std::cmp::Reverse(i.millihertz()));
            out.dedup_by_key(|i| i.millihertz());
            out
        }
    }
}

/// Every mode `device` enumerates (formats × sizes × rates), with `extra` sizes tried inside
/// stepwise ranges. A format whose sizes the driver does not enumerate is skipped; a size
/// whose rates it does not enumerate gets [`ASSUMED_INTERVAL`].
pub fn enumerate_modes<D: V4l2Device + ?Sized>(
    device: &mut D,
    extra: &[(u32, u32)],
) -> io::Result<Vec<Mode>> {
    let mut modes = Vec::new();
    for fourcc in device.formats()? {
        let layout = PixelLayout::from_fourcc(fourcc);
        let Ok(sizes) = device.frame_sizes(fourcc) else {
            continue;
        };
        for size in &sizes {
            for (width, height) in sizes_in(size, extra) {
                let intervals: Vec<FrameInterval> = match device
                    .frame_intervals(fourcc, width, height)
                {
                    Ok(found) if !found.is_empty() => found.iter().flat_map(intervals_in).collect(),
                    _ => vec![ASSUMED_INTERVAL],
                };
                for interval in intervals {
                    let mode = Mode {
                        layout,
                        width,
                        height,
                        interval,
                    };
                    if !modes.contains(&mode) && modes.len() < MAX_MODES {
                        modes.push(mode);
                    }
                }
            }
        }
    }
    Ok(modes)
}

/// The V4L2 FourCC to ask for a layout.
fn v4l2_fourcc(layout: PixelLayout) -> u32 {
    let code = match layout {
        PixelLayout::Yuyv => b"YUYV",
        PixelLayout::Uyvy => b"UYVY",
        PixelLayout::Yvyu => b"YVYU",
        PixelLayout::Vyuy => b"VYUY",
        PixelLayout::Nv12 => b"NV12",
        PixelLayout::Nv21 => b"NV21",
        PixelLayout::I420 => b"YU12",
        PixelLayout::Yv12 => b"YV12",
        PixelLayout::P010 => b"P010",
        PixelLayout::Grey => b"GREY",
        PixelLayout::Rgb24 => b"RGB3",
        PixelLayout::Bgr24 => b"BGR3",
        PixelLayout::Bgrx => b"XR24",
        PixelLayout::Bayer(BayerOrder::Bggr) => b"BA81",
        PixelLayout::Bayer(BayerOrder::Gbrg) => b"GBRG",
        PixelLayout::Bayer(BayerOrder::Grbg) => b"GRBG",
        PixelLayout::Bayer(BayerOrder::Rggb) => b"RGGB",
        PixelLayout::Mjpeg => b"MJPG",
        PixelLayout::Other(fourcc) => return fourcc,
    };
    u32::from_le_bytes(*code)
}

/// The capabilities that matter: `device_caps` when the driver fills it, else `capabilities`.
fn effective_caps(capabilities: u32, device_caps: u32) -> u32 {
    if capabilities & CAP_DEVICE_CAPS != 0 && device_caps != 0 {
        device_caps
    } else {
        capabilities
    }
}

/// Drops frames that come faster than the target rate. A device at or below the target
/// passes every frame; above it, a [`Pacer`] at the target rate admits a frame up to half a
/// device interval early, so that jitter does not drop frames the rate allows.
struct FrameGate {
    pacer: Option<Pacer>,
    slack: Duration,
}

impl FrameGate {
    fn new(device: FrameInterval, fps: u32, now: Instant) -> FrameGate {
        let faster = device.millihertz() * 100 > u64::from(fps) * 1000 * 101;
        let slack = if device.is_valid() {
            Duration::from_nanos(
                u64::from(device.numerator) * 1_000_000_000 / u64::from(device.denominator) / 2,
            )
        } else {
            Duration::ZERO
        };
        FrameGate {
            pacer: faster.then(|| Pacer::new(fps, now)),
            slack,
        }
    }

    fn admit(&mut self, now: Instant) -> bool {
        match &mut self.pacer {
            None => true,
            Some(pacer) => pacer.tick(now + self.slack),
        }
    }
}

/// What the driver agreed to.
#[derive(Clone, Copy, Debug)]
struct Negotiated {
    layout: PixelLayout,
    width: u32,
    height: u32,
    stride: u32,
    interval: FrameInterval,
    fps: u32,
}

/// Capabilities, modes, format, rate and buffers, up to `STREAMON`.
fn negotiate<D: V4l2Device>(
    device: &mut D,
    target: CameraTarget,
) -> Result<Negotiated, CameraError> {
    let caps = device
        .capabilities()
        .map_err(|e| v4l2_errors::from_io(&e, "VIDIOC_QUERYCAP"))?;
    if caps & CAP_VIDEO_CAPTURE == 0 || caps & CAP_STREAMING == 0 {
        return Err(CameraError::Backend("not a video capture device".into()));
    }
    let modes = enumerate_modes(device, &[(target.width, target.height)])
        .map_err(|e| v4l2_errors::from_io(&e, "VIDIOC_ENUM_FMT"))?;
    let mode = format::choose(&modes, target, PREFER_UNCOMPRESSED)
        .ok_or_else(|| CameraError::Backend("the camera offers no usable mode".into()))?;
    let given = device
        .set_format(v4l2_fourcc(mode.layout), mode.width, mode.height)
        .map_err(|e| v4l2_errors::from_io(&e, "VIDIOC_S_FMT"))?;
    let layout = PixelLayout::from_fourcc(given.fourcc);
    if !layout.is_decodable() || given.width == 0 || given.height == 0 {
        return Err(CameraError::Backend(
            "the camera gave a format it cannot be read in".into(),
        ));
    }
    let interval = match device.set_interval(mode.interval) {
        Ok(interval) if interval.is_valid() => interval,
        Ok(_) => mode.interval,
        // Busy or gone is an answer; anything else (`ENOTTY`, `EINVAL`: a driver without
        // `VIDIOC_S_PARM`) leaves the driver's rate, assumed to be the mode's.
        Err(e) => match v4l2_errors::from_io(&e, "VIDIOC_S_PARM") {
            error @ (CameraError::Busy | CameraError::NotFound | CameraError::NotAllowed) => {
                return Err(error);
            }
            _ => mode.interval,
        },
    };
    device
        .stream_on(BUFFERS)
        .map_err(|e| v4l2_errors::from_io(&e, "VIDIOC_STREAMON"))?;
    let stride = match (given.bytes_per_line, layout.min_stride(given.width)) {
        (0, 0) => given.width,
        (0, minimum) => minimum,
        (stride, _) => stride,
    };
    Ok(Negotiated {
        layout,
        width: given.width,
        height: given.height,
        stride,
        interval,
        fps: target.fps.min(interval.rounded_fps()).max(1),
    })
}

/// Shared between a capturer and its session's thread.
struct Control {
    stop: AtomicBool,
    /// Set once the session ended by itself and closed the device, before `Ended` is sent:
    /// a `start` after `Ended` then joins the thread instead of answering `AlreadyStarted`.
    ended: AtomicBool,
    frames: AtomicU64,
    dropped: AtomicU64,
    stall_after: Duration,
}

/// How a session's body ended.
enum Outcome {
    /// Failed before `start` returned: nothing was delivered.
    Failed(CameraError),
    /// `stop` asked for it.
    Stopped,
    /// Ended by itself (`Error` with the text first, if any).
    Ended(Option<String>),
}

const PANICKED: &str = "the camera back end panicked";

/// The session's thread: [`session`] under `catch_unwind`, then what the sink or `start`
/// must hear. The device is closed by the time anything is reported.
fn run_session<I: V4l2Io>(
    io: Arc<I>,
    node: PathBuf,
    target: CameraTarget,
    control: Arc<Control>,
    ready: mpsc::Sender<Result<(), CameraError>>,
    mut sink: CameraSink,
) {
    let mut started = false;
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        session(
            &*io,
            &node,
            target,
            &control,
            &ready,
            &mut started,
            &mut sink,
        )
    }));
    let stopped = control.stop.load(Ordering::Acquire);
    match outcome {
        Ok(Outcome::Failed(error)) => {
            let _ = ready.send(Err(error));
        }
        Ok(Outcome::Stopped) => {}
        Ok(Outcome::Ended(error)) => {
            control.ended.store(true, Ordering::Release);
            if let Some(text) = error {
                sink(CameraOutput::Error(text));
            }
            sink(CameraOutput::Ended(CameraEnd::DeviceLost));
        }
        Err(_) if !started => {
            let _ = ready.send(Err(CameraError::Backend(PANICKED.into())));
        }
        Err(_) if stopped => {}
        Err(_) => {
            control.ended.store(true, Ordering::Release);
            sink(CameraOutput::Error(PANICKED.into()));
            sink(CameraOutput::Ended(CameraEnd::DeviceLost));
        }
    }
}

fn session<I: V4l2Io>(
    io: &I,
    node: &Path,
    target: CameraTarget,
    control: &Control,
    ready: &mpsc::Sender<Result<(), CameraError>>,
    started: &mut bool,
    sink: &mut CameraSink,
) -> Outcome {
    let opening = Instant::now();
    let mut device = match io.open(node) {
        Ok(device) => device,
        Err(e) => return Outcome::Failed(v4l2_errors::from_io(&e, "open")),
    };
    let negotiated = match negotiate(&mut device, target) {
        Ok(negotiated) => negotiated,
        // The device is dropped, so closed, on the way out.
        Err(error) => return Outcome::Failed(error),
    };
    tracing::info!(
        layout = ?negotiated.layout,
        width = negotiated.width,
        height = negotiated.height,
        fps = negotiated.fps,
        setup_ms = opening.elapsed().as_millis() as u64,
        "camera streaming"
    );
    *started = true;
    let outcome = if ready.send(Ok(())).is_err() {
        Outcome::Stopped
    } else {
        capture(&mut device, negotiated, target, control, sink)
    };
    // Stopped first: the drop's own `STREAMOFF` then has nothing to do (*spikes §1.3*).
    let _ = device.stream_off();
    drop(device);
    tracing::info!(
        frames = control.frames.load(Ordering::Relaxed),
        dropped = control.dropped.load(Ordering::Relaxed),
        "camera closed"
    );
    outcome
}

/// The capture loop, until `stop` or the device ends it.
fn capture<D: V4l2Device>(
    device: &mut D,
    negotiated: Negotiated,
    target: CameraTarget,
    control: &Control,
    sink: &mut CameraSink,
) -> Outcome {
    let started = Instant::now();
    let (width, height) = format::fitted_size(negotiated.width, negotiated.height, target);
    sink(CameraOutput::Started {
        width,
        height,
        fps: negotiated.fps,
    });
    let mut gate = FrameGate::new(negotiated.interval, negotiated.fps, started);
    let mut stall = StallDetector::new(control.stall_after, started);
    let mut reported_bad = false;
    loop {
        if control.stop.load(Ordering::Acquire) {
            return Outcome::Stopped;
        }
        let (info, data) = match device.dequeue(POLL_SLICE) {
            Ok(Some(buffer)) => buffer,
            Ok(None) => {
                if stall.poll(Instant::now()).is_some() {
                    sink(CameraOutput::Stalled);
                }
                continue;
            }
            Err(e) if v4l2_errors::is_transient(e.raw_os_error()) => continue,
            Err(e) if v4l2_errors::is_device_gone(e.raw_os_error()) => {
                return Outcome::Ended(None);
            }
            Err(e) => {
                return Outcome::Ended(Some(format!(
                    "VIDIOC_DQBUF: {}",
                    v4l2_errors::name(e.raw_os_error())
                )));
            }
        };
        let now = Instant::now();
        if stall.frame(now).is_some() {
            sink(CameraOutput::Resumed);
        }
        if info.error {
            control.dropped.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        if !gate.admit(now) {
            continue;
        }
        let used = match info.bytes_used as usize {
            0 => data.len(),
            used => used.min(data.len()),
        };
        let timestamp_us = now.duration_since(started).as_micros() as i64;
        match decode::to_i420(
            negotiated.layout,
            negotiated.width,
            negotiated.height,
            negotiated.stride,
            &data[..used],
            timestamp_us,
        ) {
            Ok(frame) => {
                control.frames.fetch_add(1, Ordering::Relaxed);
                sink(CameraOutput::Frame(format::fit(&frame, target)));
            }
            Err(error) => {
                control.dropped.fetch_add(1, Ordering::Relaxed);
                if !reported_bad {
                    reported_bad = true;
                    sink(CameraOutput::Error(format!(
                        "a camera frame did not decode: {error}"
                    )));
                }
            }
        }
    }
}

/// The hot-plug watcher's thread and its callback.
struct Watcher {
    callback: Arc<Mutex<Box<dyn Fn() + Send>>>,
    /// Dropping it ends the thread.
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The V4L2 [`CameraCapturer`]. [`V4l2Camera::new`] is the kernel's; tests build one over
/// `memory::MemoryIo` and a temporary sysfs tree with [`V4l2Camera::with_io`].
pub struct V4l2Camera<I: V4l2Io = RealIo> {
    io: Arc<I>,
    root: PathBuf,
    stall_after: Duration,
    watch_interval: Duration,
    session: Option<(Arc<Control>, JoinHandle<()>)>,
    last: Option<Arc<Control>>,
    watcher: Option<Watcher>,
}

impl V4l2Camera<RealIo> {
    /// The kernel's cameras: sysfs under `/`, devices under `/dev`.
    #[must_use]
    pub fn new() -> Self {
        V4l2Camera::with_io(RealIo, "/")
    }
}

impl Default for V4l2Camera<RealIo> {
    fn default() -> Self {
        Self::new()
    }
}

impl<I: V4l2Io> V4l2Camera<I> {
    /// A capturer that lists from `root/sys/class/video4linux` and `root/dev/v4l/by-id` and
    /// opens nodes through `io`.
    pub fn with_io(io: I, root: impl Into<PathBuf>) -> Self {
        V4l2Camera {
            io: Arc::new(io),
            root: root.into(),
            stall_after: STALL_AFTER,
            watch_interval: WATCH_INTERVAL,
            session: None,
            last: None,
            watcher: None,
        }
    }

    /// How long without a frame counts as a stall, for sessions started after this.
    pub fn set_stall_after(&mut self, after: Duration) {
        self.stall_after = after;
    }

    /// How often a watcher started after this re-reads the listing.
    pub fn set_watch_interval(&mut self, interval: Duration) {
        self.watch_interval = interval;
    }

    /// Frames of the running or last session that were dropped: flagged by the driver or
    /// undecodable (a damaged MJPEG frame).
    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.last
            .as_ref()
            .map_or(0, |control| control.dropped.load(Ordering::Relaxed))
    }

    /// The listing, as `(device, node)`.
    fn cameras(&self) -> Vec<(CameraDevice, PathBuf)> {
        v4l2_sysfs::list(&self.root)
            .into_iter()
            .map(|(name, node, by_id)| {
                let id = by_id
                    .as_deref()
                    .unwrap_or(&node)
                    .to_string_lossy()
                    .into_owned();
                let name = names::display(&name, &id);
                (CameraDevice { id, name }, node)
            })
            .collect()
    }

    fn resolve(&self, choice: &CameraChoice) -> Result<(CameraDevice, PathBuf), CameraError> {
        let mut cameras = self.cameras().into_iter();
        match choice {
            CameraChoice::Default => cameras.next(),
            CameraChoice::Device(id) => cameras.find(|(device, _)| &device.id == id),
        }
        .ok_or(CameraError::NotFound)
    }

    /// Joins a session that ended by itself (its thread has closed the device and at most
    /// still hands `Ended` to the sink).
    fn reap(&mut self) {
        let ended = self.session.as_ref().is_some_and(|(control, thread)| {
            thread.is_finished() || control.ended.load(Ordering::Acquire)
        });
        if ended && let Some((_, thread)) = self.session.take() {
            let _ = thread.join();
        }
    }
}

impl<I: V4l2Io> CameraCapturer for V4l2Camera<I> {
    fn list(&mut self) -> Result<Vec<CameraDevice>, CameraError> {
        Ok(self
            .cameras()
            .into_iter()
            .map(|(device, _)| device)
            .collect())
    }

    fn watch(&mut self, on_change: Box<dyn Fn() + Send>) -> Result<(), CameraError> {
        if let Some(watcher) = &self.watcher {
            *watcher.callback.lock().unwrap_or_else(|e| e.into_inner()) = on_change;
            return Ok(());
        }
        let callback = Arc::new(Mutex::new(on_change));
        let (stop, stopped) = mpsc::channel::<()>();
        let root = self.root.clone();
        let interval = self.watch_interval;
        let thread_callback = callback.clone();
        // Read before returning, so that a change right after `watch` is one.
        let mut last = v4l2_sysfs::list(&root);
        let thread = std::thread::Builder::new()
            .name("v4l2-camera-watch".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(interval) {
                    let now = v4l2_sysfs::list(&root);
                    if now != last {
                        last = now;
                        let callback = thread_callback.lock().unwrap_or_else(|e| e.into_inner());
                        callback();
                    }
                }
            })
            .map_err(|e| CameraError::Backend(format!("cannot watch the cameras: {e}")))?;
        self.watcher = Some(Watcher {
            callback,
            stop: Some(stop),
            thread: Some(thread),
        });
        Ok(())
    }

    fn modes(&mut self, device: &CameraChoice) -> Result<Vec<Mode>, CameraError> {
        if let Some(error) = self.io.forbidden() {
            return Err(error);
        }
        let (_, node) = self.resolve(device)?;
        let io = &*self.io;
        catch_unwind(AssertUnwindSafe(|| {
            let mut device = io
                .open(&node)
                .map_err(|e| v4l2_errors::from_io(&e, "open"))?;
            // Closed (dropped) before returning, never streamed.
            enumerate_modes(&mut device, &[])
                .map_err(|e| v4l2_errors::from_io(&e, "VIDIOC_ENUM_FMT"))
        }))
        .unwrap_or_else(|_| Err(CameraError::Backend(PANICKED.into())))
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
        let (camera, node) = self.resolve(device)?;
        tracing::info!(
            camera = %camera.name,
            id = %id_hash(&camera.id),
            width = target.width,
            height = target.height,
            fps = target.fps,
            "opening camera"
        );
        let control = Arc::new(Control {
            stop: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            frames: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            stall_after: self.stall_after,
        });
        let (ready, answer) = mpsc::channel();
        let thread = {
            let io = self.io.clone();
            let control = control.clone();
            std::thread::Builder::new()
                .name("v4l2-camera".into())
                .spawn(move || run_session(io, node, target, control, ready, sink))
                .map_err(|e| CameraError::Backend(format!("cannot start capturing: {e}")))?
        };
        let result = answer
            .recv()
            .unwrap_or_else(|_| Err(CameraError::Backend(PANICKED.into())));
        match result {
            Ok(()) => {
                self.last = Some(control.clone());
                self.session = Some((control, thread));
                Ok(())
            }
            Err(error) => {
                // The device is closed and the sink dropped before this returns.
                let _ = thread.join();
                tracing::info!(camera = %camera.name, %error, "camera did not start");
                Err(error)
            }
        }
    }

    fn stop(&mut self) {
        if let Some((control, thread)) = self.session.take() {
            control.stop.store(true, Ordering::Release);
            // The thread closes the device before it ends.
            let _ = thread.join();
        }
    }
}

impl<I: V4l2Io> Drop for V4l2Camera<I> {
    fn drop(&mut self) {
        self.stop();
        self.watcher = None;
    }
}

/// `poll(2)`'s `POLLIN`.
const POLLIN: i16 = 0x0001;

/// The kernel's V4L2 nodes, through the `v4l` crate.
#[derive(Clone, Copy, Debug, Default)]
pub struct RealIo;

impl V4l2Io for RealIo {
    type Device = RealDevice;

    fn open(&self, node: &Path) -> io::Result<RealDevice> {
        Ok(RealDevice {
            stream: None,
            device: v4l::Device::with_path(node)?,
        })
    }
}

/// An open V4L2 node. Field order matters: the stream (which unmaps and frees the buffers)
/// drops before the device; the descriptor closes when the last of them is dropped.
pub struct RealDevice {
    stream: Option<v4l::io::mmap::Stream<'static>>,
    device: v4l::Device,
}

impl RealDevice {
    fn fd(&self) -> std::os::raw::c_int {
        self.device.handle().fd()
    }

    /// A raw ioctl on the node.
    ///
    /// # Safety
    ///
    /// `arg` must point to a live, writable value of the type `request` reads and writes.
    unsafe fn ioctl<T>(
        &self,
        request: v4l::v4l2::vidioc::_IOC_TYPE,
        arg: &mut T,
    ) -> io::Result<()> {
        // SAFETY: the descriptor is open for the life of `self.device`; the caller guarantees
        // that `arg` is the type `request` expects.
        unsafe { v4l::v4l2::ioctl(self.fd(), request, std::ptr::from_mut(arg).cast()) }
    }

    fn empty_format() -> v4l::v4l_sys::v4l2_format {
        // SAFETY: `v4l2_format` is a C struct of integers and a union of such structs, for
        // which all zeroes is a valid value.
        let mut format: v4l::v4l_sys::v4l2_format = unsafe { std::mem::zeroed() };
        format.type_ = v4l::buffer::Type::VideoCapture as u32;
        format
    }
}

impl V4l2Device for RealDevice {
    fn capabilities(&mut self) -> io::Result<u32> {
        // `Device::query_caps` panics on a card name that is not UTF-8 (*spikes §1.3*).
        // SAFETY: `v4l2_capability` is a C struct of integers and byte arrays, for which all
        // zeroes is a valid value.
        let mut caps: v4l::v4l_sys::v4l2_capability = unsafe { std::mem::zeroed() };
        // SAFETY: VIDIOC_QUERYCAP writes one `v4l2_capability`.
        unsafe { self.ioctl(v4l::v4l2::vidioc::VIDIOC_QUERYCAP, &mut caps)? };
        Ok(effective_caps(caps.capabilities, caps.device_caps))
    }

    fn formats(&mut self) -> io::Result<Vec<u32>> {
        // `Capture::enum_formats` panics on a description that is not UTF-8 (*spikes §1.3*).
        let mut formats = Vec::new();
        for index in 0..64 {
            // SAFETY: `v4l2_fmtdesc` is a C struct of integers and byte arrays, for which all
            // zeroes is a valid value.
            let mut desc: v4l::v4l_sys::v4l2_fmtdesc = unsafe { std::mem::zeroed() };
            desc.index = index;
            desc.type_ = v4l::buffer::Type::VideoCapture as u32;
            // SAFETY: VIDIOC_ENUM_FMT reads and writes one `v4l2_fmtdesc`.
            match unsafe { self.ioctl(v4l::v4l2::vidioc::VIDIOC_ENUM_FMT, &mut desc) } {
                Ok(()) => formats.push(desc.pixelformat),
                Err(e) if e.raw_os_error() == Some(EINVAL) => break,
                Err(e) if index == 0 => return Err(e),
                Err(_) => break,
            }
        }
        Ok(formats)
    }

    fn frame_sizes(&mut self, fourcc: u32) -> io::Result<Vec<FrameSizes>> {
        use v4l::framesize::FrameSizeEnum;
        use v4l::video::Capture;
        let sizes = self.device.enum_framesizes(v4l::FourCC::from(fourcc))?;
        Ok(sizes
            .into_iter()
            .map(|size| match size.size {
                FrameSizeEnum::Discrete(d) => FrameSizes::Discrete {
                    width: d.width,
                    height: d.height,
                },
                // Kept as a range: `to_discrete` panics on a step of 0 (*spikes §1.3*).
                FrameSizeEnum::Stepwise(s) => FrameSizes::Stepwise {
                    min_width: s.min_width,
                    max_width: s.max_width,
                    step_width: s.step_width,
                    min_height: s.min_height,
                    max_height: s.max_height,
                    step_height: s.step_height,
                },
            })
            .collect())
    }

    fn frame_intervals(
        &mut self,
        fourcc: u32,
        width: u32,
        height: u32,
    ) -> io::Result<Vec<FrameIntervals>> {
        use v4l::frameinterval::FrameIntervalEnum;
        use v4l::video::Capture;
        let fraction = |f: v4l::Fraction| FrameInterval {
            numerator: f.numerator,
            denominator: f.denominator,
        };
        let intervals =
            self.device
                .enum_frameintervals(v4l::FourCC::from(fourcc), width, height)?;
        Ok(intervals
            .into_iter()
            .map(|interval| match interval.interval {
                FrameIntervalEnum::Discrete(f) => FrameIntervals::Discrete(fraction(f)),
                FrameIntervalEnum::Stepwise(s) => FrameIntervals::Stepwise {
                    min: fraction(s.min),
                    max: fraction(s.max),
                    step: fraction(s.step),
                },
            })
            .collect())
    }

    fn set_format(&mut self, fourcc: u32, width: u32, height: u32) -> io::Result<PixFormat> {
        // `Capture::format` / `set_format` panic on a colour space the crate does not know
        // (*spikes §1.3*): the raw ioctls, reading `fmt.pix` only.
        let mut format = Self::empty_format();
        // SAFETY: VIDIOC_G_FMT reads and writes one `v4l2_format` whose `type_` is set.
        unsafe { self.ioctl(v4l::v4l2::vidioc::VIDIOC_G_FMT, &mut format)? };
        // SAFETY: `type_` is VIDEO_CAPTURE, for which the kernel fills the `pix` member; every
        // bit pattern is a valid `v4l2_pix_format` (integers only).
        let mut pix = unsafe { format.fmt.pix };
        pix.pixelformat = fourcc;
        pix.width = width;
        pix.height = height;
        pix.bytesperline = 0;
        pix.sizeimage = 0;
        format.fmt.pix = pix;
        // SAFETY: VIDIOC_S_FMT reads and writes one `v4l2_format` whose `type_` is set.
        unsafe { self.ioctl(v4l::v4l2::vidioc::VIDIOC_S_FMT, &mut format)? };
        // SAFETY: as above.
        let pix = unsafe { format.fmt.pix };
        Ok(PixFormat {
            fourcc: pix.pixelformat,
            width: pix.width,
            height: pix.height,
            bytes_per_line: pix.bytesperline,
        })
    }

    fn set_interval(&mut self, interval: FrameInterval) -> io::Result<FrameInterval> {
        use v4l::video::Capture;
        use v4l::video::capture::Parameters;
        let params = self.device.set_params(&Parameters::new(v4l::Fraction::new(
            interval.numerator,
            interval.denominator,
        )))?;
        Ok(FrameInterval {
            numerator: params.interval.numerator,
            denominator: params.interval.denominator,
        })
    }

    fn stream_on(&mut self, buffers: u32) -> io::Result<()> {
        use v4l::io::traits::{CaptureStream, Stream};
        let mut stream = v4l::io::mmap::Stream::with_buffers(
            &self.device,
            v4l::buffer::Type::VideoCapture,
            buffers,
        )?;
        stream.set_timeout(Duration::from_secs(1));
        // `Stream::next` queues every buffer and starts streaming on its first call, and then
        // re-queues the buffer it handed out last (`arena_index`, 0 at first) before each
        // dequeue. Queue every buffer but 0 here and start streaming, so that `STREAMON`'s
        // answer (`EBUSY`, …) is `start`'s, and the first `next` queues buffer 0.
        for index in 1..32 {
            match CaptureStream::queue(&mut stream, index) {
                Ok(()) => {}
                Err(e) if index > 1 && e.raw_os_error() == Some(EINVAL) => break,
                Err(e) => return Err(e),
            }
        }
        Stream::start(&mut stream)?;
        self.stream = Some(stream);
        Ok(())
    }

    fn dequeue(&mut self, timeout: Duration) -> io::Result<Option<(BufferInfo, &[u8])>> {
        use v4l::io::traits::CaptureStream;
        if self.stream.is_none() {
            return Err(io::Error::from_raw_os_error(EINVAL));
        }
        // Wait here, not in `next`: a `next` that times out has re-queued its buffer already,
        // and the following one would queue it twice.
        let millis = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        if self.device.handle().poll(POLLIN, millis)? == 0 {
            return Ok(None);
        }
        let Some(stream) = self.stream.as_mut() else {
            return Err(io::Error::from_raw_os_error(EINVAL));
        };
        let (data, meta) = CaptureStream::next(stream)?;
        Ok(Some((
            BufferInfo {
                bytes_used: meta.bytesused,
                sequence: meta.sequence,
                error: meta.flags.contains(v4l::buffer::Flags::ERROR),
            },
            data,
        )))
    }

    fn stream_off(&mut self) -> io::Result<()> {
        use v4l::io::traits::Stream;
        match self.stream.take() {
            Some(mut stream) => {
                let result = Stream::stop(&mut stream);
                drop(stream);
                result
            }
            None => Ok(()),
        }
    }
}

#[cfg(feature = "fake")]
pub mod memory {
    //! An in-memory [`V4l2Io`] (feature `fake`): recorded mode lists and buffers replayed,
    //! scripted failures at each step, and counters of what was opened and streamed. Not a
    //! camera, and nothing under `/dev` is touched: the nodes are only names.

    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    use super::super::format::{FrameInterval, Mode};
    use super::super::v4l2_errors::{EINVAL, ENOENT};
    use super::super::{CameraError, forbidden_by};
    use super::{
        BufferInfo, CAP_STREAMING, CAP_VIDEO_CAPTURE, FrameIntervals, FrameSizes, PixFormat,
        V4l2Device, V4l2Io, v4l2_fourcc,
    };

    /// A format's sizes, each with its intervals, by size.
    type Sizes = BTreeMap<(u32, u32), Vec<FrameIntervals>>;

    /// One pixel format of a [`MemoryDevice`]: its sizes, each with its intervals.
    #[derive(Clone, Debug)]
    pub struct MemoryFormat {
        pub fourcc: u32,
        pub sizes: Vec<(FrameSizes, Vec<FrameIntervals>)>,
    }

    /// One step of a [`MemoryDevice`]'s stream.
    #[derive(Clone, Debug)]
    pub enum MemoryFrame {
        /// A filled buffer (its whole length used).
        Buffer(Vec<u8>),
        /// A buffer the driver flagged `V4L2_BUF_FLAG_ERROR`.
        Flagged(Vec<u8>),
        /// `VIDIOC_DQBUF` fails with this `errno`.
        Errno(i32),
        /// No buffer for this long.
        Silence(Duration),
    }

    /// A recorded device: what it enumerates, what it gives, where it fails, what it streams.
    #[derive(Clone, Debug)]
    pub struct MemoryDevice {
        pub capabilities: u32,
        pub formats: Vec<MemoryFormat>,
        /// The size `VIDIOC_S_FMT` gives instead of the one asked.
        pub gives_size: Option<(u32, u32)>,
        /// The interval `VIDIOC_S_PARM` gives instead of the one asked.
        pub gives_interval: Option<FrameInterval>,
        pub fail_open: Option<i32>,
        pub fail_set_format: Option<i32>,
        pub fail_set_interval: Option<i32>,
        pub fail_stream_on: Option<i32>,
        /// The stream, in order; then again from the start if `repeat`, else silence.
        pub frames: Vec<MemoryFrame>,
        pub repeat: bool,
        /// The time each buffer takes to arrive.
        pub frame_every: Duration,
    }

    impl MemoryDevice {
        /// A capture node offering exactly `modes` (discrete sizes and rates), streaming
        /// nothing until [`MemoryDevice::frames`] is set, at the first mode's rate.
        #[must_use]
        pub fn webcam(modes: &[Mode]) -> MemoryDevice {
            let mut grouped: BTreeMap<(usize, u32), Sizes> = BTreeMap::new();
            let mut order: Vec<u32> = Vec::new();
            for mode in modes {
                let fourcc = v4l2_fourcc(mode.layout);
                if !order.contains(&fourcc) {
                    order.push(fourcc);
                }
                let at = order.iter().position(|&f| f == fourcc).unwrap_or(0);
                grouped
                    .entry((at, fourcc))
                    .or_default()
                    .entry((mode.width, mode.height))
                    .or_default()
                    .push(FrameIntervals::Discrete(mode.interval));
            }
            let formats = grouped
                .into_iter()
                .map(|((_, fourcc), sizes)| MemoryFormat {
                    fourcc,
                    sizes: sizes
                        .into_iter()
                        .map(|((width, height), intervals)| {
                            (FrameSizes::Discrete { width, height }, intervals)
                        })
                        .collect(),
                })
                .collect();
            let frame_every = modes.first().filter(|m| m.interval.is_valid()).map_or(
                Duration::from_millis(33),
                |m| {
                    Duration::from_nanos(
                        u64::from(m.interval.numerator) * 1_000_000_000
                            / u64::from(m.interval.denominator),
                    )
                },
            );
            MemoryDevice {
                capabilities: CAP_VIDEO_CAPTURE | CAP_STREAMING,
                formats,
                gives_size: None,
                gives_interval: None,
                fail_open: None,
                fail_set_format: None,
                fail_set_interval: None,
                fail_stream_on: None,
                frames: Vec::new(),
                repeat: true,
                frame_every,
            }
        }
    }

    #[derive(Default)]
    struct State {
        devices: Vec<(PathBuf, MemoryDevice)>,
        forbid: Option<CameraError>,
        opened: u64,
        opened_nodes: Vec<PathBuf>,
        open_now: usize,
        streaming_now: usize,
        stream_ons: u64,
        asked_format: Option<(u32, u32, u32)>,
        asked_interval: Option<FrameInterval>,
    }

    /// The in-memory I/O. `Clone`: every clone sees the same devices and counters.
    #[derive(Clone, Default)]
    pub struct MemoryIo {
        state: Arc<Mutex<State>>,
    }

    impl MemoryIo {
        #[must_use]
        pub fn new() -> MemoryIo {
            MemoryIo::default()
        }

        fn lock(&self) -> MutexGuard<'_, State> {
            self.state.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// The device behind `node` (replacing one already there).
        pub fn add(&self, node: impl Into<PathBuf>, device: MemoryDevice) {
            let node = node.into();
            let mut state = self.lock();
            state.devices.retain(|(n, _)| *n != node);
            state.devices.push((node, device));
        }

        /// Answers [`V4l2Io::forbidden`] as the real one would with `value` in
        /// `FLUXER_CAMERA_FORBID`.
        pub fn forbid(&self, value: Option<&OsStr>) {
            self.lock().forbid = forbidden_by(value);
        }

        /// Successful opens so far.
        #[must_use]
        pub fn opened(&self) -> u64 {
            self.lock().opened
        }

        /// The nodes opened, in order.
        #[must_use]
        pub fn opened_nodes(&self) -> Vec<PathBuf> {
            self.lock().opened_nodes.clone()
        }

        /// Descriptors open now.
        #[must_use]
        pub fn open_now(&self) -> usize {
            self.lock().open_now
        }

        /// Devices streaming now.
        #[must_use]
        pub fn streaming_now(&self) -> usize {
            self.lock().streaming_now
        }

        /// Successful `STREAMON`s so far.
        #[must_use]
        pub fn stream_ons(&self) -> u64 {
            self.lock().stream_ons
        }

        /// The last `VIDIOC_S_FMT` asked: FourCC, width, height.
        #[must_use]
        pub fn asked_format(&self) -> Option<(u32, u32, u32)> {
            self.lock().asked_format
        }

        /// The last `VIDIOC_S_PARM` asked.
        #[must_use]
        pub fn asked_interval(&self) -> Option<FrameInterval> {
            self.lock().asked_interval
        }
    }

    impl V4l2Io for MemoryIo {
        type Device = MemoryHandle;

        fn open(&self, node: &Path) -> io::Result<MemoryHandle> {
            let mut state = self.lock();
            let device = state
                .devices
                .iter()
                .find(|(n, _)| n == node)
                .map(|(_, d)| d.clone())
                .ok_or_else(|| io::Error::from_raw_os_error(ENOENT))?;
            if let Some(errno) = device.fail_open {
                return Err(io::Error::from_raw_os_error(errno));
            }
            state.opened += 1;
            state.open_now += 1;
            state.opened_nodes.push(node.to_path_buf());
            Ok(MemoryHandle {
                io: self.clone(),
                device,
                streaming: false,
                at: 0,
                silence_until: None,
                sequence: 0,
            })
        }

        fn forbidden(&self) -> Option<CameraError> {
            self.lock().forbid.clone()
        }
    }

    /// An open [`MemoryDevice`]; counted closed when dropped.
    pub struct MemoryHandle {
        io: MemoryIo,
        device: MemoryDevice,
        streaming: bool,
        at: usize,
        silence_until: Option<Instant>,
        sequence: u32,
    }

    impl MemoryHandle {
        fn format(&self, fourcc: u32) -> io::Result<&MemoryFormat> {
            self.device
                .formats
                .iter()
                .find(|f| f.fourcc == fourcc)
                .ok_or_else(|| io::Error::from_raw_os_error(EINVAL))
        }
    }

    impl V4l2Device for MemoryHandle {
        fn capabilities(&mut self) -> io::Result<u32> {
            Ok(self.device.capabilities)
        }

        fn formats(&mut self) -> io::Result<Vec<u32>> {
            Ok(self.device.formats.iter().map(|f| f.fourcc).collect())
        }

        fn frame_sizes(&mut self, fourcc: u32) -> io::Result<Vec<FrameSizes>> {
            Ok(self.format(fourcc)?.sizes.iter().map(|(s, _)| *s).collect())
        }

        fn frame_intervals(
            &mut self,
            fourcc: u32,
            width: u32,
            height: u32,
        ) -> io::Result<Vec<FrameIntervals>> {
            self.format(fourcc)?
                .sizes
                .iter()
                .find(|(s, _)| s.contains(width, height))
                .map(|(_, intervals)| intervals.clone())
                .ok_or_else(|| io::Error::from_raw_os_error(EINVAL))
        }

        fn set_format(&mut self, fourcc: u32, width: u32, height: u32) -> io::Result<PixFormat> {
            self.io.lock().asked_format = Some((fourcc, width, height));
            if let Some(errno) = self.device.fail_set_format {
                return Err(io::Error::from_raw_os_error(errno));
            }
            let (width, height) = self.device.gives_size.unwrap_or((width, height));
            Ok(PixFormat {
                fourcc,
                width,
                height,
                bytes_per_line: 0,
            })
        }

        fn set_interval(&mut self, interval: FrameInterval) -> io::Result<FrameInterval> {
            self.io.lock().asked_interval = Some(interval);
            if let Some(errno) = self.device.fail_set_interval {
                return Err(io::Error::from_raw_os_error(errno));
            }
            Ok(self.device.gives_interval.unwrap_or(interval))
        }

        fn stream_on(&mut self, _buffers: u32) -> io::Result<()> {
            if let Some(errno) = self.device.fail_stream_on {
                return Err(io::Error::from_raw_os_error(errno));
            }
            if !self.streaming {
                self.streaming = true;
                let mut state = self.io.lock();
                state.streaming_now += 1;
                state.stream_ons += 1;
            }
            Ok(())
        }

        fn dequeue(&mut self, timeout: Duration) -> io::Result<Option<(BufferInfo, &[u8])>> {
            if !self.streaming {
                return Err(io::Error::from_raw_os_error(EINVAL));
            }
            if let Some(until) = self.silence_until {
                let now = Instant::now();
                if now < until {
                    std::thread::sleep(timeout.min(until - now));
                    return Ok(None);
                }
                self.silence_until = None;
            }
            if self.at >= self.device.frames.len() {
                if self.device.repeat && !self.device.frames.is_empty() {
                    self.at = 0;
                } else {
                    std::thread::sleep(timeout);
                    return Ok(None);
                }
            }
            let at = self.at;
            self.at += 1;
            match &self.device.frames[at] {
                MemoryFrame::Silence(duration) => {
                    self.silence_until = Some(Instant::now() + *duration);
                    Ok(None)
                }
                MemoryFrame::Errno(errno) => Err(io::Error::from_raw_os_error(*errno)),
                MemoryFrame::Buffer(_) | MemoryFrame::Flagged(_) => {
                    std::thread::sleep(self.device.frame_every.min(timeout));
                    self.sequence = self.sequence.wrapping_add(1);
                    let (data, error) = match &self.device.frames[at] {
                        MemoryFrame::Flagged(data) => (data, true),
                        MemoryFrame::Buffer(data) => (data, false),
                        _ => return Ok(None),
                    };
                    Ok(Some((
                        BufferInfo {
                            bytes_used: u32::try_from(data.len()).unwrap_or(u32::MAX),
                            sequence: self.sequence,
                            error,
                        },
                        data.as_slice(),
                    )))
                }
            }
        }

        fn stream_off(&mut self) -> io::Result<()> {
            if self.streaming {
                self.streaming = false;
                self.io.lock().streaming_now -= 1;
            }
            Ok(())
        }
    }

    impl Drop for MemoryHandle {
        fn drop(&mut self) {
            let mut state = self.io.lock();
            if self.streaming {
                state.streaming_now -= 1;
            }
            state.open_now -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_bits_are_the_headers() {
        use v4l::v4l_sys;
        assert_eq!(CAP_VIDEO_CAPTURE, v4l_sys::V4L2_CAP_VIDEO_CAPTURE);
        assert_eq!(
            CAP_VIDEO_CAPTURE_MPLANE,
            v4l_sys::V4L2_CAP_VIDEO_CAPTURE_MPLANE
        );
        assert_eq!(CAP_META_CAPTURE, v4l_sys::V4L2_CAP_META_CAPTURE);
        assert_eq!(CAP_STREAMING, v4l_sys::V4L2_CAP_STREAMING);
        assert_eq!(CAP_DEVICE_CAPS, v4l_sys::V4L2_CAP_DEVICE_CAPS);
        assert_eq!(
            effective_caps(CAP_DEVICE_CAPS | 0xff, CAP_STREAMING),
            CAP_STREAMING
        );
        assert_eq!(
            effective_caps(CAP_VIDEO_CAPTURE, CAP_STREAMING),
            CAP_VIDEO_CAPTURE
        );
    }

    #[test]
    fn layouts_ask_for_v4l2_fourccs() {
        for layout in [
            PixelLayout::Yuyv,
            PixelLayout::Uyvy,
            PixelLayout::Yvyu,
            PixelLayout::Vyuy,
            PixelLayout::Nv12,
            PixelLayout::Nv21,
            PixelLayout::I420,
            PixelLayout::Yv12,
            PixelLayout::P010,
            PixelLayout::Grey,
            PixelLayout::Rgb24,
            PixelLayout::Bgr24,
            PixelLayout::Bgrx,
            PixelLayout::Bayer(BayerOrder::Bggr),
            PixelLayout::Bayer(BayerOrder::Gbrg),
            PixelLayout::Bayer(BayerOrder::Grbg),
            PixelLayout::Bayer(BayerOrder::Rggb),
            PixelLayout::Mjpeg,
        ] {
            assert_eq!(PixelLayout::from_fourcc(v4l2_fourcc(layout)), layout);
        }
        assert_eq!(v4l2_fourcc(PixelLayout::Other(7)), 7);
    }

    #[test]
    fn stepwise_sizes_are_sampled_never_expanded() {
        // A continuous range (steps of 1): the common sizes inside it, the target, the ends.
        let range = FrameSizes::Stepwise {
            min_width: 2,
            max_width: 4096,
            step_width: 1,
            min_height: 2,
            max_height: 2160,
            step_height: 1,
        };
        let sizes = sizes_in(&range, &[(1366, 768)]);
        assert!(sizes.contains(&(1280, 720)));
        assert!(sizes.contains(&(1920, 1080)));
        assert!(sizes.contains(&(1366, 768)), "the target is tried");
        assert!(sizes.contains(&(4096, 2160)) && sizes.contains(&(2, 2)));
        assert!(sizes.len() < 20);
        // A step of 0 (a broken driver) is not a division by zero.
        let zero = FrameSizes::Stepwise {
            min_width: 640,
            max_width: 1920,
            step_width: 0,
            min_height: 360,
            max_height: 1080,
            step_height: 0,
        };
        assert!(sizes_in(&zero, &[]).contains(&(1280, 720)));
        // Steps of 16 from 16: 1280 and 720 are on the grid, 1366 is not.
        let grid = FrameSizes::Stepwise {
            min_width: 16,
            max_width: 1920,
            step_width: 16,
            min_height: 16,
            max_height: 1080,
            step_height: 8,
        };
        let sizes = sizes_in(&grid, &[(1366, 768)]);
        assert!(sizes.contains(&(1280, 720)));
        assert!(!sizes.contains(&(1366, 768)));
        assert_eq!(
            sizes_in(
                &FrameSizes::Discrete {
                    width: 7,
                    height: 5
                },
                &[]
            ),
            [(7, 5)]
        );
    }

    #[test]
    fn stepwise_intervals_keep_ends_and_common_rates() {
        let range = FrameIntervals::Stepwise {
            min: FrameInterval::fps(60),
            max: FrameInterval::fps(5),
            step: FrameInterval {
                numerator: 1,
                denominator: 1000,
            },
        };
        let rates: Vec<u32> = intervals_in(&range)
            .iter()
            .map(|i| i.rounded_fps())
            .collect();
        assert_eq!(rates, [60, 50, 30, 25, 24, 20, 15, 10, 5]);
        let broken = FrameIntervals::Stepwise {
            min: FrameInterval {
                numerator: 0,
                denominator: 0,
            },
            max: FrameInterval::fps(30),
            step: FrameInterval::fps(1),
        };
        assert!(intervals_in(&broken).iter().all(|i| i.is_valid()));
    }

    #[test]
    fn gate_passes_a_device_at_the_target_and_paces_a_faster_one() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        // 30 fps device, 30 fps target, with jitter: every frame passes.
        let mut gate = FrameGate::new(FrameInterval::fps(30), 30, t0);
        assert!((0..30).all(|n| gate.admit(t0 + ms(33 * n + (n % 3)))));
        // 29.97 counts as 30.
        let ntsc = FrameInterval {
            numerator: 1001,
            denominator: 30000,
        };
        assert!(FrameGate::new(ntsc, 30, t0).pacer.is_none());
        // 60 fps device, 30 fps target: every other frame.
        let mut gate = FrameGate::new(FrameInterval::fps(60), 30, t0);
        let passed = (0..60)
            .filter(|&n| gate.admit(t0 + Duration::from_micros(16_667 * n)))
            .count();
        assert!((29..=31).contains(&passed), "{passed}");
    }
}
