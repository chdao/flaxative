//! Media playback sources on the `NullHost` (Text chat 65): the sound of a playing video,
//! pushed by the player's decoder and clocked by what the mixer consumed.
//!
//! The pattern throughout, as in `tests/engine.rs`: `control.advance(10 ms)` runs the device
//! callbacks for 10 ms of device time, `engine.sync()` waits until the engine's worker has
//! caught up with them.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use flaxative_audio::media::MAX_MEDIA_QUEUE_MS;
use flaxative_audio::{
    AudioEngine, ChainConfig, Denoiser, EngineEvent, FRAME_LEN, Frame, MediaAudio, NullControl,
    NullHost, SourceId,
};

const TEN_MS: Duration = Duration::from_millis(10);

struct Rig {
    engine: AudioEngine,
    control: NullControl,
    events: Receiver<EngineEvent>,
}

fn rig() -> Rig {
    let (host, control) = NullHost::new();
    let (tx, events) = mpsc::channel();
    let engine = AudioEngine::start(Arc::new(host), tx);
    Rig {
        engine,
        control,
        events,
    }
}

impl Rig {
    fn run(&self, ms: u64) {
        for _ in 0..ms / 10 {
            self.control.advance(TEN_MS);
            self.engine.sync();
        }
    }

    fn drain_events(&self) -> Vec<EngineEvent> {
        self.events.try_iter().collect()
    }
}

/// `ms` milliseconds of interleaved 48 kHz stereo with every sample at `value`.
fn constant_ms(value: i16, ms: u64) -> Vec<i16> {
    vec![value; ms as usize * 48 * 2]
}

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Push everything, retrying (and letting the device run) while the source is full.
fn push_all(rig: &Rig, media: &MediaAudio, samples: &[i16]) {
    for chunk in samples.chunks(FRAME_LEN * 2) {
        while !media.push(chunk) {
            rig.run(10);
        }
    }
}

#[test]
fn media_frames_play_through_the_mixer_at_gain() {
    let rig = rig();
    let media = rig.engine.open_media(7);
    media.set_gain(0.5);
    assert!(media.push(&constant_ms(8_000, 300)));
    rig.engine.sync();
    rig.run(400);

    let played = rig.control.take_output();
    let at_gain = played.iter().filter(|&&s| (s - 4_000).abs() <= 2).count();
    // 300 ms of stereo at half gain; nothing else in the output but silence.
    assert_eq!(
        at_gain,
        300 * 48 * 2,
        "every pushed sample plays once at 0.5"
    );
    assert!(played.iter().all(|&s| s == 0 || (s - 4_000).abs() <= 2));
    assert_eq!(media.played(), ms(300));
}

#[test]
fn played_counts_only_consumed_samples() {
    let rig = rig();
    let media = rig.engine.open_media(1);
    assert!(media.push(&constant_ms(1_000, 200)));
    // Before the device has run, at most the playout ring is played: the worker may already
    // have mixed into it (it did on a loaded machine, 20 ms, while the tests ran beside other
    // test binaries), and runs at most the ring (50 ms, as below) ahead of the device.
    let early = media.played();
    assert!(early <= ms(50), "played {early:?} before the device ran");
    assert_eq!(
        early + media.queued(),
        ms(200),
        "what is not played is queued"
    );

    rig.engine.sync();
    rig.run(100);
    let played = media.played();
    // The mixer runs at most the playout ring ahead of the device.
    assert!(
        played >= ms(100) && played <= ms(150),
        "played {played:?} after 100 ms"
    );
    assert_eq!(
        played + media.queued(),
        ms(200),
        "what is not played is queued"
    );

    rig.run(300);
    assert_eq!(media.played(), ms(200));
    assert_eq!(media.queued(), Duration::ZERO);

    // Running dry does not advance the clock.
    rig.run(100);
    assert_eq!(media.played(), ms(200));
}

#[test]
fn paused_media_is_silent_and_not_consumed() {
    let rig = rig();
    let media = rig.engine.open_media(1);
    media.pause(true);
    assert!(media.push(&constant_ms(5_000, 200)));
    rig.engine.sync();
    rig.run(200);
    assert!(rig.control.take_output().iter().all(|&s| s == 0));
    assert_eq!(media.played(), Duration::ZERO);
    assert_eq!(media.queued(), ms(200));

    media.pause(false);
    rig.engine.sync();
    rig.run(300);
    assert_eq!(media.played(), ms(200));
    let loud = rig
        .control
        .take_output()
        .iter()
        .filter(|&&s| s == 5_000)
        .count();
    assert_eq!(loud, 200 * 48 * 2);

    // Pausing mid-way stops the clock where it is.
    assert!(media.push(&constant_ms(5_000, 200)));
    rig.engine.sync();
    rig.run(50);
    media.pause(true);
    rig.engine.sync();
    let at_pause = media.played();
    rig.run(200);
    assert_eq!(media.played(), at_pause);
    assert_eq!(at_pause + media.queued(), ms(400));
}

