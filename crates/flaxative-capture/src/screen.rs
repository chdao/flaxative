//! Screen and window capture: the trait every backend implements, what a session reports,
//! and the stall detection and frame pacing the backends share.

use std::time::{Duration, Instant};

use flaxative_video::VideoFrame;

use crate::error::CaptureError;
use crate::source::{CaptureSource, CaptureTarget, SourceChoice};

/// A source whose frames stop for this long is reported [`CaptureOutput::Stalled`]
/// (spec §7.1).
pub const STALL_AFTER: Duration = Duration::from_secs(3);

/// What a backend can do here, for the picker and the stream settings menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureCapabilities {
    /// The client shows its own picker from [`ScreenCapturer::list_sources`]. `false` on
    /// Wayland, where the portal picks ([`SourceChoice::SystemPicker`]).
    pub in_app_picker: bool,
    /// A window's own audio can be captured (application audio).
    pub window_audio: bool,
}

/// Why a session ended by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EndReason {
    /// The window was closed or the screen went away.
    SourceClosed,
    /// The OS ended the capture session (the person stopped it from the system tray or the
    /// portal).
    SessionEnded,
    /// The person closed the OS picker without choosing a source.
    Cancelled,
}

/// What a session hands its sink, on the backend's capture thread.
#[derive(Clone, Debug)]
pub enum CaptureOutput {
    /// A captured frame at the session's size.
    Frame(VideoFrame),
    /// Capture runs; frames of this size follow. First output of a session.
    Started { width: u32, height: u32 },
    /// No new frame for [`STALL_AFTER`]. Reported once until frames come back.
    Stalled,
    /// Frames came back after [`CaptureOutput::Stalled`]; sent before the first of them.
    Resumed,
    /// The session ended by itself; nothing follows. Not sent for [`ScreenCapturer::stop`].
    Ended(EndReason),
    /// The backend failed during capture; the session goes on unless `Ended` follows.
    Error(String),
}

/// The sink a session delivers to. Called on the backend's thread: it must not block.
pub type CaptureSink = Box<dyn FnMut(CaptureOutput) + Send>;

/// Screen and window capture. One session at a time per capturer.
pub trait ScreenCapturer: Send {
    /// What this backend can do here.
    fn capabilities(&self) -> CaptureCapabilities;

    /// The screens and windows that can be shared, with thumbnails (480×270 at most) when
    /// asked and when the OS allows. Empty when only the system picker is available.
    fn list_sources(&mut self, thumbnails: bool) -> Result<Vec<CaptureSource>, CaptureError>;

    /// Starts a session on `source` delivering to `sink` until [`ScreenCapturer::stop`] or
    /// [`CaptureOutput::Ended`]. An error means nothing was started and the sink is dropped.
    fn start(
        &mut self,
        source: &SourceChoice,
        target: CaptureTarget,
        sink: CaptureSink,
    ) -> Result<(), CaptureError>;

    /// Moves the running session to another source without ending it. A source that cannot
    /// be captured is reported through [`CaptureOutput::Error`]. No-op without a session.
    fn switch(&mut self, source: &SourceChoice);

    /// Changes the running session's size and rate. No-op without a session.
    fn update(&mut self, target: CaptureTarget);

    /// Ends the session and drops its sink; nothing is delivered after it returns.
    /// Idempotent, and a no-op without a session.
    fn stop(&mut self);
}

/// Stall detection for a capture loop: feed it every new frame and poll it every tick.
#[derive(Clone, Debug)]
pub struct StallDetector {
    timeout: Duration,
    last_frame: Instant,
    stalled: bool,
}

impl StallDetector {
    /// A detector that considers the source live at `now`.
    pub fn new(timeout: Duration, now: Instant) -> Self {
        StallDetector {
            timeout,
            last_frame: now,
            stalled: false,
        }
    }

