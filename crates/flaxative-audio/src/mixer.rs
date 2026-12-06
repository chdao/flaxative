//! The playback mixer: every source that should be heard, summed into one stereo stream
//! (Voice spec §6 "Mixer").
//!
//! Each source has its own short queue and its own gain; the sum goes through the soft
//! clipper. The mixer is plain data and runs on the engine's worker thread, not in a device
//! callback.

use std::collections::{BTreeMap, VecDeque};

use crate::frame::{FRAME_LEN, Frame, SAMPLE_RATE, to_f32, to_i16};
use crate::level;
use crate::softclip::soft_clip;

/// Most audio a source may have queued, in milliseconds. A source that falls further behind
/// (a network stall that then delivers everything at once) loses its oldest audio, so it
/// catches up instead of staying late for the rest of the call.
pub const MAX_QUEUE_MS: u32 = 120;

/// Default for [`Mixer::set_prefill_ms`].
pub const DEFAULT_PREFILL_MS: u32 = 20;

/// Samples in one mixed frame: 10 ms of interleaved stereo.
const MIX_SAMPLES: usize = FRAME_LEN * 2;

/// Interleaved stereo samples in one millisecond.
const SAMPLES_PER_MS: usize = (SAMPLE_RATE / 1000) as usize * 2;

const MAX_QUEUE_SAMPLES: usize = MAX_QUEUE_MS as usize * SAMPLES_PER_MS;

/// What a mixer source is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceId {
    /// A remote participant's microphone, by LiveKit identity.
    Remote(String),
    /// A remote participant's screen-share sound, by LiveKit identity: its own source, with
    /// the stream's volume, apart from the same participant's microphone.
    Stream(String),
    /// A playing clip (soundboard sound, entrance sound), by the caller's tag.
    Clip(u64),
    /// A playing chime, by the engine's own counter (chimes carry no caller tag).
    Chime(u64),
    /// The microphone test's loop of the local microphone.
    MicTest,
    /// The sound of a playing video, by the player id ([`crate::media`]). It starts after
    /// one 10 ms frame instead of the prefill and has no level in
    /// [`take_levels`](Mixer::take_levels) (no speaking ring).
    Media(u64),
    /// The own line input heard locally (capture card spec §5.4, "Listen to this device"):
    /// the device a stream's sound comes from, played as a sound. Only the user's own
    /// source: no watched stream's volume, no deafen applies to it.
    LineMonitor,
    /// Read aloud's speech (read aloud spec §7.3), opened with
    /// [`AudioEngine::open_speech`](crate::AudioEngine::open_speech): one source, fed and
    /// clocked like [`SourceId::Media`] (no level, no speaking ring), on the sounds route.
    Speech,
}

impl SourceId {
    /// Whether this is a media playback source.
    fn is_media(&self) -> bool {
        matches!(self, SourceId::Media(_) | SourceId::Speech)
    }
}

#[derive(Debug, Default)]
struct Source {
    /// Interleaved stereo samples waiting to be played.
    queue: VecDeque<i16>,
    /// Whether the source is being played, as opposed to filling its queue first.
    playing: bool,
    /// Highest per-frame RMS since the levels were last taken, before gain.
    peak_rms: f32,
    /// Mixes since the last push.
    idle_mixes: u32,
}

/// Sums its sources into 10 ms stereo frames.
///
/// A source appears with its first [`push`](Self::push) and stays, silent when it has
/// nothing queued, until [`remove`](Self::remove). Gains are kept separately: one set before
/// the source's first frame applies from that frame on, and it survives `remove`, so a
/// participant whose track comes back (after a deafen, a reconnect) keeps their volume.
#[derive(Debug)]
pub struct Mixer {
    sources: BTreeMap<SourceId, Source>,
    gains: BTreeMap<SourceId, f32>,
    prefill_samples: usize,
    sum: Vec<f32>,
    chunk: Vec<i16>,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    /// A mixer without sources.
    pub fn new() -> Self {
        Self {
            sources: BTreeMap::new(),
            gains: BTreeMap::new(),
            prefill_samples: DEFAULT_PREFILL_MS as usize * SAMPLES_PER_MS,
            sum: vec![0.0; MIX_SAMPLES],
            chunk: vec![0; MIX_SAMPLES],
        }
    }

