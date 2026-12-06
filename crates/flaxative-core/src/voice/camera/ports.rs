//! The camera's ports (Camera spec §5.3): what the store asks the camera capture backend
//! (`flaxative-capture::camera`) to do, what it reports back, and the user's camera actions.
//!
//! [`CameraCommand`]s travel in [`Effect::Camera`](crate::Effect::Camera); the runtime
//! sends the backend's answers as [`CoreEvent::Camera`](crate::CoreEvent::Camera). The
//! camera's own `VoiceCommand`s (`PublishCamera`, `UnpublishCamera`, `UpdateCameraEncoding`)
//! are in [`voice::port`](crate::voice::port) with the other room commands. Nothing here
//! names a `flaxative-capture` or LiveKit type, and no pixel reaches the store: the frames go
//! from the capture to the frame bus and the encoder in the runtime.
//!
//! A camera's id can be a path that carries the device's serial number (`/dev/v4l/by-id/…`,
//! a Windows symbolic link): `Debug` prints it as a short hash ([`device_hash`]), so logs
//! and `--record` never show it (spec §13.4).

use std::fmt;

use fluxer_proto::Snowflake;

use crate::voice::port::{DeviceId, ShareId};

/// An instruction for the camera capture backend, in [`Effect::Camera`](crate::Effect::Camera).
#[derive(Clone, PartialEq, Eq)]
pub enum CameraCommand {
    /// List the cameras; answered with [`CameraEvent::Devices`]. Opens no device.
    List,
    /// Report a camera plugged in or out with a new [`CameraEvent::Devices`], until the
    /// runtime ends. Opens no device.
    Watch,
    /// Open `device` (the system's default camera for
    /// [`DeviceId::system_default`]) and deliver frames of about `target`. Answered with
    /// [`CameraEvent::Started`], or [`CameraEvent::Failed`].
    Start {
        device: DeviceId,
        target: CameraTarget,
    },
    /// Stop capturing and close the device. Harmless when nothing is captured.
    Stop,
}

impl fmt::Debug for CameraCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::List => f.write_str("List"),
            Self::Watch => f.write_str("Watch"),
            Self::Start { device, target } => f
                .debug_struct("Start")
                .field("device", &HashedId(device))
                .field("target", target)
                .finish(),
            Self::Stop => f.write_str("Stop"),
        }
    }
}

/// Something the camera capture backend reports, as [`CoreEvent::Camera`](crate::CoreEvent::Camera).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraEvent {
    /// The cameras, at [`CameraCommand::List`] and whenever one comes or goes.
    Devices(Vec<CameraDeviceInfo>),
    /// The first frame arrived, in this mode.
    Started { width: u32, height: u32, fps: u32 },
    /// No new frame for 3 s.
    Stalled,
    /// Frames again after [`CameraEvent::Stalled`].
    Resumed,
    /// The capture ended on its own.
    Ended { reason: CameraEnd },
    /// [`CameraCommand::Start`] did not start the capture, or it broke.
    Failed(CameraFailure),
}

/// Why a camera capture ended on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CameraEnd {
    /// The camera was unplugged or the system took it away.
    DeviceLost,
}

/// Why a camera could not be captured (spec §11).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CameraFailure {
    /// The camera asked for is not there.
    NotFound,
    /// Another application holds the camera.
    Busy,
    /// The system refused access (privacy settings, a missing permission).
    NotAllowed,
    /// This build or this system cannot capture a camera.
    Unsupported,
    /// Anything else, in the backend's words (no frame data, no device path).
    Other(String),
    /// The device is being streamed as a share (Capture card spec §3): the store refuses
    /// before anything is opened, and no backend reports it.
    StreamedDevice,
}

/// One camera the backend listed. `Debug` prints the id as a short hash.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CameraDeviceInfo {
    /// Stable across re-plugs where the system gives one; what
    /// [`VoiceSettings::video_device`](crate::voice::VoiceSettings::video_device) stores.
    pub id: DeviceId,
    /// The name to show, already cleaned up by the backend.
    pub name: String,
}

impl fmt::Debug for CameraDeviceInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CameraDeviceInfo")
            .field("id", &HashedId(&self.id))
            .field("name", &self.name)
            .finish()
    }
}