#[test]
fn flush_drops_the_queue_and_resets_played() {
    let rig = rig();
    let media = rig.engine.open_media(1);
    assert!(media.push(&constant_ms(5_000, 400)));
    rig.engine.sync();
    rig.run(100);
    assert!(media.played() > Duration::ZERO);

    media.flush();
    rig.control.take_output();
    assert_eq!(media.played(), Duration::ZERO);
    assert_eq!(media.queued(), Duration::ZERO);
    rig.run(100);
    assert_eq!(
        media.played(),
        Duration::ZERO,
        "nothing queued, nothing played"
    );
    // What the playout ring already held still plays; then silence.
    let output = rig.control.take_output();
    assert!(output[output.len() / 2..].iter().all(|&s| s == 0));

    // The clock starts again from what is pushed after the flush (the seek target).
    assert!(media.push(&constant_ms(5_000, 100)));
    rig.engine.sync();
    rig.run(200);
    assert_eq!(media.played(), ms(100));
}

#[test]
fn push_refuses_past_500_ms() {
    assert_eq!(MAX_MEDIA_QUEUE_MS, 500);
    let rig = rig();
    let media = rig.engine.open_media(1);
    media.pause(true);
    assert!(media.push(&constant_ms(1, 490)));
    assert!(!media.push(&constant_ms(1, 20)), "510 ms is past the cap");
    assert_eq!(media.queued(), ms(490), "a refused push takes nothing");
    assert!(media.push(&constant_ms(1, 10)));
    assert_eq!(media.queued(), ms(500));
    assert!(!media.push(&constant_ms(1, 10)));

    // Once some of it played there is room again.
    media.pause(false);
    rig.engine.sync();
    rig.run(100);
    assert!(media.push(&constant_ms(1, 50)));
}

#[test]
fn close_removes_the_source() {
    let rig = rig();
    let media = rig.engine.open_media(3);
    let other = media.clone();
    assert!(media.push(&constant_ms(5_000, 400)));
    rig.engine.sync();
    rig.run(50);

    media.close();
    rig.engine.sync();
    rig.run(200);
    let output = rig.control.take_output();
    assert!(
        output[output.len() / 2..].iter().all(|&s| s == 0),
        "the queue left with the source"
    );
    // A clone of a closed source plays nothing either.
    other.push(&constant_ms(5_000, 100));
    rig.engine.sync();
    rig.run(200);
    assert!(rig.control.take_output().iter().all(|&s| s == 0));
}

#[test]
fn last_clone_drop_closes() {
    let rig = rig();
    let first = rig.engine.open_media(4);
    let second = first.clone();
    assert!(first.push(&constant_ms(5_000, 450)));
    rig.engine.sync();
    rig.run(50);

    drop(first);
    rig.engine.sync();
    rig.run(100);
    let output = rig.control.take_output();
    assert!(
        output[output.len() / 2..].iter().all(|&s| s == 5_000),
        "one clone left: still playing"
    );

    drop(second);
    rig.engine.sync();
    rig.run(200);
    let output = rig.control.take_output();
    assert!(output[output.len() / 2..].iter().all(|&s| s == 0));
}

#[test]
fn media_levels_are_not_reported() {
    let rig = rig();
    let media = rig.engine.open_media(1);
    push_all(&rig, &media, &constant_ms(10_000, 300));
    rig.run(200);
    let levels: Vec<EngineEvent> = rig
        .drain_events()
        .into_iter()
        .filter(|event| matches!(event, EngineEvent::RemoteLevels(_)))
        .collect();
    assert!(
        levels.is_empty(),
        "no speaking ring for a video: {levels:?}"
    );
}

#[test]
fn media_never_reaches_capture() {
    let rig = rig();
    let frames = rig.engine.start_capture(ChainConfig {
        denoise: Denoiser::None,
        gate: None,
        input_volume_percent: 100.0,
        stereo: false,
    });
    let media = rig.engine.open_media(1);
    push_all(&rig, &media, &constant_ms(10_000, 300));
    rig.run(200);
    let captured: Vec<Frame> = frames.try_iter().collect();
    assert!(!captured.is_empty());
    assert!(
        captured
            .iter()
            .all(|frame| frame.samples.iter().all(|&s| s == 0)),
        "the microphone hears only its own (silent) input"
    );
}