    /// How much audio a source must have queued before it starts (or, after running dry,
    /// resumes) playing, in milliseconds; at most [`MAX_QUEUE_MS`]. Frames arrive one by one
    /// while the device asks for several at once, so starting on the very first frame would
    /// leave a gap after it. 0 plays whatever is there.
    pub fn set_prefill_ms(&mut self, ms: u32) {
        self.prefill_samples = ms.min(MAX_QUEUE_MS) as usize * SAMPLES_PER_MS;
    }

    /// Set a source's linear gain (1.0 = unchanged). Negative values are silence and a
    /// non-finite value is 1.0. The source need not exist yet.
    pub fn set_gain(&mut self, id: SourceId, gain: f32) {
        let gain = if gain.is_finite() { gain.max(0.0) } else { 1.0 };
        self.gains.insert(id, gain);
    }

    /// The gain [`mix`](Self::mix) applies to a source: 1.0 unless set.
    pub fn gain(&self, id: &SourceId) -> f32 {
        self.gains.get(id).copied().unwrap_or(1.0)
    }

    /// Queue audio for a source, creating the source if needed. A mono frame plays on both
    /// channels; of more than two channels the first two are used. Beyond
    /// [`MAX_QUEUE_MS`] the oldest audio is dropped. A frame of any length is accepted; an
    /// incomplete trailing sample frame is ignored.
    pub fn push(&mut self, id: SourceId, frame: Frame) {
        let source = self.sources.entry(id).or_default();
        source.idle_mixes = 0;
        match frame.channels {
            0 => {}
            1 => source
                .queue
                .extend(frame.samples.iter().flat_map(|&sample| [sample, sample])),
            channels => source.queue.extend(
                frame
                    .samples
                    .chunks_exact(usize::from(channels))
                    .flat_map(|sample_frame| [sample_frame[0], sample_frame[1]]),
            ),
        }
        if source.queue.len() > MAX_QUEUE_SAMPLES {
            let excess = source.queue.len() - MAX_QUEUE_SAMPLES;
            source.queue.drain(..excess);
        }
    }

    /// Forget a source and its queued audio (its gain is kept; see [`Mixer`]).
    pub fn remove(&mut self, id: &SourceId) {
        self.sources.remove(id);
    }

    /// Forget a source, its queued audio and its gain: for sources that never come back (a
    /// clip that has finished), so their gains do not pile up.
    pub fn forget(&mut self, id: &SourceId) {
        self.sources.remove(id);
        self.gains.remove(id);
    }

    /// Forget the sources `which` selects that were given nothing for the last `mixes` mixes,
    /// with what they still hold (their gains are kept, as with [`remove`](Self::remove));
    /// `true` if any was.
    /// A participant's track delivers 10 ms every 10 ms, silence included, for as long as it
    /// is received, so one that delivered nothing for seconds is gone (#931).
    pub fn remove_idle(&mut self, mixes: u32, which: impl Fn(&SourceId) -> bool) -> bool {
        let before = self.sources.len();
        self.sources
            .retain(|id, source| source.idle_mixes < mixes || !which(id));
        self.sources.len() != before
    }

