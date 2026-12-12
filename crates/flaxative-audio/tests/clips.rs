//! Clip decoding, the clip cache, clip playback through the engine and the bundled chimes
//! (Voice spec §6 "Clips"). Playback runs on the `NullHost`: a virtual clock, no sound card.

use std::f32::consts::TAU;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use flaxative_audio::clip::{self, MAX_CLIP_BYTES};
use flaxative_audio::host::{
    AudioHost, AudioStream, DeviceInfo, ErrorCallback, HostError, HostListener,
    InputCallbackFactory, OutputCallback, OutputCallbackFactory, StreamFormat,
};
use flaxative_audio::{
    AudioEngine, Chime, Clip, ClipCache, ClipError, Direction, EngineEvent, NullControl, NullHost,
    SAMPLE_RATE, level,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const TEN_MS: Duration = Duration::from_millis(10);

/// A 16-bit PCM WAV file of a sine: `seconds` long, `peak` of full scale, the same signal on
/// every channel.
fn wav_sine(rate: u32, channels: u16, seconds: f32, freq: f32, peak: f32) -> Vec<u8> {
    let frames = (rate as f32 * seconds).round() as usize;
    let mut pcm = Vec::with_capacity(frames * usize::from(channels) * 2);
    for n in 0..frames {
        let sample = (peak * 32_767.0 * (TAU * freq * n as f32 / rate as f32).sin()) as i16;
        for _ in 0..channels {
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
    }
    wav(rate, channels, 16, &pcm)
}

/// A PCM WAV file around `pcm`.
fn wav(rate: u32, channels: u16, bits: u16, pcm: &[u8]) -> Vec<u8> {
    let block = channels * bits / 8;
    let mut file = Vec::with_capacity(44 + pcm.len());
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes()); // PCM
    file.extend_from_slice(&channels.to_le_bytes());
    file.extend_from_slice(&rate.to_le_bytes());
    file.extend_from_slice(&rate.wrapping_mul(u32::from(block)).to_le_bytes());
    file.extend_from_slice(&block.to_le_bytes());
    file.extend_from_slice(&bits.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    file.extend_from_slice(pcm);
    file
}

/// An 8-bit, 8 kHz, mono WAV file of silence: small enough to hold half a minute in a test.
fn wav_silence(seconds: u32) -> Vec<u8> {
    wav(8_000, 1, 8, &vec![0x80; 8_000 * seconds as usize])
}

/// The left channel of interleaved stereo.
fn left(stereo: &[i16]) -> Vec<i16> {
    stereo
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| pair[0])
        .collect()
}

/// The frequency of a clean tone, from its zero crossings.
fn frequency(mono: &[i16], rate: u32) -> f32 {
    let crossings = mono
        .windows(2)
        .filter(|pair| (pair[0] < 0) != (pair[1] < 0))
        .count();
    crossings as f32 / 2.0 / (mono.len() as f32 / rate as f32)
}

/// How long the signal is audible, in milliseconds: the 10 ms stereo blocks above `floor` RMS.
fn audible_ms(stereo: &[i16], floor: f32) -> usize {
    stereo
        .chunks(960)
        .filter(|block| level::rms(block) > floor)
        .count()
        * 10
}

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
    /// Run `ms` milliseconds of device time in 10 ms periods, letting the engine catch up
    /// after each.
    fn run(&self, ms: u64) {
        self.engine.sync();
        for _ in 0..ms / 10 {
            self.control.advance(TEN_MS);
            self.engine.sync();
        }
    }

    /// The tags of the clips reported finished so far.
    fn finished(&self) -> Vec<u64> {
        self.events
            .try_iter()
            .filter_map(|event| match event {
                EngineEvent::ClipFinished { tag } => Some(tag),
                _ => None,
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

#[test]
fn decodes_mp3_ogg_m4a_wav_fixtures_to_48k_stereo() {
    // Each fixture is half a second of a 440 Hz sine with a peak of 1/8 (ffmpeg's `sine`),
    // at the rate and channel count its name says.
    let fixtures: [(&str, &[u8], &str); 4] = [
        (
            "mp3",
            include_bytes!("fixtures/tone-44k-mono.mp3"),
            "audio/mpeg",
        ),
        (
            "ogg",
            include_bytes!("fixtures/tone-48k-stereo.ogg"),
            "audio/ogg",
        ),
        (
            "m4a",
            include_bytes!("fixtures/tone-44k-stereo.m4a"),
            "audio/mp4",
        ),
        (
            "wav",
            include_bytes!("fixtures/tone-22k-mono.wav"),
            "audio/wav",
        ),
    ];
    for (name, bytes, content_type) in fixtures {
        let clip = clip::decode(bytes, Some(content_type))
            .unwrap_or_else(|error| panic!("{name} should decode: {error}"));

        // 48 kHz interleaved stereo, whatever the file was.
        assert_eq!(clip.samples().len(), clip.frames() * 2, "{name}");
        let seconds = clip.frames() as f32 / SAMPLE_RATE as f32;
        assert!(
            (seconds - 0.5).abs() < 0.06,
            "{name}: {seconds} s instead of 0.5 s"
        );
        assert!(
            (clip.duration().as_secs_f32() - seconds).abs() < 0.001,
            "{name}"
        );

        // The tone is still the tone: same pitch, same level, on both channels.
        let samples = clip.samples();
        let middle = &samples[samples.len() / 4..samples.len() * 3 / 4];
        let pitch = frequency(&left(middle), SAMPLE_RATE);
        assert!((pitch - 440.0).abs() < 10.0, "{name}: {pitch} Hz");
        let rms = level::rms(middle);
        assert!(
            (rms - 0.125 / 2f32.sqrt()).abs() < 0.015,
            "{name}: rms {rms}"
        );
        assert!(
            middle
                .as_chunks::<2>()
                .0
                .iter()
                .all(|&[left, right]| (i32::from(left) - i32::from(right)).abs() < 400),
            "{name}: left and right differ"
        );

        // The content type is a hint: without one, with parameters or with a wrong one the
        // file is recognised by its content.
        for hint in [None, Some("audio/mpeg; charset=binary"), Some("text/html")] {
            let again = clip::decode(bytes, hint)
                .unwrap_or_else(|error| panic!("{name} with {hint:?}: {error}"));
            assert_eq!(again.frames(), clip.frames(), "{name} with {hint:?}");
        }
    }
}

#[test]
fn rejects_overlong_clip() {
    // 31 seconds is too long, 29 are fine.
    assert_eq!(
        clip::decode(&wav_silence(31), Some("audio/wav")),
        Err(ClipError::TooLong)
    );
    let fine = clip::decode(&wav_silence(29), Some("audio/wav")).expect("29 s is allowed");
    assert_eq!(fine.duration(), Duration::from_secs(29));

    // More than 20 MiB is refused before anything is decoded.
    let huge = vec![0u8; MAX_CLIP_BYTES + 1];
    assert_eq!(
        clip::decode(&huge, None),
        Err(ClipError::TooLarge {
            bytes: MAX_CLIP_BYTES + 1
        })
    );

    // Not audio at all, nothing at all, and a file cut short: errors, never a panic.
    assert!(matches!(
        clip::decode(b"<html>not a sound</html>", Some("audio/mpeg")),
        Err(ClipError::Unsupported(_))
    ));
    assert!(clip::decode(&[], None).is_err());
    let truncated = &include_bytes!("fixtures/tone-44k-stereo.m4a")[..600];
    assert!(clip::decode(truncated, Some("audio/mp4")).is_err());
    let header_only = &wav_sine(48_000, 2, 0.1, 440.0, 0.5)[..44];
    assert_eq!(
        clip::decode(header_only, Some("audio/wav")),
        Err(ClipError::Empty)
    );
}

#[test]
fn refuses_sample_rates_outside_8_to_192_khz() {
    // The rate comes from the file's header, and converting from a rate that shares no
    // factor with 48 kHz costs time and memory in proportion to it: a 4 KB file must not
    // be able to stall or take down the client.
    let pcm = vec![0u8; 4_000];
    for rate in [
        7_999,
        192_001,
        48_000_001,
        200_000_003,
        4_000_000_007,
        1,
        u32::MAX,
    ] {
        let started = std::time::Instant::now();
        let result = clip::decode(&wav(rate, 1, 16, &pcm), Some("audio/wav"));
        assert!(
            matches!(result, Err(ClipError::Unsupported(_))),
            "{rate} Hz: {result:?}"
        );
        // Without the bound the conversion runs for minutes or exhausts memory, so a wide
        // margin still tells the two apart; a busy CI runner has taken 3 s to get here.
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{rate} Hz took {:?} to refuse",
            started.elapsed()
        );
    }
    // The bounds themselves are fine.
    for rate in [8_000, 192_000] {
        let clip = clip::decode(&wav_sine(rate, 1, 0.2, 440.0, 0.5), Some("audio/wav"))
            .unwrap_or_else(|error| panic!("{rate} Hz should decode: {error}"));
        assert_eq!(clip.duration(), Duration::from_millis(200), "{rate} Hz");
    }
}

#[test]
fn odd_sample_rates_keep_their_whole_duration() {
    // Rates that share no factor with 48 kHz: the converter then works in blocks of a whole
    // second, and neither a clip shorter than a block nor the end of a longer one may be
    // lost.
    for (rate, seconds) in [
        (44_101, 0.0907),
        (44_101, 1.36),
        (11_027, 0.3),
        (191_999, 0.25),
        (47_999, 2.5),
    ] {
        let clip = clip::decode(&wav_sine(rate, 1, seconds, 440.0, 0.5), Some("audio/wav"))
            .unwrap_or_else(|error| panic!("{seconds} s at {rate} Hz should decode: {error}"));
        let decoded = clip.frames() as f32 / SAMPLE_RATE as f32;
        assert!(
            (decoded - seconds).abs() < 0.001,
            "{seconds} s at {rate} Hz decoded to {decoded} s"
        );
        // Audible to the end, at its own pitch.
        let samples = clip.samples();
        let tail = &samples[samples.len() - samples.len() / 4..];
        assert!(
            (level::rms(tail) - 0.5 / 2f32.sqrt()).abs() < 0.05,
            "{seconds} s at {rate} Hz: the end has rms {}",
            level::rms(tail)
        );
        let pitch = frequency(&left(samples), SAMPLE_RATE);
        assert!(
            (pitch - 440.0).abs() < 15.0,
            "{seconds} s at {rate} Hz: {pitch} Hz"
        );
    }
}

// ---------------------------------------------------------------------------
// Cache
// ---------------------------------------------------------------------------

#[test]
fn cache_evicts_least_recently_used_at_33() {
    let clip = |index: i16| Clip::from_stereo(vec![index; 2]);
    let mut cache = ClipCache::new(32);
    for index in 0..32 {
        cache.insert(format!("sound-{index}"), clip(index));
    }
    assert_eq!(cache.len(), 32);

    // Using the oldest entry makes the second-oldest the one to go.
    assert_eq!(cache.get("sound-0"), Some(clip(0)));
    cache.insert("sound-32", clip(32));
    assert_eq!(cache.len(), 32);
    assert!(cache.contains("sound-0"));
    assert!(!cache.contains("sound-1"));
    assert_eq!(cache.get("sound-1"), None);
    assert!(cache.contains("sound-2"));
    assert_eq!(cache.get("sound-32"), Some(clip(32)));

    // Inserting under a key that is there replaces the clip and takes no second slot.
    cache.insert("sound-2", clip(99));
    assert_eq!(cache.len(), 32);
    assert_eq!(cache.get("sound-2"), Some(clip(99)));

    // `contains` is not a use: sound-3 is now the oldest and goes next.
    assert!(cache.contains("sound-3"));
    cache.insert("sound-33", clip(33));
    assert!(!cache.contains("sound-3"));
    assert!(cache.contains("sound-4"));
}

#[test]
fn cache_keeps_to_its_byte_budget_and_forgets_on_request() {
    // A clip of `frames` stereo frames: 4 bytes a frame.
    let clip = |frames: usize, value: i16| Clip::from_stereo(vec![value; frames * 2]);
    assert_eq!(clip(10, 0).byte_len(), 40);
    let mut cache = ClipCache::with_budget(32, 100);
    cache.insert("a", clip(10, 1));
    cache.insert("b", clip(10, 2));
    assert_eq!(cache.byte_len(), 80);
    // Using `a` makes `b` the oldest: over the budget, it goes.
    assert!(cache.get("a").is_some());
    cache.insert("c", clip(10, 3));
    assert_eq!(cache.byte_len(), 80);
    assert!(!cache.contains("b"));
    assert!(cache.contains("a") && cache.contains("c"));
    // Replacing a clip counts its new size only.
    cache.insert("a", clip(15, 4));
    assert_eq!(cache.byte_len(), 100);
    assert_eq!(cache.len(), 2);
    // A clip over the whole budget stays alone: the one just stored is never dropped.
    cache.insert("huge", clip(100, 5));
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.byte_len(), 400);
    assert_eq!(cache.get("huge"), Some(clip(100, 5)));
    // The next one pushes it out.
    cache.insert("d", clip(1, 6));
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.byte_len(), 4);

    assert!(cache.remove("d"));
    assert!(!cache.remove("d"));
    assert!(cache.is_empty());
    assert_eq!(cache.byte_len(), 0);
}

#[test]
fn forget_clip_makes_the_engine_take_new_audio_under_a_key() {
    let rig = rig();
    let low = Bytes::from(wav_sine(48_000, 2, 0.3, 440.0, 0.5));
    let high = Bytes::from(wav_sine(48_000, 2, 0.5, 440.0, 0.5));
    assert_eq!(
        rig.engine.play_clip("sound", Some(low), 1.0, 1).unwrap(),
        Duration::from_millis(300)
    );
    // Cached: new bytes under the same key are ignored...
    assert_eq!(
        rig.engine
            .play_clip("sound", Some(high.clone()), 1.0, 2)
            .unwrap(),
        Duration::from_millis(300)
    );
    // ...until the key is forgotten.
    assert!(rig.engine.forget_clip("sound"));
    assert!(!rig.engine.has_clip("sound"));
    assert!(!rig.engine.forget_clip("sound"));
    assert_eq!(
        rig.engine.play_clip("sound", None, 1.0, 3),
        Err(ClipError::NotCached("sound".to_owned()))
    );
    assert_eq!(
        rig.engine.play_clip("sound", Some(high), 1.0, 3).unwrap(),
        Duration::from_millis(500)
    );
}

// The engine's own budget: 32 sounds of 30 s (184 MB) no longer all stay.
const _: () = assert!(flaxative_audio::CLIP_CACHE_BYTES < 32 * 30 * 48_000 * 4);

// ---------------------------------------------------------------------------
// Playback
// ---------------------------------------------------------------------------

#[test]
fn play_clip_mixes_into_output_and_reports_finished() {
    let rig = rig();
    // 300 ms of a half-scale sine, played at half gain.
    let sound = Bytes::from(wav_sine(48_000, 2, 0.3, 440.0, 0.5));

    // Not cached and no bytes: the caller has to fetch the sound first.
    assert_eq!(
        rig.engine.play_clip("guild:sound", None, 0.5, 7),
        Err(ClipError::NotCached("guild:sound".to_owned()))
    );
    assert!(!rig.engine.has_clip("guild:sound"));

    let duration = rig
        .engine
        .play_clip("guild:sound", Some(sound), 0.5, 7)
        .expect("the clip should decode");
    assert_eq!(duration, Duration::from_millis(300));
    assert!(rig.engine.has_clip("guild:sound"));

    // A remote participant talks over it: both are in the mix.
    for index in 0..20 {
        let tone: Vec<i16> = (index * 480..(index + 1) * 480)
            .flat_map(|n| {
                let sample = (0.1 * 32_767.0 * (TAU * 2_000.0 * n as f32 / 48_000.0).sin()) as i16;
                [sample, sample]
            })
            .collect();
        rig.engine
            .push_remote("user_1_abc", flaxative_audio::Frame::stereo(tone));
        rig.run(10);
    }
    let during = rig.control.take_output();
    assert!(
        rig.finished().is_empty(),
        "200 ms into a 300 ms clip it is still playing"
    );
    let steady = &during[during.len() / 2..];
    // Uncorrelated sines add in power: (0.5 × 0.5)² / 2 for the clip + 0.1² / 2 for the voice.
    let expected = ((0.25f32.powi(2) + 0.1f32.powi(2)) / 2.0).sqrt();
    let rms = level::rms(steady);
    assert!(
        (rms - expected).abs() < 0.02,
        "mixed rms {rms}, expected {expected}"
    );

    rig.engine.remove_remote("user_1_abc");
    rig.run(300);
    assert_eq!(rig.finished(), vec![7], "exactly one ClipFinished");
    let after = rig.control.take_output();
    let heard = audible_ms(&during, 0.01) + audible_ms(&after, 0.01);
    assert!(
        (290..=320).contains(&heard),
        "the 300 ms clip was audible for {heard} ms"
    );

    // Cached now: no bytes needed, and its own tag is reported.
    let again = rig
        .engine
        .play_clip("guild:sound", None, 1.0, 8)
        .expect("the clip is cached");
    assert_eq!(again, Duration::from_millis(300));
    rig.run(500);
    assert_eq!(rig.finished(), vec![8]);
    let replay = rig.control.take_output();
    let loud: Vec<i16> = replay
        .chunks(960)
        .filter(|block| level::rms(block) > 0.2)
        .flatten()
        .copied()
        .collect();
    assert!(
        (level::rms(&loud) - 0.5 / 2f32.sqrt()).abs() < 0.02,
        "at gain 1 the clip plays at its own level, got {}",
        level::rms(&loud)
    );

    // Undecodable bytes are an error and leave nothing behind.
    assert!(
        rig.engine
            .play_clip("broken", Some(Bytes::from_static(b"nope")), 1.0, 9)
            .is_err()
    );
    assert!(!rig.engine.has_clip("broken"));
    rig.run(50);
    assert!(rig.finished().is_empty());
}

#[test]
fn a_clip_shorter_than_the_mixers_prefill_still_plays_and_finishes() {
    let rig = rig();
    let blip = Bytes::from(wav_sine(48_000, 1, 0.005, 1_000.0, 0.5));
    let duration = rig.engine.play_clip("blip", Some(blip), 1.0, 1).unwrap();
    assert_eq!(duration, Duration::from_millis(5));
    rig.run(200);
    assert_eq!(rig.finished(), vec![1]);
    assert!(level::rms(&rig.control.take_output()) > 0.0);
}

#[test]
fn stop_clips_silences_the_clips_and_reports_them_finished() {
    let rig = rig();
    let sound = Bytes::from(wav_sine(48_000, 2, 2.0, 440.0, 0.5));
    rig.engine
        .play_clip("long", Some(sound.clone()), 1.0, 1)
        .unwrap();
    rig.engine.play_clip("long", None, 1.0, 2).unwrap();
    rig.run(200);
    assert!(rig.finished().is_empty());
    assert!(level::rms(&rig.control.take_output()) > 0.1);

    rig.engine.stop_clips();
    rig.run(100);
    let mut finished = rig.finished();
    finished.sort_unstable();
    assert_eq!(finished, vec![1, 2]);
    rig.control.take_output();
    rig.run(200);
    assert_eq!(level::rms(&rig.control.take_output()), 0.0);
    assert!(rig.finished().is_empty(), "each clip finishes once");
}

#[test]
fn stop_clip_stops_only_that_tag() {
    let rig = rig();
    // Two clips of 2 s on tags 1 and 2, and a chime.
    let sound = Bytes::from(wav_sine(48_000, 2, 2.0, 440.0, 0.5));
    rig.engine.play_clip("long", Some(sound), 1.0, 1).unwrap();
    rig.engine.play_clip("long", None, 1.0, 2).unwrap();
    let chime = rig.engine.play_chime(Chime::Mute, 1.0).unwrap();
    rig.run(100);
    assert!(rig.finished().is_empty());

    rig.engine.stop_clip(1);
    rig.run(50);
    assert_eq!(rig.finished(), vec![1], "only the stopped tag is reported");

    // A tag that is not playing (any more) is ignored: no second report, nothing else stops.
    rig.engine.stop_clip(1);
    rig.engine.stop_clip(99);
    rig.run(50);
    assert!(rig.finished().is_empty());

    // Tag 2 plays on, alone at its own level once the chime is over.
    rig.run(chime.as_millis() as u64);
    rig.control.take_output();
    rig.run(200);
    let after = rig.control.take_output();
    assert!(
        (level::rms(&after) - 0.5 / 2f32.sqrt()).abs() < 0.02,
        "one clip at gain 1 is left, got rms {}",
        level::rms(&after)
    );
    rig.run(2_000);
    assert_eq!(rig.finished(), vec![2], "the other clip played to its end");
}

#[test]
fn a_tag_played_again_replaces_its_clip() {
    let rig = rig();
    let sound = Bytes::from(wav_sine(48_000, 2, 0.3, 440.0, 0.5));
    rig.engine.play_clip("s", Some(sound), 1.0, 5).unwrap();
    rig.run(100);
    rig.engine.play_clip("s", None, 1.0, 5).unwrap();
    rig.run(250);
    assert!(
        rig.finished().is_empty(),
        "the second play started 100 ms in: still playing at 350 ms"
    );
    rig.run(150);
    assert_eq!(rig.finished(), vec![5]);
}

#[test]
fn clips_finish_unheard_when_no_output_device_can_be_opened() {
    let rig = rig();
    // Both loudspeakers are unplugged.
    rig.control.unplug_output();
    rig.control.unplug_output();
    rig.engine.sync();

    let sound = Bytes::from(wav_sine(48_000, 2, 0.3, 440.0, 0.5));
    rig.engine.play_clip("s", Some(sound), 1.0, 3).unwrap();
    rig.engine.play_chime(Chime::UserJoin, 1.0).unwrap();
    rig.run(20);
    assert_eq!(
        rig.finished(),
        vec![3],
        "nobody waits for a clip that cannot be played"
    );
    assert!(!rig.control.is_open(Direction::Output));
}

/// One loudspeaker that asks for its audio in periods of the test's choosing (the `NullHost`
/// always asks for 10 ms), and no microphone.
#[derive(Clone, Default)]
struct SlowHost {
    callback: Arc<Mutex<Option<OutputCallback>>>,
}

struct SlowStream(Arc<Mutex<Option<OutputCallback>>>);

impl AudioStream for SlowStream {
    fn format(&self) -> StreamFormat {
        SLOW_FORMAT
    }
}

impl Drop for SlowStream {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = None;
    }
}

