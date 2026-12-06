//! What can go wrong when listing sources or starting a capture.

/// An error of a [`ScreenCapturer`](crate::ScreenCapturer) or a
/// [`StreamAudioCapturer`](crate::StreamAudioCapturer). Constructors and `start` return it;
/// no backend panics on a missing display server, portal, audio daemon or OS feature.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    /// This build or this machine cannot capture this way (no backend for the OS, no display
    /// session, no audio server, OS build too old). The text says why, for the debug info
    /// and a tooltip.
    #[error("capture is not supported here: {0}")]
    Unsupported(String),
    /// `start` or `switch` named a source id the backend does not know (any more).
    #[error("no capture source with id {0:?}")]
    SourceNotFound(String),
    /// `start` while a session runs; `stop` it first.
    #[error("a capture session is already running")]
    AlreadyStarted,
    /// The person closed the system picker without choosing anything.
    #[error("the source picker was cancelled")]
    Cancelled,
    /// The OS capture API failed; the text is the backend's.
    #[error("capture failed: {0}")]
    Backend(String),
}