    /// Move the sources `which` selects, with what they hold, into `other` (a second
    /// loudspeaker's mixer, #933); `true` if any moved. A moved source waits for `other`'s
    /// prefill before it plays again, so a device with longer periods does not run it dry.
    /// Gains stay where they are: a caller that moves sources keeps their gains in both.
    pub fn move_sources(&mut self, other: &mut Mixer, which: impl Fn(&SourceId) -> bool) -> bool {
        let moving: Vec<SourceId> = self
            .sources
            .keys()
            .filter(|id| which(id))
            .cloned()
            .collect();
        for id in &moving {
            if let Some(mut source) = self.sources.remove(id) {
                source.playing = false;
                let target = other.sources.entry(id.clone()).or_default();
                // A source in both (pushed to each around the switch) keeps its order.
                source.queue.extend(target.queue.drain(..));
                target.queue = source.queue;
                if target.queue.len() > MAX_QUEUE_SAMPLES {
                    let excess = target.queue.len() - MAX_QUEUE_SAMPLES;
                    target.queue.drain(..excess);
                }
                target.playing = false;
                target.idle_mixes = target.idle_mixes.min(source.idle_mixes);
                target.peak_rms = target.peak_rms.max(source.peak_rms);
            }
        }
        !moving.is_empty()
    }

    /// Whether any source exists, playing or not.
    pub fn has_sources(&self) -> bool {
        !self.sources.is_empty()
    }

    /// The sources that exist, in order.
    pub fn sources(&self) -> impl Iterator<Item = &SourceId> {
        self.sources.keys()
    }

    /// Whether this source exists.
    pub fn contains(&self, id: &SourceId) -> bool {
        self.sources.contains_key(id)
    }

    /// How much audio a source has queued, in whole milliseconds (0 for an unknown source).
    pub fn queued_ms(&self, id: &SourceId) -> u32 {
        self.sources
            .get(id)
            .map_or(0, |source| (source.queue.len() / SAMPLES_PER_MS) as u32)
    }

    /// Produce the next 10 ms: `out` becomes a stereo frame holding the soft-clipped sum of
    /// every playing source's next 10 ms times its gain. Does not allocate when `out` already
    /// is a 10 ms stereo frame.
    pub fn mix(&mut self, out: &mut Frame) {
        self.sum.fill(0.0);
        for (id, source) in &mut self.sources {
            source.idle_mixes = source.idle_mixes.saturating_add(1);
            if !source.playing {
                // Start once the prefill is reached. An empty queue never starts, also with
                // a prefill of zero. Media is fed one frame at a time, just before the mix
                // that plays it (the player holds its own buffer): one frame is its prefill.
                let prefill = if id.is_media() {
                    MIX_SAMPLES
                } else {
                    self.prefill_samples
                };
                source.playing = !source.queue.is_empty() && source.queue.len() >= prefill;
            }
            if !source.playing {
                continue;
            }
            let take = source.queue.len().min(MIX_SAMPLES);
            if take < MIX_SAMPLES {
                // Ran dry: play what is left and fill the queue again before resuming.
                source.playing = false;
            }
            if take == 0 {
                continue;
            }
            self.chunk[take..].fill(0);
            for (slot, sample) in self.chunk.iter_mut().zip(source.queue.drain(..take)) {
                *slot = sample;
            }
            source.peak_rms = source.peak_rms.max(level::rms(&self.chunk));

            let gain = self.gains.get(id).copied().unwrap_or(1.0);
            if gain > 0.0 {
                for (sum, &sample) in self.sum.iter_mut().zip(&self.chunk[..take]) {
                    *sum += to_f32(sample) * gain;
                }
            }
        }
        soft_clip(&mut self.sum);

        out.channels = 2;
        out.samples.clear();
        out.samples.extend(self.sum.iter().copied().map(to_i16));
    }

