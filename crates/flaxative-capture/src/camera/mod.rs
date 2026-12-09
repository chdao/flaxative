//! Camera capture (Camera spec §5.2, §7), behind [`CameraCapturer`] so the runtime does not
//! care which OS API delivers:
//!
//! - [`format`](mod@format) (pure): a device's modes ([`format::Mode`]: pixel layout, size, frame
//!   interval), the mode to ask for given a [`CameraTarget`] ([`format::choose`], spec §7.3),
//!   and the fit of a frame to the target ([`format::fit`]: scaled down, never cropped).
//! - [`decode`] (pure): a delivered buffer of a known layout to an I420
//!   [`flaxative_video::VideoFrame`] (YUYV, UYVY, NV12, I420, MJPEG; spec §7.4).
//! - [`names`] (pure): a device name made presentable, as the original cleans its labels.
//! - `fake` (feature `fake`): `FakeCamera`, the camera test pattern from scripted devices,
//!   with counters of what was opened.
//! - The real back ends: on Linux `v4l2` (Camera 10: V4L2 through the `v4l` crate, its
//!   `errno` table in [`v4l2_errors`], its listing in `v4l2_sysfs` (Camera 1), which reads
//!   `/sys/class/video4linux` and `/dev/v4l/by-id` and opens no device); on Windows
//!   [`media_foundation`] (Camera 11: `MfCamera` over the Media Foundation source reader,
//!   its error table in [`mf_errors`] (Camera 2); its logic is generic over the Media
//!   Foundation calls and tested on every OS with an in-memory implementation, the calls
//!   compile on Windows only). [`default_camera`] is this OS's, or [`crate::Unsupported`]
//!   with the reason.
//!
//! Nothing here assumes a webcam (owner decision of 2026-11-19, capture cards later): every
//! size, aspect ratio and rate a device offers can be listed ([`CameraCapturer::modes`]) and
//! selected (a [`CameraTarget`] equal to a mode selects that mode); frames are never mirrored
//! here (mirroring is the display's business); the sink does not know who consumes the
//! frames; a device is opened by id, and a second consumer of an open device is refused with
//! [`CameraError::Busy`].
//!
//! No frame is written anywhere (spec §13.4): frames go to the sink and nowhere else, and the
//! `Debug` of a device id is a short hash ([`id_hash`]).

pub mod decode;
#[cfg(feature = "fake")]
pub mod fake;
pub mod format;
// The Windows back end (Camera 11): its logic, generic over the Media Foundation calls, is
// compiled and tested on every OS; the calls themselves only on Windows.
pub mod media_foundation;
pub mod mf_errors;
pub mod names;
pub mod pair;
#[cfg(target_os = "linux")]
pub mod v4l2;
pub mod v4l2_errors;
#[cfg(target_os = "linux")]
pub mod v4l2_sysfs;

use std::ffi::OsStr;
use std::fmt;

use flaxative_video::VideoFrame;

/// The environment variable that forbids real cameras (spec §5.2). `cargo xtask ci` sets it
/// to `1` for every program it runs.
pub const FORBID_ENV: &str = "FLUXER_CAMERA_FORBID";

/// An error of a camera back end (spec §5.2): what `list`, `watch`, `modes` and `start`
/// return. No back end panics on a missing camera, a refused permission or a missing OS API.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CameraError {
    /// This build or this machine has no camera back end, or real cameras are forbidden
    /// (`FLUXER_CAMERA_FORBID`). The text says why, for a tooltip and the debug info.
    #[error("camera capture is not supported here: {0}")]
    Unsupported(String),
    /// The chosen camera is not there (never was, or was unplugged).
    #[error("camera not found")]
    NotFound,
    /// Another program (or another consumer in this one) holds the camera.
    #[error("the camera is in use by another program")]
    Busy,
    /// The OS refused access (Linux: not in the `video` group; Windows: Settings → Privacy →
    /// Camera).
    #[error("access to the camera was refused")]
    NotAllowed,
    /// The OS camera API failed otherwise; the text is the back end's.
    #[error("camera capture failed: {0}")]
    Backend(String),
    /// [`CameraCapturer::start`] while this capturer's session runs (one session at a time
    /// per capturer).
    #[error("a camera capture is already running")]
    AlreadyStarted,
}

/// A device id as logs may show it (spec §13.4, §13.5): FNV-1a over its bytes, `#` and eight
/// hex digits, the same as `flaxative_core::voice::camera::device_hash`. An id can be a path
/// that carries the device's serial number.
#[must_use]
pub fn id_hash(id: &str) -> String {
    let hash = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    format!("#{hash:08x}")
}