/// The size and rate the capture is asked for: the backend picks the device's mode that
/// covers it best and scales down to fit, never crops (spec §7.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CameraTarget {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// How the camera track is encoded (spec §8.1).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CameraEncode {
    /// Pixels; even.
    pub width: u32,
    /// Pixels; even.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// Bits per second of the top layer.
    pub max_bitrate: u32,
    pub layers: CameraLayers,
}

/// The layers a camera is sent in, for receivers that want less than the top one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CameraLayers {
    /// One layer at the encoding.
    Single,
    /// Simulcast: the encoding and its lower copies (VP8, H264).
    Simulcast,
    /// Scalable coding in one stream (VP9, AV1), by its scalability mode (`L3T3_KEY`).
    Svc(String),
}

/// Names one camera publication of this client, from its `VoiceCommand::PublishCamera` on,
/// as [`ShareId`] names a share: a report that lands after its camera was turned off is
/// told from the next one's. The store hands out each id once per process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CameraId(pub u64);

/// What a `VoiceEvent::LocalTrackPublished` belongs to: a screen share's tracks or the
/// camera's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocalPublication {
    Share(ShareId),
    Camera(CameraId),
}

impl LocalPublication {
    /// The share, for a screen share's track.
    #[must_use]
    pub const fn share(self) -> Option<ShareId> {
        match self {
            Self::Share(share) => Some(share),
            Self::Camera(_) => None,
        }
    }

    /// The camera publication, for the camera's track.
    #[must_use]
    pub const fn camera(self) -> Option<CameraId> {
        match self {
            Self::Camera(camera) => Some(camera),
            Self::Share(_) => None,
        }
    }
}

/// What the user does with the camera, in [`UserAction::Camera`](crate::UserAction::Camera).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraAction {
    /// The "Toggle camera" shortcut: on → off, off → on without the preview.
    Toggle,
    /// Open the "Camera preview" modal (or the settings' camera test): the capture opens.
    OpenPreview,
    /// The preview closed; its use of the capture ends.
    ClosePreview,
    /// "Turn on camera" in the preview: publish the running capture.
    TurnOn,
    /// Turn the camera off: the button, the menu, the tray.
    TurnOff,
    /// Use this camera (also while it is on).
    SelectDevice(DeviceId),
    /// The connections whose camera tiles the call view draws now (spec §9); empty when
    /// the call view is not on screen. Never this connection.
    SetShown(Vec<String>),
    /// "Disable video locally" for one connection, or back. Not stored.
    SetDisabledLocally {
        connection_id: String,
        disabled: bool,
    },
    /// "Turn off device camera": another connection of this account.
    TurnOffDevice(String),
    /// "Turn off all device cameras": every other connection of this account.
    TurnOffAllDevices,
    /// "Focus this person" / "Focus this device": the call view draws this connection's
    /// tile large (spec §10.3). Kept until [`CameraAction::Unfocus`] or the call ends.
    Focus(ConnectionRef),
    /// "Unfocus": nothing is pinned.
    Unfocus,
    /// List the cameras again, opening none ([`CameraCommand::List`]): Settings → Voice &
    /// video asks for it each time the page opens (Camera plan, Task 15).
    ListDevices,
}

/// One connection (device) of one user in the call: what a participant tile stands for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnectionRef {
    pub user_id: Snowflake,
    /// The connection id, as in the participant's voice state.
    pub connection_id: String,
}

/// A short, stable hash of a device id, for logs: the same id gives the same hash in
/// every run, and the id cannot be read back from it.
#[must_use]
pub fn device_hash(id: &str) -> String {
    // FNV-1a, 32 bits: stable across runs and builds, unlike the std hasher's keys.
    let hash = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    format!("#{hash:08x}")
}

/// Prints a device id as [`device_hash`] (the system default by its name).
pub(crate) struct HashedId<'a>(pub(crate) &'a DeviceId);

impl fmt::Debug for HashedId<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_system_default() {
            f.write_str("default")
        } else {
            f.write_str(&device_hash(&self.0.0))
        }
    }
}