    /// The highest 10 ms RMS level (0.0–1.0, before gain) of every source since the last
    /// call, for the speaking indicators; then the levels start over. Sorted by source.
    /// Media sources are left out: a video has no speaking ring.
    pub fn take_levels(&mut self) -> Vec<(SourceId, f32)> {
        self.sources
            .iter_mut()
            .filter(|(id, _)| !id.is_media())
            .map(|(id, source)| (id.clone(), std::mem::take(&mut source.peak_rms)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constant(value: i16) -> Frame {
        Frame::stereo(vec![value; MIX_SAMPLES])
    }

    #[test]
    fn media_starts_after_one_frame_whatever_the_prefill() {
        let mut mixer = Mixer::new();
        mixer.set_prefill_ms(60);
        mixer.push(SourceId::Media(1), constant(3_000));
        mixer.push(SourceId::Remote("alice".to_owned()), constant(1_000));
        let mut out = Frame::silence(2);
        mixer.mix(&mut out);
        // The voice waits for its prefill; the media frame plays at once, all of it.
        assert!(out.samples.iter().all(|&s| s == 3_000));
        assert_eq!(mixer.queued_ms(&SourceId::Media(1)), 0);
    }

    #[test]
    fn idle_sources_are_removed_and_keep_their_gain() {
        let alice = SourceId::Remote("alice".to_owned());
        let bob = SourceId::Remote("bob".to_owned());
        let mut mixer = Mixer::new();
        mixer.set_prefill_ms(0);
        mixer.set_gain(alice.clone(), 0.5);
        mixer.push(alice.clone(), constant(1_000));
        mixer.push(bob.clone(), constant(1_000));
        mixer.push(SourceId::Clip(1), constant(1_000));
        let mut out = Frame::silence(2);
        mixer.set_prefill_ms(60);
        for round in 0..100 {
            mixer.push(bob.clone(), constant(1_000));
            mixer.mix(&mut out);
            let removed = mixer.remove_idle(50, |id| matches!(id, SourceId::Remote(_)));
            assert_eq!(removed, round == 49, "round {round}");
        }
        // alice got one frame, less than the prefill, and nothing since: she is gone, with
        // the frame she never played. bob is fed; the clip is not selected.
        assert!(!mixer.contains(&alice));
        assert!(mixer.contains(&bob));
        assert!(mixer.contains(&SourceId::Clip(1)));
        assert_eq!(mixer.gain(&alice), 0.5, "the gain stays");
    }

    #[test]
    fn moved_sources_keep_their_audio_and_start_after_the_prefill() {
        let mut main = Mixer::new();
        let mut second = Mixer::new();
        main.push(SourceId::Stream("ada".into()), constant(1_000));
        main.push(SourceId::Stream("ada".into()), constant(1_000));
        main.push(SourceId::Remote("ada".into()), constant(2_000));
        main.push(SourceId::Remote("ada".into()), constant(2_000));
        let mut out = Frame::silence(2);
        main.mix(&mut out);
        assert!(main.move_sources(&mut second, |id| matches!(id, SourceId::Stream(_))));
        assert!(!main.contains(&SourceId::Stream("ada".into())));
        assert!(main.contains(&SourceId::Remote("ada".into())));
        assert_eq!(second.queued_ms(&SourceId::Stream("ada".into())), 10);
        // Below the prefill again: not played until it has 20 ms.
        second.mix(&mut out);
        assert!(out.samples.iter().all(|&s| s == 0));
        second.push(SourceId::Stream("ada".into()), constant(1_000));
        second.mix(&mut out);
        assert!(out.samples.iter().all(|&s| s != 0));
        assert!(!main.move_sources(&mut second, |id| matches!(id, SourceId::Stream(_))));
    }

    #[test]
    fn media_levels_are_not_reported() {
        let mut mixer = Mixer::new();
        mixer.set_prefill_ms(0);
        mixer.push(SourceId::Media(1), constant(10_000));
        mixer.push(SourceId::Remote("alice".to_owned()), constant(1_000));
        let mut out = Frame::silence(2);
        mixer.mix(&mut out);
        let levels = mixer.take_levels();
        assert_eq!(levels.len(), 1, "{levels:?}");
        assert_eq!(levels[0].0, SourceId::Remote("alice".to_owned()));
    }
}
