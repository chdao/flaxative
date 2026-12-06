//! Media playback sources: the sound of a playing video (Text chat 65).
//!
//! The player's decoder (`flaxative-media-playback`) pushes 48 kHz interleaved stereo `i16`
//! into a [`MediaAudio`]; the engine's worker hands it to the [`Mixer`](crate::Mixer) one
//! 10 ms frame at a time, just before the mix that plays it, as
//! [`SourceId::Media`](crate::SourceId::Media). What the mixer consumed is the player's
//! clock: [`MediaAudio::played`]. A paused source is neither heard nor consumed, so the
//! clock stops with it.
//!
//! Media sources start after one frame (not the voice prefill), have no level in
//! [`EngineEvent::RemoteLevels`](crate::EngineEvent::RemoteLevels) and only ever reach the
//! mixer: never the capture chain or the voice send.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::engine::Command;
use crate::frame::SAMPLE_RATE;
use crate::mixer::SourceId;

/// Most audio a media source holds before [`MediaAudio::push`] refuses more, in
/// milliseconds. The player keeps the rest in its own packet queue.
pub const MAX_MEDIA_QUEUE_MS: u32 = 500;

/// Interleaved stereo samples in one millisecond.
const SAMPLES_PER_MS: usize = (SAMPLE_RATE / 1000) as usize * 2;

const MAX_MEDIA_QUEUE_SAMPLES: usize = MAX_MEDIA_QUEUE_MS as usize * SAMPLES_PER_MS;

/// What the player and the engine's worker share about one media source.
#[derive(Debug, Default)]
pub(crate) struct MediaState {
    /// Interleaved stereo samples waiting for the mixer.
    pub(crate) queue: VecDeque<i16>,
    /// Samples (interleaved) handed to the mixer and not yet counted as played.
    pub(crate) in_mixer: usize,
    /// Samples (interleaved) the mixer consumed since open or the last flush.
    pub(crate) played: u64,
    /// Bumped by every flush, so the worker never counts audio from before one.
    pub(crate) epoch: u64,
    pub(crate) paused: bool,
    pub(crate) closed: bool,
}

/// One media source's shared state.
pub(crate) type SharedMedia = Arc<Mutex<MediaState>>;

pub(crate) fn lock(shared: &SharedMedia) -> MutexGuard<'_, MediaState> {
    // Every critical section leaves the state consistent, also one that panicked.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn duration_of(samples: u64) -> Duration {
    // Two interleaved samples per sample frame.
    Duration::from_nanos(samples / 2 * 1_000_000_000 / u64::from(SAMPLE_RATE))
}

/// The engine end of one media source; the last clone to go closes it.
struct Handle {
    id: SourceId,
    shared: SharedMedia,
    commands: mpsc::Sender<Command>,
}

impl Handle {
    fn close(&self) {
        {
            let mut state = lock(&self.shared);
            if state.closed {
                return;
            }
            state.closed = true;
            state.queue = VecDeque::new();
        }
        // The worker only goes away with the engine.
        let _ = self.commands.send(Command::CloseMedia(
            self.id.clone(),
            Arc::clone(&self.shared),
        ));
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.close();
    }
}

/// The sound of one playing video, opened with
/// [`AudioEngine::open_media`](crate::AudioEngine::open_media). Cheap to clone and to call
/// from any thread; the source leaves the mixer on [`close`](Self::close) or when the last
/// clone is dropped.
#[derive(Clone)]
pub struct MediaAudio {
    handle: Arc<Handle>,
}

impl std::fmt::Debug for MediaAudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaAudio")
            .field("id", &self.handle.id)
            .finish_non_exhaustive()
    }
}

impl MediaAudio {
    pub(crate) fn new(id: SourceId, shared: SharedMedia, commands: mpsc::Sender<Command>) -> Self {
        Self {
            handle: Arc::new(Handle {
                id,
                shared,
                commands,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, MediaState> {
        lock(&self.handle.shared)
    }

    /// Queue 48 kHz interleaved stereo for playback. `false` when that would take the queue
    /// past [`MAX_MEDIA_QUEUE_MS`]: nothing is taken, and the caller tries again later. An
    /// empty queue takes any amount, so a large block never waits forever. A trailing odd
    /// sample is ignored. A closed source takes everything and plays nothing.
    pub fn push(&self, interleaved_stereo_48k: &[i16]) -> bool {
        let whole = interleaved_stereo_48k.len() / 2 * 2;
        let samples = &interleaved_stereo_48k[..whole];
        let mut state = self.state();
        if state.closed {
            return true;
        }
        let queued = state.queue.len() + state.in_mixer;
        if queued > 0 && queued + samples.len() > MAX_MEDIA_QUEUE_SAMPLES {
            return false;
        }
        state.queue.extend(samples);
        true
    }

    /// Whether the source is closed: by [`close`](Self::close), or replaced by opening the same
    /// source again (read aloud's `open_speech`). Pushes to it are dropped.
    pub fn is_closed(&self) -> bool {
        self.state().closed
    }

    /// How much of this source the mixer has consumed since it was opened or last flushed.
    /// The device plays it [`AudioEngine::output_latency`](crate::AudioEngine::output_latency)
    /// later; this adds nothing for that.
    pub fn played(&self) -> Duration {
        duration_of(self.state().played)
    }

    /// How much audio is waiting to be played.
    pub fn queued(&self) -> Duration {
        let state = self.state();
        duration_of((state.queue.len() + state.in_mixer) as u64)
    }

    /// Pause or resume. A paused source is silent and its queue is kept, unconsumed, so
    /// [`played`](Self::played) stops.
    pub fn pause(&self, paused: bool) {
        self.state().paused = paused;
    }

    /// Drop everything queued and start [`played`](Self::played) over from 0: after a seek,
    /// the player counts from the seek target.
    pub fn flush(&self) {
        let mut state = self.state();
        state.queue.clear();
        state.in_mixer = 0;
        state.played = 0;
        state.epoch = state.epoch.wrapping_add(1);
    }

    /// Set the linear playback gain; see [`Mixer::set_gain`](crate::Mixer::set_gain).
    pub fn set_gain(&self, gain: f32) {
        let _ = self
            .handle
            .commands
            .send(Command::SetGain(self.handle.id.clone(), gain));
    }

    /// Take the source out of the mixer, for this handle and every clone of it.
    pub fn close(self) {
        self.handle.close();
    }
}
