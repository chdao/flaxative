//! Whether the subscribed audio tracks deliver audio (#931).
//!
//! A receiving WebRTC audio track hands out 10 ms every 10 ms for as long as it is
//! subscribed, silence included: NetEq conceals and generates comfort noise when packets do
//! not come. A subscribed, unmuted track that delivers nothing for [`AUDIO_STALL`] has
//! stopped on its way to this client, and its participant cannot be heard. The session
//! logs it, once per stall, and logs again when the track delivers again, so that a log of
//! "nobody can be heard" says where the audio stopped.
//!
//! Plain state, no I/O: the session feeds it and logs what it hands out.

use std::collections::HashMap;
use std::time::Duration;

use flaxative_core::voice::TrackSource;
use tokio::time::Instant;

/// How long a subscribed, unmuted audio track may deliver nothing before it is reported.
pub(crate) const AUDIO_STALL: Duration = Duration::from_secs(5);

/// A track by `(identity, sid)`.
type Key = (String, String);

#[derive(Debug)]
struct Watched {
    source: TrackSource,
    /// The last frame, or when watching (re)started.
    since: Instant,
    /// The publisher muted the track: it is allowed to deliver nothing.
    muted: bool,
    /// Reported as stalled and not delivering since.
    stalled: bool,
}

/// What [`AudioWatch`] has to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AudioReport {
    /// The track has delivered nothing for `silent` while subscribed and unmuted. `stalled`
    /// of the `watched` (subscribed, unmuted) tracks are silent now, this one included.
    Stalled {
        sid: String,
        source: TrackSource,
        silent: Duration,
        stalled: usize,
        watched: usize,
    },
    /// A stalled track delivers again, after `silent`.
    Resumed {
        sid: String,
        source: TrackSource,
        silent: Duration,
    },
}

impl AudioReport {
    /// Whether no subscribed audio track delivers any more: no remote voice can be heard.
    pub(crate) fn nothing_heard(&self) -> bool {
        matches!(self, Self::Stalled { stalled, watched, .. } if stalled == watched)
    }
}

/// The subscribed audio tracks and when each last delivered.
#[derive(Debug, Default)]
pub(crate) struct AudioWatch {
    tracks: HashMap<Key, Watched>,
    /// The room is restoring its connection: nothing arrives, and that is no news.
    paused: bool,
}

impl AudioWatch {
    /// The track is subscribed from `now` on. Only audio sources are watched.
    pub(crate) fn watch(&mut self, key: Key, source: TrackSource, muted: bool, now: Instant) {
        if !matches!(
            source,
            TrackSource::Microphone | TrackSource::ScreenShareAudio
        ) {
            return;
        }
        self.tracks.insert(
            key,
            Watched {
                source,
                since: now,
                muted,
                stalled: false,
            },
        );
    }

    /// The track is no longer subscribed, or gone.
    pub(crate) fn forget(&mut self, key: &Key) {
        self.tracks.remove(key);
    }

    /// The participant left.
    pub(crate) fn forget_identity(&mut self, identity: &str) {
        self.tracks.retain(|(owner, _), _| owner != identity);
    }

    /// The publisher muted or unmuted the track; an unmuted track gets [`AUDIO_STALL`] from
    /// `now` before it is reported.
    pub(crate) fn muted(&mut self, key: &Key, muted: bool, now: Instant) {
        if let Some(track) = self.tracks.get_mut(key) {
            track.muted = muted;
            track.since = now;
            track.stalled = false;
        }
    }

    /// The room is restoring its connection (`true`) or restored it (`false`): every track
    /// gets [`AUDIO_STALL`] from `now` before it is reported.
    pub(crate) fn pause(&mut self, paused: bool, now: Instant) {
        self.paused = paused;
        for track in self.tracks.values_mut() {
            track.since = now;
        }
    }

    /// A frame of the track arrived; reports a stalled track that delivers again.
    pub(crate) fn frame(&mut self, key: &Key, now: Instant) -> Option<AudioReport> {
        let track = self.tracks.get_mut(key)?;
        let silent = now.saturating_duration_since(track.since);
        track.since = now;
        if !std::mem::take(&mut track.stalled) {
            return None;
        }
        Some(AudioReport::Resumed {
            sid: key.1.clone(),
            source: track.source,
            silent,
        })
    }

    /// The tracks that went silent since the last check, each reported once per stall.
    pub(crate) fn check(&mut self, now: Instant) -> Vec<AudioReport> {
        if self.paused {
            return Vec::new();
        }
        let silent = |track: &Watched| {
            !track.muted && now.saturating_duration_since(track.since) >= AUDIO_STALL
        };
        let watched = self.tracks.values().filter(|track| !track.muted).count();
        let stalled = self.tracks.values().filter(|track| silent(track)).count();
        let mut newly: Vec<Key> = self
            .tracks
            .iter()
            .filter(|(_, track)| !track.stalled && silent(track))
            .map(|(key, _)| key.clone())
            .collect();
        newly.sort();
        newly
            .into_iter()
            .filter_map(|key| {
                let track = self.tracks.get_mut(&key)?;
                track.stalled = true;
                Some(AudioReport::Stalled {
                    sid: key.1,
                    source: track.source,
                    silent: now.saturating_duration_since(track.since),
                    stalled,
                    watched,
                })
            })
            .collect()
    }
}

