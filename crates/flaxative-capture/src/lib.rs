//! Screen, window and stream audio capture for Flaxative (Screen share spec §4, §7.1,
//! §9), behind two traits so the runtime does not care which OS API delivers:
//!
//! - [`ScreenCapturer`]: list screens and windows (with thumbnails), start a session on one
//!   at a target size and rate, and receive [`CaptureOutput`]s (frames as
//!   [`flaxative_video::VideoFrame`], `Started`, `Stalled`, `Resumed`, `Ended`, `Error`).
//! - [`StreamAudioCapturer`]: capture what the computer plays, minus the client itself, as
//!   10 ms frames of 48 kHz stereo `i16` ([`StreamAudioFrame`]).
//!
//! [`default_backends`] returns this OS's backends; the fake ones (feature `fake`) play a
//! test pattern and a tone. This crate depends on neither `flaxative-core` nor `livekit`.
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.

pub mod audio;
// Camera capture (Camera spec §5.2): the trait, mode selection, decoding and the fake
// (Camera 6), the Media Foundation error table (Camera 2), the V4L2 back end on Linux
// (Camera 10); the Windows back end comes with Camera 11.
pub mod camera;
// The libwebrtc screen and window backend, Linux and Windows (Screen share 4 and 5); its
// OS-neutral session machine is unit tested on both.
#[cfg(any(target_os = "linux", windows))]
pub mod desktop;
pub mod error;
#[cfg(feature = "fake")]
pub mod fake;
#[cfg(target_os = "linux")]
pub mod pipewire_audio;
pub mod screen;
pub mod source;
pub mod wasapi;

pub use audio::{
    AUDIO_TARGET_FIELDS, AppMatch, AudioApp, AudioLost, AudioMode, AudioRule, AudioSink,
    AudioTarget, CHANNELS, FRAME_SAMPLES, SAMPLE_RATE, StreamAudioCapturer, StreamAudioFrame,
};
#[cfg(any(target_os = "linux", windows))]
pub use desktop::DesktopScreenCapturer;
#[cfg(target_os = "linux")]
pub use desktop::DisplaySession;
#[cfg(target_os = "linux")]
pub use desktop::initialize_pipewire;
pub use error::CaptureError;
pub use screen::{
    CaptureCapabilities, CaptureOutput, CaptureSink, EndReason, Pacer, STALL_AFTER, ScreenCapturer,
    StallDetector,
};
pub use source::{
    CaptureSource, CaptureTarget, SourceChoice, SourceKind, THUMBNAIL_HEIGHT, THUMBNAIL_WIDTH,
    WindowHints,
};

/// The output (Windows: the GDI device name of the monitor) a source shows, for the encoder
/// order's display GPU (#229); `None` where that is not known or not needed (Linux finds
/// the display GPU from DRM, #857).
#[must_use]
pub fn display_of(choice: &SourceChoice) -> Option<String> {
    #[cfg(windows)]
    {
        desktop::win::display_of(choice)
    }
    #[cfg(not(windows))]
    {
        let _ = choice;
        None
    }
}

/// This OS's screen and stream audio backends. Screen capture is [`DesktopScreenCapturer`]
/// on Linux and Windows (Screen share 4 and 5), or [`Unsupported`] with the reason when it
/// cannot start (no display session on Linux, no screen capturer on Windows Server Core).
/// Stream audio is PipeWire on Linux ([`pipewire_audio::PipeWireAudioCapturer`], Screen
/// share 14) when a daemon answers, and [`wasapi::WasapiAudioCapturer`] on Windows where
/// process loopback exists ([`wasapi::supported`], Screen share 15); otherwise
/// [`Unsupported`] with the reason.
pub fn default_backends() -> (Box<dyn ScreenCapturer>, Box<dyn StreamAudioCapturer>) {
    (default_screen(), default_audio_backend())
}

#[cfg(any(target_os = "linux", windows))]
fn default_screen() -> Box<dyn ScreenCapturer> {
    match DesktopScreenCapturer::new() {
        Ok(capturer) => Box::new(capturer),
        Err(CaptureError::Unsupported(reason)) => Box::new(Unsupported::new(reason)),
        Err(e) => Box::new(Unsupported::new(e.to_string())),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn default_screen() -> Box<dyn ScreenCapturer> {
    Box::new(Unsupported::new("no screen capture backend in this build"))
}

#[cfg(target_os = "linux")]
fn default_audio_backend() -> Box<dyn StreamAudioCapturer> {
    match pipewire_audio::PipeWireAudioCapturer::new() {
        Ok(capturer) => Box::new(capturer),
        Err(error) => Box::new(Unsupported::new(error.to_string())),
    }
}

#[cfg(windows)]
fn default_audio_backend() -> Box<dyn StreamAudioCapturer> {
    match wasapi::unsupported_reason() {
        None => Box::new(wasapi::WasapiAudioCapturer::new()),
        Some(reason) => Box::new(Unsupported::new(reason)),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn default_audio_backend() -> Box<dyn StreamAudioCapturer> {
    Box::new(Unsupported::new("no stream audio backend in this build"))
}

/// A backend for a platform that cannot capture: every listing and start fails with
/// [`CaptureError::Unsupported`] (a camera's with [`camera::CameraError::Unsupported`])
/// carrying the reason; the rest are no-ops.
#[derive(Clone, Debug)]
pub struct Unsupported {
    reason: String,
}

impl Unsupported {
    pub fn new(reason: impl Into<String>) -> Self {
        Unsupported {
            reason: reason.into(),
        }
    }

    fn error(&self) -> CaptureError {
        CaptureError::Unsupported(self.reason.clone())
    }

    fn camera_error(&self) -> camera::CameraError {
        camera::CameraError::Unsupported(self.reason.clone())
    }
}

impl ScreenCapturer for Unsupported {
    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities::default()
    }

    fn list_sources(&mut self, _thumbnails: bool) -> Result<Vec<CaptureSource>, CaptureError> {
        Err(self.error())
    }

    fn start(
        &mut self,
        _source: &SourceChoice,
        _target: CaptureTarget,
        _sink: CaptureSink,
    ) -> Result<(), CaptureError> {
        Err(self.error())
    }

    fn switch(&mut self, _source: &SourceChoice) {}

    fn update(&mut self, _target: CaptureTarget) {}

    fn stop(&mut self) {}
}

impl StreamAudioCapturer for Unsupported {
    fn start(
        &mut self,
        _rule: &AudioRule,
        _exclude_pid_tree: u32,
        _sink: AudioSink,
    ) -> Result<(), CaptureError> {
        Err(self.error())
    }

    fn set_rule(&mut self, _rule: &AudioRule) -> Result<(), CaptureError> {
        Err(self.error())
    }

    fn stop(&mut self) {}
}
