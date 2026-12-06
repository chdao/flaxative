//! The audio device abstraction: what the engine needs from a sound system.
//!
//! Two implementations: [`CpalHost`](crate::CpalHost) (real devices) and
//! [`NullHost`](crate::NullHost) (a virtual clock for tests and the devserver mode).
//!
//! Streams exchange interleaved `i16` samples at whatever rate and channel count the device
//! runs at; the engine converts to and from 48 kHz [`Frame`](crate::Frame)s on its own
//! thread. The data callbacks run on the device's real-time thread: they must not lock,
//! allocate or log, and a host must not do so around them either.

use std::fmt;

/// Capture (microphones) or playback (loudspeakers, headphones).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Capture devices.
    Input,
    /// Playback devices.
    Output,
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Input => "input",
            Self::Output => "output",
        })
    }
}

/// One audio device, as listed in the voice settings.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceInfo {
    /// Stable identifier, understood by the host that listed the device. This is what the
    /// settings store.
    pub id: String,
    /// Name to show to the user.
    pub name: String,
    /// Whether this is the system's default device for its direction.
    pub is_default: bool,
}

/// The sample layout a stream was opened with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    /// Sample frames per second.
    pub sample_rate: u32,
    /// Interleaved channels per sample frame.
    pub channels: u16,
}

/// Why a host could not list devices or open a stream.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    /// The system has no device for this direction.
    #[error("no audio {0} device is available")]
    NoDevice(Direction),
    /// The device with this id does not exist (any more).
    #[error("the audio device {0:?} is not available")]
    DeviceNotAvailable(String),
    /// The device cannot deliver or accept audio in a form this client can convert.
    #[error("unsupported audio stream format: {0}")]
    Unsupported(String),
    /// Anything else the sound system reported.
    #[error("audio backend error: {0}")]
    Backend(String),
}

/// What went wrong with a running stream. Passed to the stream's error callback, which may
/// run on the real-time thread: the type carries no heap data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamError {
    /// The device is gone (unplugged, or its stream was invalidated) and the stream must be
    /// rebuilt.
    DeviceLost,
    /// A recoverable glitch (an overrun or underrun, a route change the backend handled).
    Glitch,
    /// Any other failure; the stream may or may not continue.
    Other,
}

/// A change in the system's devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostEvent {
    /// A device appeared or disappeared, or a default device changed. List the devices
    /// again to learn what.
    DevicesChanged,
}

/// Receives captured audio: interleaved samples in the stream's [`StreamFormat`], any number
/// of sample frames per call. Runs on the real-time thread.
pub type InputCallback = Box<dyn FnMut(&[i16]) + Send + 'static>;

/// Fills the buffer with audio to play: interleaved samples in the stream's
/// [`StreamFormat`]. The buffer arrives zeroed (silence). Runs on the real-time thread.
pub type OutputCallback = Box<dyn FnMut(&mut [i16]) + Send + 'static>;

/// Receives stream failures. May run on the real-time thread.
pub type ErrorCallback = Box<dyn FnMut(StreamError) + Send + 'static>;

/// Builds an input stream's data callback once the host knows the stream's format.
pub type InputCallbackFactory = Box<dyn FnOnce(StreamFormat) -> InputCallback + Send + 'static>;

/// Builds an output stream's data callback once the host knows the stream's format.
pub type OutputCallbackFactory = Box<dyn FnOnce(StreamFormat) -> OutputCallback + Send + 'static>;

/// Receives [`HostEvent`]s on a thread of the host's choosing (never the real-time thread).
/// It must not call back into the host.
pub type HostListener = Box<dyn Fn(HostEvent) + Send + Sync + 'static>;

/// A running stream. Dropping it stops the callbacks and releases the device.
///
/// Not `Send`: a stream is dropped on the thread that opened it.
pub trait AudioStream {
    /// The format the stream runs at.
    fn format(&self) -> StreamFormat;

    /// The name of the device the stream runs on, as the system calls it (for the log);
    /// empty when the host cannot say.
    fn device_name(&self) -> String {
        String::new()
    }

    /// For a playback stream, how long the samples a callback writes take to be heard, as
    /// the system last reported it; `None` when it does not say (or for capture).
    fn latency(&self) -> Option<std::time::Duration> {
        None
    }
}

/// A sound system: lists devices, opens streams, and says when the devices change.
pub trait AudioHost: Send + Sync {
    /// The devices for one direction. Exactly one is marked default when the system has a
    /// default; the list is empty when there is no device.
    fn devices(&self, direction: Direction) -> Result<Vec<DeviceInfo>, HostError>;

    /// Open a capture stream on the device with this id, or on the default input device for
    /// `None`. The host picks the format, hands it to `callback` to get the data callback,
    /// and starts the stream.
    fn open_input(
        &self,
        device: Option<&str>,
        callback: InputCallbackFactory,
        error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError>;

    /// Open a playback stream on the device with this id, or on the default output device
    /// for `None`. See [`open_input`](Self::open_input).
    fn open_output(
        &self,
        device: Option<&str>,
        callback: OutputCallbackFactory,
        error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError>;

    /// Install (or with `None` remove) the listener told about device changes, including a
    /// change of a default device. There is one listener; a new one replaces the old.
    fn set_listener(&self, listener: Option<HostListener>);
}