const SLOW_FORMAT: StreamFormat = StreamFormat {
    sample_rate: 48_000,
    channels: 2,
};

impl SlowHost {
    /// The device asks for one period of `ms` milliseconds; what it was given.
    fn pull(&self, ms: usize) -> Vec<i16> {
        let mut period = vec![0i16; ms * 48 * 2];
        if let Some(callback) = self.callback.lock().unwrap().as_mut() {
            callback(&mut period);
        }
        period
    }
}

impl AudioHost for SlowHost {
    fn devices(&self, direction: Direction) -> Result<Vec<DeviceInfo>, HostError> {
        Ok(match direction {
            Direction::Input => Vec::new(),
            Direction::Output => vec![DeviceInfo {
                id: "slow".to_owned(),
                name: "Slow loudspeaker".to_owned(),
                is_default: true,
            }],
        })
    }

    fn open_input(
        &self,
        _device: Option<&str>,
        _callback: InputCallbackFactory,
        _error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError> {
        Err(HostError::NoDevice(Direction::Input))
    }

    fn open_output(
        &self,
        _device: Option<&str>,
        callback: OutputCallbackFactory,
        _error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError> {
        *self.callback.lock().unwrap() = Some(callback(SLOW_FORMAT));
        Ok(Box::new(SlowStream(Arc::clone(&self.callback))))
    }

    fn set_listener(&self, _listener: Option<HostListener>) {}
}

#[test]
fn a_short_clip_is_played_whole_on_a_device_with_a_long_period() {
    // A device period of 110 ms makes the mixer wait for 120 ms of a source before it
    // starts (its most). A clip just shorter than that is padded with silence to get it
    // played; the padding must not push the clip's beginning out of the queue.
    for clip_ms in [115usize, 95, 25] {
        let host = SlowHost::default();
        let (tx, events) = mpsc::channel();
        let engine = AudioEngine::start(Arc::new(host.clone()), tx);

        // A sound opens the loudspeaker, and the device shows its period.
        let opener = Bytes::from(wav_sine(48_000, 2, 0.01, 440.0, 0.5));
        engine.play_clip("opener", Some(opener), 1.0, 1).unwrap();
        for _ in 0..6 {
            engine.sync();
            host.pull(110);
        }
        engine.sync();

        // Every sample of the clip is far from zero, so the samples heard can be counted.
        let pcm: Vec<u8> = std::iter::repeat_n(8_000i16.to_le_bytes(), clip_ms * 48 * 2)
            .flatten()
            .collect();
        let sound = Bytes::from(wav(48_000, 2, 16, &pcm));
        let duration = engine.play_clip("short", Some(sound), 1.0, 2).unwrap();
        assert_eq!(duration, Duration::from_millis(clip_ms as u64));

        let mut heard = 0;
        for _ in 0..12 {
            engine.sync();
            let period = host.pull(110);
            heard += period.iter().filter(|sample| sample.abs() > 4_000).count();
        }
        engine.sync();
        assert_eq!(
            heard,
            clip_ms * 48 * 2,
            "a {clip_ms} ms clip was heard for {} ms",
            heard / 96
        );
        let finished: Vec<u64> = events
            .try_iter()
            .filter_map(|event| match event {
                EngineEvent::ClipFinished { tag } => Some(tag),
                _ => None,
            })
            .collect();
        assert_eq!(finished, vec![1, 2], "{clip_ms} ms");
    }
}

// ---------------------------------------------------------------------------
// Chimes
// ---------------------------------------------------------------------------

#[test]
fn every_chime_asset_decodes() {
    assert_eq!(Chime::ALL.len(), 15);
    let mut names: Vec<&str> = Chime::ALL.iter().map(|chime| chime.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 15, "every chime has its own file");

    for chime in Chime::ALL {
        let clip = chime
            .clip()
            .unwrap_or_else(|error| panic!("{chime:?} should decode: {error}"));
        assert!(
            clip.duration() > Duration::from_millis(300)
                && clip.duration() < Duration::from_secs(6),
            "{chime:?} lasts {:?}",
            clip.duration()
        );
        assert!(level::rms(clip.samples()) > 0.001, "{chime:?} is silent");
    }
    assert_eq!(Chime::UserJoin.name(), "user-join");
    assert_eq!(Chime::Deafen.name(), "deaf");
    assert_eq!(Chime::IncomingCall.name(), "incoming-ring");
    assert_eq!(Chime::CameraOn.name(), "camera-on");
    assert_eq!(Chime::CameraOff.name(), "camera-off");
}

#[test]
fn play_chime_is_heard_and_reports_no_clip_finished() {
    let rig = rig();
    let duration = rig
        .engine
        .play_chime(Chime::Mute, 1.0)
        .expect("the bundled chime decodes");
    assert_eq!(duration, Chime::Mute.clip().unwrap().duration());

    // A chime survives `stop_clips`: that is for soundboard and entrance sounds.
    rig.engine.stop_clips();
    rig.run(duration.as_millis() as u64 + 200);
    let played = rig.control.take_output();
    assert!(level::rms(&played) > 0.001, "the chime was not played");
    assert!(rig.finished().is_empty(), "chimes carry no tag");

    // Once it is over the output is silent again.
    rig.run(100);
    assert_eq!(level::rms(&rig.control.take_output()), 0.0);
}

#[test]
fn stop_chime_stops_only_that_chime() {
    let rig = rig();
    // Two join chimes and a clip of 2 s, all at once.
    let sound = Bytes::from(wav_sine(48_000, 2, 2.0, 440.0, 0.5));
    rig.engine.play_clip("long", Some(sound), 1.0, 1).unwrap();
    let join = rig.engine.play_chime(Chime::UserJoin, 1.0).unwrap();
    rig.engine.play_chime(Chime::UserJoin, 1.0).unwrap();
    rig.run(50);

    rig.engine.stop_chime(Chime::UserJoin);
    // Stopping what does not play is harmless.
    rig.engine.stop_chime(Chime::Deafen);
    rig.run(50);
    assert!(rig.finished().is_empty(), "chimes report nothing");

    // While the join chimes would still be playing, only the clip is heard.
    rig.control.take_output();
    rig.run(200);
    assert!(join > Duration::from_millis(500), "{join:?}");
    let after = rig.control.take_output();
    assert!(
        (level::rms(&after) - 0.5 / 2f32.sqrt()).abs() < 0.02,
        "only the clip is left, got rms {}",
        level::rms(&after)
    );
    rig.run(2_000);
    assert_eq!(rig.finished(), vec![1], "the clip played to its end");

    // Another chime plays on.
    rig.control.take_output();
    let mute = rig.engine.play_chime(Chime::Mute, 1.0).unwrap();
    rig.engine.stop_chime(Chime::UserJoin);
    rig.run(mute.as_millis() as u64 + 200);
    assert!(
        level::rms(&rig.control.take_output()) > 0.001,
        "the mute chime was stopped too"
    );
}

// ---------------------------------------------------------------------------
// Reserved clips (#1161): a stop that comes while the clip is still being decoded
// ---------------------------------------------------------------------------

/// The order a slow machine gives (CI run 458): the clips are reserved, the call is left
/// (`stop_clips`) while they are still being decoded on another thread, and only then are
/// they played. They never start, and each reports its end once, at the stop.
#[test]
fn stop_clips_cancels_the_clips_still_on_their_way() {
    let rig = rig();
    let sound = Bytes::from(wav_sine(48_000, 2, 2.0, 440.0, 0.5));
    let one = rig.engine.reserve_clip(1);
    let two = rig.engine.reserve_clip(2);
    assert_eq!((one.tag(), two.tag()), (1, 2));
    rig.engine.stop_clips();
    rig.run(20);
    let mut finished = rig.finished();
    finished.sort_unstable();
    assert_eq!(finished, vec![1, 2], "reported ended at the stop");

    rig.engine
        .play_reserved(one, "long", Some(sound), 1.0)
        .unwrap();
    rig.engine.play_reserved(two, "long", None, 1.0).unwrap();
    rig.control.take_output();
    rig.run(500);
    assert_eq!(level::rms(&rig.control.take_output()), 0.0, "nothing plays");
    assert!(rig.finished().is_empty(), "each clip finishes once");
}

/// `stop_clip` cancels the clip of its tag that is on its way, and only that one; the same
/// tag reserved again afterwards plays (one preview tag serves every preview).
#[test]
fn stop_clip_cancels_its_tag_on_its_way_and_a_new_reservation_plays() {
    let rig = rig();
    let sound = Bytes::from(wav_sine(48_000, 2, 1.0, 440.0, 0.5));
    let stopped = rig.engine.reserve_clip(7);
    let other = rig.engine.reserve_clip(8);
    rig.engine.stop_clip(7);
    let again = rig.engine.reserve_clip(7);
    rig.run(20);
    assert_eq!(rig.finished(), vec![7]);

    // They arrive in any order: the new one first, then the cancelled one.
    rig.engine
        .play_reserved(again, "tone", Some(sound), 1.0)
        .unwrap();
    rig.engine
        .play_reserved(stopped, "tone", None, 1.0)
        .unwrap();
    rig.engine.play_reserved(other, "tone", None, 1.0).unwrap();
    rig.run(200);
    assert!(level::rms(&rig.control.take_output()) > 0.1, "7 and 8 play");
    rig.run(1_200);
    let mut finished = rig.finished();
    finished.sort_unstable();
    assert_eq!(finished, vec![7, 8], "the two that played, each once");
}

/// A reserved clip that cannot be played reports its end from the engine, once; not again
/// when it was stopped first.
#[test]
fn a_reserved_clip_that_cannot_play_reports_its_end_once() {
    let rig = rig();
    let failing = rig.engine.reserve_clip(3);
    assert!(matches!(
        rig.engine.play_reserved(failing, "missing", None, 1.0),
        Err(ClipError::NotCached(_))
    ));
    rig.run(20);
    assert_eq!(rig.finished(), vec![3]);

    let failing = rig.engine.reserve_clip(4);
    rig.engine.stop_clip(4);
    assert!(
        rig.engine
            .play_reserved(failing, "missing", None, 1.0)
            .is_err()
    );
    rig.run(20);
    assert_eq!(rig.finished(), vec![4], "at the stop only");
}

/// Without a stop, a reserved clip plays like any other and finishes once.
#[test]
fn a_reserved_clip_plays_and_finishes() {
    let rig = rig();
    let sound = Bytes::from(wav_sine(48_000, 1, 0.2, 440.0, 0.5));
    let ticket = rig.engine.reserve_clip(5);
    let duration = rig
        .engine
        .play_reserved(ticket, "short", Some(sound), 1.0)
        .unwrap();
    assert_eq!(duration, Duration::from_millis(200));
    rig.run(100);
    assert!(level::rms(&rig.control.take_output()) > 0.1);
    rig.run(400);
    assert_eq!(rig.finished(), vec![5]);
}

// ---------------------------------------------------------------------------
// Sounds that arrive while they play
// ---------------------------------------------------------------------------

/// A 2 s 440 Hz tone in Ogg Opus (`tools/ffmpeg/make-fixtures.sh`), as the server may store
/// soundboard sounds.
const OPUS: &[u8] = include_bytes!("../../../fixtures/media/two_seconds_opus.ogg");

#[test]
fn ogg_opus_is_told_by_its_bytes() {
    assert!(clip::is_ogg_opus(OPUS));
    assert!(clip::is_ogg_opus(&OPUS[..clip::SNIFF_BYTES]));
    // Ogg Vorbis is Ogg too, but symphonia decodes it.
    let vorbis = std::fs::read("tests/fixtures/tone-48k-stereo.ogg").expect("fixture");
    assert!(!clip::is_ogg_opus(&vorbis));
    assert!(!clip::is_ogg_opus(&wav_sine(48_000, 1, 0.1, 440.0, 0.5)));
    // Too short to tell, or the magic elsewhere.
    assert!(!clip::is_ogg_opus(&OPUS[..30]));
    assert!(!clip::is_ogg_opus(b"OggS"));
    assert!(!clip::is_ogg_opus(&OPUS[1..]));
    // Symphonia has no Opus decoder: such a file is not `decode`'s.
    assert!(clip::decode(OPUS, Some("audio/ogg")).is_err());
}

/// Bytes that arrive a chunk at a time, as a download's; `fail_after` chunks, the download
/// fails instead of going on.
struct Arriving {
    chunks: std::vec::IntoIter<Vec<u8>>,
    current: Vec<u8>,
    fail_after: Option<usize>,
    served: usize,
}

impl Arriving {
    fn new(bytes: &[u8], chunk: usize, fail_after: Option<usize>) -> Self {
        Self {
            chunks: bytes
                .chunks(chunk)
                .map(<[u8]>::to_vec)
                .collect::<Vec<_>>()
                .into_iter(),
            current: Vec::new(),
            fail_after,
            served: 0,
        }
    }
}

impl std::io::Read for Arriving {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.current.is_empty() {
            if self.fail_after == Some(self.served) {
                return Err(std::io::ErrorKind::ConnectionAborted.into());
            }
            match self.chunks.next() {
                Some(chunk) => {
                    self.current = chunk;
                    self.served += 1;
                }
                None => return Ok(0),
            }
        }
        let n = buf.len().min(self.current.len());
        buf[..n].copy_from_slice(&self.current[..n]);
        self.current.drain(..n);
        Ok(n)
    }
}

fn decode_arriving(bytes: &[u8], fail_after: Option<usize>) -> (Result<(), ClipError>, Vec<i16>) {
    let mut samples = Vec::new();
    let result = clip::decode_stream(Arriving::new(bytes, 1_000, fail_after), &mut |part| {
        samples.extend_from_slice(part);
    });
    (result, samples)
}

#[test]
fn a_file_decoded_while_it_arrives_is_the_file_decoded_whole() {
    for file in [
        wav_sine(48_000, 1, 0.5, 440.0, 0.5),
        wav_sine(48_000, 2, 0.5, 440.0, 0.5),
        std::fs::read("tests/fixtures/tone-22k-mono.wav").expect("fixture"),
        std::fs::read("tests/fixtures/tone-48k-stereo.ogg").expect("fixture"),
        std::fs::read("tests/fixtures/tone-44k-mono.mp3").expect("fixture"),
    ] {
        let whole = clip::decode(&file, None).expect("decodes whole");
        let (result, streamed) = decode_arriving(&file, None);
        result.expect("decodes while arriving");
        assert_eq!(streamed.len(), whole.samples().len());
        assert_eq!(streamed, whole.samples());
    }
}

#[test]
fn a_file_that_stops_arriving_is_an_error_after_what_arrived() {
    let file = wav_sine(48_000, 1, 1.0, 440.0, 0.5);
    let (result, samples) = decode_arriving(&file, Some(20));
    assert!(result.is_err(), "a cut-short file is not whole");
    assert!(!samples.is_empty(), "what arrived was decoded");
    // Nothing arrived but the header: no audio, an error.
    let (result, samples) = decode_arriving(&file, Some(0));
    assert!(result.is_err());
    assert!(samples.is_empty());
}

#[test]
fn a_sound_arriving_past_30_seconds_is_refused_after_them() {
    let file = wav_silence(31);
    let (result, samples) = decode_arriving(&file, None);
    assert_eq!(result, Err(ClipError::TooLong));
    assert_eq!(samples.len(), 30 * 48_000 * 2);
}

/// `ms` of a half-scale 440 Hz tone, 48 kHz stereo, from sample `from`.
fn tone(from: usize, ms: usize) -> Vec<i16> {
    (from..from + ms * 48)
        .flat_map(|n| {
            let sample = (0.5 * 32_767.0 * (TAU * 440.0 * n as f32 / 48_000.0).sin()) as i16;
            [sample, sample]
        })
        .collect()
}

#[test]
fn a_streamed_clip_starts_before_its_end_and_is_kept_once_whole() {
    let rig = rig();
    let ticket = rig.engine.reserve_clip(11);
    let mut stream = rig.engine.stream_reserved(ticket, "arriving", 1.0);
    // Less than the start: nothing plays yet.
    stream.push(&tone(0, 50));
    rig.run(50);
    assert!(level::rms(&rig.control.take_output()) < 0.001);
    // The start is there: it plays while the rest arrives, 30 ms every 20 ms.
    stream.push(&tone(50 * 48, 70));
    let mut heard = Vec::new();
    for part in 0..10 {
        rig.run(20);
        heard.extend(rig.control.take_output());
        stream.push(&tone((120 + part * 30) * 48, 30));
    }
    assert!(
        audible_ms(&heard, 0.1) >= 150,
        "it played while it arrived ({} ms)",
        audible_ms(&heard, 0.1)
    );
    assert!(rig.finished().is_empty(), "not over while it arrives");
    assert!(
        !rig.engine.has_clip("arriving"),
        "not kept before it is whole"
    );
    stream.finish();
    assert!(rig.engine.has_clip("arriving"), "kept once whole");
    rig.run(600);
    heard.extend(rig.control.take_output());
    assert_eq!(rig.finished(), vec![11]);
    // All 420 ms of it, whole frames of the tone with nothing lost or doubled.
    let played = audible_ms(&heard, 0.1);
    assert!((400..=440).contains(&played), "{played} ms of 420 played");
}

#[test]
fn a_streamed_clip_that_catches_up_waits_for_the_rest() {
    let rig = rig();
    let ticket = rig.engine.reserve_clip(12);
    let mut stream = rig.engine.stream_reserved(ticket, "slow", 1.0);
    stream.push(&tone(0, 100));
    rig.run(300);
    let first = rig.control.take_output();
    assert!(audible_ms(&first, 0.1) >= 90);
    // Played out, and the rest has not come: it waits, silent, without ending.
    assert!(rig.finished().is_empty());
    stream.push(&tone(100 * 48, 100));
    stream.finish();
    rig.run(300);
    assert!(
        audible_ms(&rig.control.take_output(), 0.1) >= 90,
        "the rest plays"
    );
    assert_eq!(rig.finished(), vec![12]);
}

#[test]
fn a_streamed_clip_cut_short_ends_after_what_it_got_and_is_not_kept() {
    let rig = rig();
    let ticket = rig.engine.reserve_clip(13);
    let mut stream = rig.engine.stream_reserved(ticket, "cut", 1.0);
    stream.push(&tone(0, 150));
    stream.end();
    rig.run(400);
    assert!(audible_ms(&rig.control.take_output(), 0.1) >= 140);
    assert_eq!(rig.finished(), vec![13]);
    assert!(!rig.engine.has_clip("cut"));

    // A stream that never got any audio reports its end at once; so does one dropped.
    let ticket = rig.engine.reserve_clip(14);
    rig.engine.stream_reserved(ticket, "nothing", 1.0).end();
    let ticket = rig.engine.reserve_clip(15);
    drop(rig.engine.stream_reserved(ticket, "dropped", 1.0));
    rig.run(20);
    assert_eq!(rig.finished(), vec![14, 15]);

    // Stopped before it started: its end is reported at the stop, once.
    let ticket = rig.engine.reserve_clip(16);
    let mut stream = rig.engine.stream_reserved(ticket, "stopped", 1.0);
    rig.engine.stop_clip(16);
    stream.push(&tone(0, 200));
    stream.finish();
    rig.run(300);
    assert_eq!(rig.finished(), vec![16]);
    assert!(level::rms(&rig.control.take_output()) < 0.001);
}
