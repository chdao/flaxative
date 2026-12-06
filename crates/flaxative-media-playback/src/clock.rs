//! The playback clock: where in the media the player is now.
//!
//! With an audio output the clock is the audio itself (`AudioOut::played`, which the app
//! corrects for the output latency): video follows sound, never the other way round. Without
//! one (no audio track, or the audio ran out before the video) it is a monotonic clock that
//! stops while paused. Both run at the playback rate. The wall time comes from a
//! [`TimeSource`]; tests inject a [`ManualTime`] (feature `testing`).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::player::AudioOut;

/// A monotonic time, from any origin.
pub trait TimeSource: Send + Sync {
    fn now(&self) -> Duration;
}

/// The real monotonic clock.
#[derive(Debug)]
pub(crate) struct SystemTime(Instant);

impl SystemTime {
    pub(crate) fn new() -> Self {
        SystemTime(Instant::now())
    }
}

impl TimeSource for SystemTime {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// A clock that moves only when a test says so.
#[cfg(feature = "testing")]
#[derive(Debug, Default)]
pub struct ManualTime(Mutex<Duration>);

#[cfg(feature = "testing")]
impl ManualTime {
    /// Moves the clock forward by `by`.
    pub fn advance(&self, by: Duration) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) += by;
    }
}

#[cfg(feature = "testing")]
impl TimeSource for ManualTime {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
struct State {
    /// The media position at the last re-base.
    base: Duration,
    /// The wall time of the last re-base or resume (monotonic mode).
    anchor: Duration,
    rate: f64,
    paused: bool,
    /// Whether `AudioOut::played` drives the clock.
    audio: bool,
}

/// The clock one player's threads share.
pub(crate) struct PlaybackClock {
    time: Arc<dyn TimeSource>,
    audio: Option<Arc<dyn AudioOut>>,
    state: Mutex<State>,
}

impl PlaybackClock {
    /// A paused clock at zero, driven by `audio` when there is one.
    pub(crate) fn new(
        time: Arc<dyn TimeSource>,
        audio: Option<Arc<dyn AudioOut>>,
        rate: f32,
    ) -> Self {
        let anchor = time.now();
        PlaybackClock {
            state: Mutex::new(State {
                base: Duration::ZERO,
                anchor,
                rate: f64::from(rate),
                paused: true,
                audio: audio.is_some(),
            }),
            time,
            audio,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn position_of(&self, s: &State) -> Duration {
        let elapsed = match (&self.audio, s.audio) {
            (Some(audio), true) => audio.played(),
            _ if s.paused => Duration::ZERO,
            _ => self.time.now().saturating_sub(s.anchor),
        };
        // `mul_f64` panics on overflow; the rate is a small positive factor, but the clock
        // must never take the player thread down.
        let scaled =
            Duration::try_from_secs_f64(elapsed.as_secs_f64() * s.rate).unwrap_or(Duration::MAX);
        s.base.saturating_add(scaled)
    }

    /// The media position now.
    pub(crate) fn position(&self) -> Duration {
        let s = self.lock();
        self.position_of(&s)
    }

    /// Restarts the clock at `at`. In audio mode the caller has just flushed the output, so
    /// `played` counts from zero again.
    pub(crate) fn rebase(&self, at: Duration) {
        let mut s = self.lock();
        s.base = at;
        s.anchor = self.time.now();
    }

    pub(crate) fn set_paused(&self, paused: bool) {
        let mut s = self.lock();
        if paused == s.paused {
            return;
        }
        if !s.audio {
            if paused {
                s.base = self.position_of(&s);
            } else {
                s.anchor = self.time.now();
            }
        }
        s.paused = paused;
    }

    /// Changes the rate from here on (monotonic mode; in audio mode the player re-bases after
    /// flushing the audio played at the old rate).
    pub(crate) fn set_rate(&self, rate: f32) {
        let mut s = self.lock();
        s.base = self.position_of(&s);
        s.anchor = self.time.now();
        s.rate = f64::from(rate);
    }

    /// The audio ran out before the video: go on with the monotonic clock from here.
    pub(crate) fn use_wall_time(&self) {
        let mut s = self.lock();
        if s.audio {
            s.base = self.position_of(&s);
            s.anchor = self.time.now();
            s.audio = false;
        }
    }

    /// Back to the audio clock from where the wall clock is now, without a flush (#469): the
    /// sound that comes again plays on from this position. The output's `played` still counts
    /// what it played before, so the base takes it off.
    pub(crate) fn resume_audio(&self) {
        let mut s = self.lock();
        let Some(audio) = &self.audio else {
            return;
        };
        if s.audio {
            return;
        }
        let at = self.position_of(&s);
        let played = Duration::try_from_secs_f64(audio.played().as_secs_f64() * s.rate)
            .unwrap_or(Duration::MAX);
        s.base = at.saturating_sub(played);
        s.audio = true;
    }

    /// Back to the audio clock (after a seek, when the audio plays again).
    pub(crate) fn use_audio(&self) {
        let mut s = self.lock();
        s.audio = self.audio.is_some();
    }
}

#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::*;

    #[test]
    fn monotonic_clock_stops_while_paused_and_follows_the_rate() {
        let time = Arc::new(ManualTime::default());
        let clock = PlaybackClock::new(time.clone(), None, 1.0);
        time.advance(Duration::from_secs(1));
        assert_eq!(clock.position(), Duration::ZERO, "starts paused");
        clock.set_paused(false);
        time.advance(Duration::from_millis(500));
        assert_eq!(clock.position(), Duration::from_millis(500));
        clock.set_paused(true);
        time.advance(Duration::from_secs(3));
        assert_eq!(clock.position(), Duration::from_millis(500));
        clock.set_paused(false);
        clock.set_rate(2.0);
        time.advance(Duration::from_millis(250));
        assert_eq!(clock.position(), Duration::from_millis(1000));
        clock.rebase(Duration::from_secs(10));
        time.advance(Duration::from_millis(100));
        assert_eq!(clock.position(), Duration::from_millis(10_200));
    }

    /// An output whose `played` the test sets.
    #[derive(Default)]
    struct Played(Mutex<Duration>);

    impl AudioOut for Played {
        fn push(&self, _: &[i16]) -> bool {
            true
        }
        fn played(&self) -> Duration {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }
        fn queued(&self) -> Duration {
            Duration::ZERO
        }
        fn pause(&self, _: bool) {}
        fn flush(&self) {}
    }

    /// #469: the sound runs dry, the wall clock carries on from where it stopped, and the
    /// sound that comes again carries on from where the wall clock is.
    #[test]
    fn wall_clock_bridges_a_gap_in_the_sound() {
        let time = Arc::new(ManualTime::default());
        let audio = Arc::new(Played::default());
        let clock = PlaybackClock::new(time.clone(), Some(audio.clone()), 1.0);
        clock.set_paused(false);
        *audio.0.lock().unwrap() = Duration::from_millis(500);
        assert_eq!(clock.position(), Duration::from_millis(500));
        clock.use_wall_time();
        time.advance(Duration::from_millis(300));
        assert_eq!(clock.position(), Duration::from_millis(800));
        clock.resume_audio();
        assert_eq!(clock.position(), Duration::from_millis(800), "no jump");
        *audio.0.lock().unwrap() = Duration::from_millis(600);
        assert_eq!(clock.position(), Duration::from_millis(900));
        // Again: nothing changes.
        clock.resume_audio();
        assert_eq!(clock.position(), Duration::from_millis(900));
    }
}