/// One camera, as [`CameraCapturer::list`] gives it. `Debug` prints the id as [`id_hash`].
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CameraDevice {
    /// Stable across re-plugs where the OS gives one: the `/dev/v4l/by-id` path on Linux, the
    /// symbolic link on Windows; else the node. What [`CameraChoice::Device`] names.
    pub id: String,
    /// The name to show, cleaned ([`names::display`]).
    pub name: String,
}

impl fmt::Debug for CameraDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CameraDevice")
            .field("id", &format_args!("{}", id_hash(&self.id)))
            .field("name", &self.name)
            .finish()
    }
}

/// Which camera to open.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum CameraChoice {
    /// The system's default: the first camera listed.
    Default,
    /// The camera with this [`CameraDevice::id`].
    Device(String),
}

impl fmt::Debug for CameraChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CameraChoice::Default => f.write_str("Default"),
            CameraChoice::Device(id) => write!(f, "Device({})", id_hash(id)),
        }
    }
}

/// The size and rate a session is asked for: the back end picks the device's mode that
/// covers it best ([`format::choose`]) and scales its frames down to fit it, never crops
/// ([`format::fit`]). A target equal to one of the device's modes selects that mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CameraTarget {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// Why a session ended by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CameraEnd {
    /// The camera was unplugged, or the OS took it away.
    DeviceLost,
}

/// What a session hands its sink, on the back end's capture thread.
#[derive(Clone, Debug)]
pub enum CameraOutput {
    /// Capture runs; I420 frames of this size follow at up to this rate. First output of a
    /// session: what the device really gave, after the fit.
    Started { width: u32, height: u32, fps: u32 },
    /// A captured frame, I420, never mirrored.
    Frame(VideoFrame),
    /// No new frame for [`crate::STALL_AFTER`]. Reported once until frames come back.
    Stalled,
    /// Frames came back after [`CameraOutput::Stalled`]; sent before the first of them.
    Resumed,
    /// The session ended by itself and the device is closed; nothing follows. Not sent for
    /// [`CameraCapturer::stop`].
    Ended(CameraEnd),
    /// The back end failed during capture (a frame that does not decode, …); the session
    /// goes on unless `Ended` follows. No frame data, no device path.
    Error(String),
}

/// The sink a session delivers to. Called on the back end's thread: it must not block. It
/// does not know, and need not, whether the camera track, a preview or (later) a stream
/// consumes the frames.
pub type CameraSink = Box<dyn FnMut(CameraOutput) + Send>;

/// Camera capture. One session at a time per capturer; the runtime owns one.
pub trait CameraCapturer: Send {
    /// The cameras, by name. Never opens a device (spec §13).
    fn list(&mut self) -> Result<Vec<CameraDevice>, CameraError>;

    /// Calls `on_change` when a camera appears or goes, until the capturer is dropped. A
    /// second call replaces the first callback. Opens no device.
    fn watch(&mut self, on_change: Box<dyn Fn() + Send>) -> Result<(), CameraError>;

    /// Every mode `device` offers, whatever its size, aspect ratio or rate, for a mode menu
    /// (capture cards). On a real back end this opens the device to ask it, without
    /// streaming, and closes it before returning: never call it from a listing, only when the
    /// person asked to see the modes. The default answers [`CameraError::Unsupported`].
    fn modes(&mut self, device: &CameraChoice) -> Result<Vec<format::Mode>, CameraError> {
        let _ = device;
        Err(CameraError::Unsupported(
            "this camera back end does not list modes".into(),
        ))
    }

    /// Opens `device` and delivers to `sink` until [`CameraCapturer::stop`] or
    /// [`CameraOutput::Ended`]. An error means nothing was opened and the sink is dropped.
    /// Real back ends call [`forbidden`] first.
    fn start(
        &mut self,
        device: &CameraChoice,
        target: CameraTarget,
        sink: CameraSink,
    ) -> Result<(), CameraError>;

    /// Ends the session, closes the device and drops the sink before it returns. Idempotent,
    /// and a no-op without a session. Dropping a capturer stops it.
    fn stop(&mut self);
}

/// Whether `value` (of [`FORBID_ENV`]) forbids real cameras: anything but unset, empty or
/// `0` does, with the error real back ends refuse `start` with.
#[must_use]
pub fn forbidden_by(value: Option<&OsStr>) -> Option<CameraError> {
    match value {
        None => None,
        Some(v) if v.is_empty() || v == "0" => None,
        Some(_) => Some(CameraError::Unsupported(format!(
            "forbidden by {FORBID_ENV}"
        ))),
    }
}