/// Logs what [`AudioWatch`] reported. Track ids and counts only, nothing about who.
pub(crate) fn log_report(report: &AudioReport) {
    let since_join_ms = crate::trace::ms();
    match report {
        AudioReport::Stalled {
            sid,
            source,
            silent,
            stalled,
            watched,
        } => {
            let silent_ms = silent.as_millis();
            if stalled == watched {
                tracing::warn!(
                    since_join_ms,
                    %sid,
                    ?source,
                    silent_ms,
                    stalled,
                    watched,
                    "voice: a subscribed audio track delivers no audio, and neither does any \
                     other: no remote voice can be heard (#931)"
                );
            } else {
                tracing::warn!(
                    since_join_ms,
                    %sid,
                    ?source,
                    silent_ms,
                    stalled,
                    watched,
                    "voice: a subscribed audio track delivers no audio; its participant \
                     cannot be heard (#931)"
                );
            }
        }
        AudioReport::Resumed {
            sid,
            source,
            silent,
        } => tracing::info!(
            since_join_ms,
            %sid,
            ?source,
            silent_ms = silent.as_millis(),
            "voice: a subscribed audio track delivers audio again"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(identity: &str, sid: &str) -> Key {
        (identity.to_owned(), sid.to_owned())
    }

    #[test]
    fn a_track_that_delivers_is_never_reported() {
        let start = Instant::now();
        let mut watch = AudioWatch::default();
        watch.watch(key("a", "TR_a"), TrackSource::Microphone, false, start);
        for step in 1..=1_000u64 {
            let now = start + Duration::from_millis(step * 10);
            assert_eq!(watch.frame(&key("a", "TR_a"), now), None);
            assert_eq!(watch.check(now), []);
        }
    }

    #[test]
    fn a_silent_track_is_reported_once_and_again_when_it_delivers() {
        let start = Instant::now();
        let mut watch = AudioWatch::default();
        watch.watch(key("a", "TR_a"), TrackSource::Microphone, false, start);
        watch.watch(key("b", "TR_b"), TrackSource::Microphone, false, start);
        // b keeps delivering, a stops.
        let mut now = start;
        for _ in 0..600 {
            now += Duration::from_millis(10);
            watch.frame(&key("b", "TR_b"), now);
        }
        assert_eq!(
            watch.check(now),
            [AudioReport::Stalled {
                sid: "TR_a".to_owned(),
                source: TrackSource::Microphone,
                silent: Duration::from_secs(6),
                stalled: 1,
                watched: 2,
            }]
        );
        // b's last frame was at `now`, so only a, again, could be due: it is not repeated.
        assert_eq!(watch.check(now + Duration::from_secs(4)), [], "once");
        let back = now + Duration::from_secs(10);
        assert_eq!(
            watch.frame(&key("a", "TR_a"), back),
            Some(AudioReport::Resumed {
                sid: "TR_a".to_owned(),
                source: TrackSource::Microphone,
                silent: Duration::from_secs(16),
            })
        );
        assert_eq!(watch.frame(&key("a", "TR_a"), back), None);
    }

    #[test]
    fn every_track_silent_at_once_says_so() {
        let start = Instant::now();
        let mut watch = AudioWatch::default();
        watch.watch(key("a", "TR_a"), TrackSource::Microphone, false, start);
        watch.watch(
            key("b", "TR_b"),
            TrackSource::ScreenShareAudio,
            false,
            start,
        );
        let reports = watch.check(start + AUDIO_STALL);
        assert_eq!(reports.len(), 2);
        assert!(reports.iter().all(|report| matches!(
            report,
            AudioReport::Stalled {
                stalled: 2,
                watched: 2,
                ..
            }
        )));
    }

    #[test]
    fn muted_unwatched_reconnecting_and_video_tracks_are_not_reported() {
        let start = Instant::now();
        let mut watch = AudioWatch::default();
        watch.watch(key("a", "TR_a"), TrackSource::Microphone, true, start);
        watch.watch(key("v", "TR_v"), TrackSource::ScreenShare, false, start);
        watch.watch(key("b", "TR_b"), TrackSource::Microphone, false, start);
        watch.watch(key("c", "TR_c"), TrackSource::Microphone, false, start);
        watch.forget(&key("b", "TR_b"));
        watch.forget_identity("c");
        assert_eq!(watch.check(start + Duration::from_secs(60)), []);

        // Unmuted: the stall is counted from the unmute.
        let unmuted = start + Duration::from_secs(60);
        watch.muted(&key("a", "TR_a"), false, unmuted);
        assert_eq!(watch.check(unmuted + Duration::from_secs(4)), []);
        // While the room reconnects nothing is expected, and afterwards the clock restarts.
        watch.pause(true, unmuted + Duration::from_secs(4));
        assert_eq!(watch.check(unmuted + Duration::from_secs(30)), []);
        let back = unmuted + Duration::from_secs(30);
        watch.pause(false, back);
        assert_eq!(watch.check(back + Duration::from_secs(4)), []);
        assert_eq!(watch.check(back + AUDIO_STALL).len(), 1);
    }
}
