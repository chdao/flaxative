//! A look at every frame libwebrtc hands to the capture thread, before it is converted (#589):
//! what the measurement of `tests/sender_consistency.rs` (in `flaxative-voice`) calls stage
//! "raw". Called once each copy is judged, never between the copy and the checks. Nothing
//! is installed in the application; one atomic load per pull when nothing is.

use std::sync::OnceLock;

pub use super::rtc::Verdict;

/// One pull of a capturer, as the capture thread saw it.
#[derive(Debug)]
pub struct RawPull<'a> {
    pub width: u32,
    pub height: u32,
    /// Bytes between rows of `bgra`.
    pub stride: u32,
    /// The BGRA pixels copied out of libwebrtc's frame: what gets converted, if trusted.
    pub bgra: &'a [u8],
    /// Whether the copy was trusted, or dropped and the frame pulled again (and why).
    pub verdict: Verdict,
}

/// What a probe is: called on the capture thread, so it must be quick.
pub type RawProbe = Box<dyn Fn(&RawPull<'_>) + Send + Sync>;

static PROBE: OnceLock<RawProbe> = OnceLock::new();

/// Installs the probe of this process; `false` if one is installed already.
pub fn set_raw_probe(probe: RawProbe) -> bool {
    PROBE.set(probe).is_ok()
}

/// Hands one pull to the probe, if there is one.
pub(crate) fn observe(pull: &RawPull<'_>) {
    if let Some(probe) = PROBE.get() {
        probe(pull);
    }
}