/// `Some(Unsupported("forbidden by FLUXER_CAMERA_FORBID"))` when the environment forbids
/// real cameras (spec §5.2). Every real back end calls it first in `start` and `modes`,
/// before anything touches a device. [`default_camera`] still lists under it (listing opens
/// nothing); the runtime's [`system_camera`] does not even list or watch (#1580).
#[must_use]
pub fn forbidden() -> Option<CameraError> {
    forbidden_by(std::env::var_os(FORBID_ENV).as_deref())
}

/// The runtime's camera back end: [`system_camera_by`] with the environment's
/// [`FORBID_ENV`].
#[must_use]
pub fn system_camera() -> Box<dyn CameraCapturer> {
    system_camera_by(std::env::var_os(FORBID_ENV).as_deref())
}

/// [`default_camera`], unless `forbid` (a value of [`FORBID_ENV`], [`forbidden_by`]) forbids
/// real cameras: then [`crate::Unsupported`] with that reason, which refuses to list and
/// watch too, so a test run never enumerates the host's cameras (#1580).
#[must_use]
pub fn system_camera_by(forbid: Option<&OsStr>) -> Box<dyn CameraCapturer> {
    match forbidden_by(forbid) {
        Some(CameraError::Unsupported(reason)) => Box::new(crate::Unsupported::new(reason)),
        _ => default_camera(),
    }
}

/// This OS's camera back end, or [`crate::Unsupported`] with the reason: V4L2 on Linux
/// (Camera 10); on Windows [`media_foundation::MfCamera`] (Camera 11) where Media Foundation
/// starts (not on an "N" edition without the Media Feature Pack). Creating it opens nothing.
#[must_use]
pub fn default_camera() -> Box<dyn CameraCapturer> {
    platform_camera()
}

/// Windows: Media Foundation (Camera 11).
#[cfg(windows)]
fn platform_camera() -> Box<dyn CameraCapturer> {
    match media_foundation::WindowsIo::available() {
        Ok(()) => Box::new(media_foundation::MfCamera::<media_foundation::WindowsIo>::new()),
        Err(reason) => Box::new(crate::Unsupported::new(reason)),
    }
}

/// Linux: V4L2 (Camera 10).
#[cfg(target_os = "linux")]
fn platform_camera() -> Box<dyn CameraCapturer> {
    Box::new(v4l2::V4l2Camera::new())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn platform_camera() -> Box<dyn CameraCapturer> {
    Box::new(crate::Unsupported::new(
        "camera capture is not built for this system yet",
    ))
}

impl CameraCapturer for crate::Unsupported {
    fn list(&mut self) -> Result<Vec<CameraDevice>, CameraError> {
        Err(self.camera_error())
    }

    fn watch(&mut self, _on_change: Box<dyn Fn() + Send>) -> Result<(), CameraError> {
        Err(self.camera_error())
    }

    fn modes(&mut self, _device: &CameraChoice) -> Result<Vec<format::Mode>, CameraError> {
        Err(self.camera_error())
    }

    fn start(
        &mut self,
        _device: &CameraChoice,
        _target: CameraTarget,
        _sink: CameraSink,
    ) -> Result<(), CameraError> {
        Err(self.camera_error())
    }

    fn stop(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_hash_matches_the_core_format() {
        // FNV-1a 32 of the empty string is the offset basis.
        assert_eq!(id_hash(""), "#811c9dc5");
        assert_eq!(id_hash("a"), "#e40c292c");
    }

    /// #1580: under the switch the runtime's back end refuses to list and watch, so no test
    /// run enumerates the host's cameras. The value is passed, the environment untouched.
    #[test]
    fn the_system_camera_lists_nothing_under_the_switch() {
        let refusal = Err(CameraError::Unsupported(format!(
            "forbidden by {FORBID_ENV}"
        )));
        let mut camera = system_camera_by(Some(OsStr::new("1")));
        assert_eq!(camera.list(), refusal);
        assert_eq!(camera.watch(Box::new(|| {})), refusal.map(|_: Vec<_>| ()));
    }

    /// Without the switch (unset, empty or `0`) the system camera is this OS's back end, not
    /// the stand-in: nothing forbids it. Checked through the decision, without listing.
    #[test]
    fn the_system_camera_is_the_real_one_without_the_switch() {
        for value in [None, Some(OsStr::new("")), Some(OsStr::new("0"))] {
            assert_eq!(forbidden_by(value), None, "{value:?}");
            let _camera = system_camera_by(value);
        }
    }
}