#[test]
fn two_media_sources_mix_with_voice() {
    let rig = rig();
    let first = rig.engine.open_media(1);
    let second = rig.engine.open_media(2);
    second.set_gain(2.0);
    rig.engine
        .set_gain(SourceId::Remote("alice".to_owned()), 1.0);
    assert!(first.push(&constant_ms(4_000, 400)));
    assert!(second.push(&constant_ms(1_000, 400)));
    for _ in 0..30 {
        rig.engine
            .push_remote("alice", Frame::stereo(vec![1_000; FRAME_LEN * 2]));
        rig.run(10);
    }
    let output = rig.control.take_output();
    // 4000 + 2 × 1000 + 1000 while all three play.
    let all_three = output.iter().filter(|&&s| (s - 7_000).abs() <= 2).count();
    assert!(all_three >= 100 * 48 * 2, "{all_three} samples of the sum");
    // Each source keeps its own clock; both ran the whole time.
    assert!(first.played() >= ms(250) && second.played() >= ms(250));
}

#[test]
fn output_latency_defaults_to_20_ms_without_a_reported_one() {
    let rig = rig();
    assert_eq!(rig.engine.output_latency(), ms(20));
}

// Read aloud (plan Task 8): `SourceId::Speech`, one source on the sounds route, opened with
// `open_speech`.

const HEADSET: &str = "null-output-headset";

const SPEAKERS: &str = "null-output";

#[test]
fn speech_plays_on_the_sounds_device() {
    use flaxative_audio::StreamOutput;
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    let speech = rig.engine.open_speech();
    assert!(speech.push(&constant_ms(8_000, 200)));
    rig.engine.sync();
    rig.run(300);
    let headset = rig.control.take_output_of(HEADSET);
    assert!(headset.iter().filter(|&&s| s == 8_000).count() > 150 * 96);
    assert!(
        rig.control
            .take_output_of(SPEAKERS)
            .iter()
            .all(|&s| s != 8_000),
        "not on the output device"
    );

    rig.engine.set_stream_output(StreamOutput::SameAsOutput);
    rig.engine.sync();
    let speech = rig.engine.open_speech();
    assert!(speech.push(&constant_ms(6_000, 200)));
    rig.engine.sync();
    rig.run(300);
    assert!(
        rig.control
            .take_output_of(SPEAKERS)
            .iter()
            .filter(|&&s| s == 6_000)
            .count()
            > 150 * 96
    );
    assert_eq!(
        flaxative_audio::output_route(&SourceId::Speech),
        flaxative_audio::OutputRoute::Sound
    );
}

#[test]
fn speech_flush_is_silent_within_one_frame() {
    let rig = rig();
    let speech = rig.engine.open_speech();
    assert!(speech.push(&constant_ms(8_000, 400)));
    rig.engine.sync();
    rig.run(50);
    speech.flush();
    rig.engine.sync();
    rig.control.take_output();
    rig.run(100);
    // What the playout ring already held still plays (as for media); then silence.
    let after = rig.control.take_output();
    assert!(
        after[after.len() / 2..].iter().all(|&s| s == 0),
        "silent after a flush"
    );
    assert_eq!(speech.queued(), Duration::ZERO);
}

#[test]
fn open_speech_twice_replaces() {
    let rig = rig();
    let first = rig.engine.open_speech();
    let second = rig.engine.open_speech();
    rig.engine.sync();
    let _ = first.push(&constant_ms(1_000, 100));
    assert!(second.push(&constant_ms(2_000, 100)));
    rig.engine.sync();
    rig.run(200);
    let played = rig.control.take_output();
    assert!(
        played.iter().all(|&s| s != 1_000),
        "the replaced handle is not heard"
    );
    assert!(played.contains(&2_000));
}

#[test]
fn media_sources_unchanged() {
    let rig = rig();
    let a = rig.engine.open_media(1);
    let b = rig.engine.open_media(2);
    let speech = rig.engine.open_speech();
    assert!(a.push(&constant_ms(1_000, 100)));
    assert!(b.push(&constant_ms(2_000, 100)));
    assert!(speech.push(&constant_ms(4_000, 100)));
    rig.engine.sync();
    rig.run(200);
    let played = rig.control.take_output();
    assert!(played.contains(&7_000), "all three mix");
    assert!(a.played() > Duration::ZERO && speech.played() > Duration::ZERO);
}

#[test]
fn a_replaced_speech_handle_reports_closed() {
    let rig = rig();
    let first = rig.engine.open_speech();
    assert!(!first.is_closed());
    let second = rig.engine.open_speech();
    rig.engine.sync();
    assert!(first.is_closed());
    assert!(
        first.push(&constant_ms(1_000, 600)),
        "a closed source swallows pushes"
    );
    assert!(!second.is_closed());
}