    /// A new frame arrived at `now`: [`CaptureOutput::Resumed`] if the source was stalled,
    /// to be delivered before the frame.
    pub fn frame(&mut self, now: Instant) -> Option<CaptureOutput> {
        self.last_frame = now;
        std::mem::take(&mut self.stalled).then_some(CaptureOutput::Resumed)
    }

    /// [`CaptureOutput::Stalled`] once when no frame arrived for the timeout.
    pub fn poll(&mut self, now: Instant) -> Option<CaptureOutput> {
        if self.stalled || now.saturating_duration_since(self.last_frame) < self.timeout {
            return None;
        }
        self.stalled = true;
        Some(CaptureOutput::Stalled)
    }

    /// Whether the source is stalled.
    pub fn is_stalled(&self) -> bool {
        self.stalled
    }
}

/// Paces a capture loop at a frame rate on absolute deadlines, so the rate does not drift by
/// the time each frame takes, and skips ahead rather than bursting after a late tick.
#[derive(Clone, Debug)]
pub struct Pacer {
    interval: Duration,
    next: Instant,
}

impl Pacer {
    /// A pacer at `fps` frames per second (0 counts as 1) whose first tick is due at `now`.
    pub fn new(fps: u32, now: Instant) -> Self {
        Pacer {
            interval: Self::interval_of(fps),
            next: now,
        }
    }

    fn interval_of(fps: u32) -> Duration {
        Duration::from_secs(1) / fps.max(1)
    }

    /// Changes the rate; the next tick is one new interval after the last one.
    pub fn set_fps(&mut self, fps: u32) {
        let old = self.interval;
        self.interval = Self::interval_of(fps);
        if let Some(last) = self.next.checked_sub(old) {
            self.next = last + self.interval;
        }
    }

    /// When the next tick is due.
    pub fn deadline(&self) -> Instant {
        self.next
    }

    /// Whether a tick is due at `now`; if so, schedules the next one. After a late tick the
    /// next one is an interval from `now`, never in the past.
    pub fn tick(&mut self, now: Instant) -> bool {
        if now < self.next {
            return false;
        }
        self.next += self.interval;
        if self.next <= now {
            self.next = now + self.interval;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stall_reported_once_and_resumed_before_next_frame() {
        let t0 = Instant::now();
        let mut d = StallDetector::new(STALL_AFTER, t0);
        assert!(d.poll(t0 + Duration::from_millis(2999)).is_none());
        assert!(matches!(
            d.poll(t0 + STALL_AFTER),
            Some(CaptureOutput::Stalled)
        ));
        assert!(d.poll(t0 + Duration::from_secs(10)).is_none());
        assert!(d.is_stalled());
        assert!(matches!(
            d.frame(t0 + Duration::from_secs(11)),
            Some(CaptureOutput::Resumed)
        ));
        assert!(d.frame(t0 + Duration::from_secs(11)).is_none());
        assert!(d.poll(t0 + Duration::from_secs(13)).is_none());
        assert!(d.poll(t0 + Duration::from_secs(14)).is_some());
    }

    #[test]
    fn pacer_holds_rate_and_does_not_burst() {
        let t0 = Instant::now();
        let mut p = Pacer::new(10, t0);
        assert!(p.tick(t0));
        assert!(!p.tick(t0 + Duration::from_millis(99)));
        assert!(p.tick(t0 + Duration::from_millis(100)));
        assert_eq!(p.deadline(), t0 + Duration::from_millis(200));
        // Late by a second: one tick, then the next is an interval later.
        assert!(p.tick(t0 + Duration::from_millis(1200)));
        assert!(!p.tick(t0 + Duration::from_millis(1250)));
        assert_eq!(p.deadline(), t0 + Duration::from_millis(1300));
        // 0 fps counts as 1.
        let mut slow = Pacer::new(0, t0);
        assert!(slow.tick(t0));
        assert_eq!(slow.deadline(), t0 + Duration::from_secs(1));
    }
}
