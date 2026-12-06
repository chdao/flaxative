//! The line input (capture card spec §5.2–§5.4): a second capture stream that hands an input
//! device out raw, as 48 kHz stereo 10 ms frames, and may be heard on the sounds' loudspeaker.
//!
//! Everything runs on the `NullHost`: `control.advance(10 ms)` runs the device callbacks,
//! `engine.sync()` waits for the worker. No sound card is opened.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use flaxative_audio::{
    AudioEngine, ChainConfig, Denoiser, Direction, EngineEvent, FRAME_LEN, Frame, GateConfig,
    GateMode, LINE_DELAY_MS, LineInputEvent, NullConfig, NullControl, NullHost, OutputRoute,
    SAMPLE_RATE, SourceId, StreamOutput, gate, level, output_route,
};

// ---------------------------------------------------------------------------
// A global allocator that counts the allocations of the threads that ask for it.
// ---------------------------------------------------------------------------

struct CountingAllocator;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

fn note_allocation() {
    // `try_with`: the allocator also runs while a thread's locals are being torn down.
    let _ = COUNTING.try_with(|counting| {
        if counting.get() {
            let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
        }
    });
}

// SAFETY: every call is forwarded unchanged to the system allocator; the counting touches
// only `Cell`s in const-initialised thread locals, which never allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_allocation();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Number of heap allocations this thread makes while running `f`.
fn allocations_during(f: impl FnOnce()) -> usize {
    ALLOCATIONS.with(|count| count.set(0));
    COUNTING.with(|counting| counting.set(true));
    f();
    COUNTING.with(|counting| counting.set(false));
    ALLOCATIONS.with(Cell::get)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const TEN_MS: Duration = Duration::from_millis(10);

/// The `NullHost`'s devices: the default microphone stands for the user's microphone, the
/// second input for the capture card's audio input.
const MICROPHONE: &str = "null-input";
const CARD: &str = "null-input-headset";
const SPEAKERS: &str = "null-output";
const HEADSET: &str = "null-output-headset";

/// `len` samples of a sine at `rate` Hz sampling, starting `phase` samples in.
fn sine(freq: f32, peak: f32, rate: u32, phase: usize, len: usize) -> Vec<i16> {
    (phase..phase + len)
        .map(|n| (peak * 32_767.0 * (TAU * freq * n as f32 / rate as f32).sin()) as i16)
        .collect()
}

struct Rig {
    engine: AudioEngine,
    control: NullControl,
    events: Receiver<EngineEvent>,
}

fn rig_with(config: NullConfig) -> Rig {
    let (host, control) = NullHost::with_config(config);
    let (tx, events) = mpsc::channel();
    let engine = AudioEngine::start(Arc::new(host), tx);
    Rig {
        engine,
        control,
        events,
    }
}

fn rig() -> Rig {
    rig_with(NullConfig::default())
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

    fn line_events(&self) -> Vec<LineInputEvent> {
        self.drain_events()
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::LineInput(event) => Some(event),
                _ => None,
            })
            .collect()
    }

    /// Open the card's input, which must succeed.
    fn open_card(&self, monitor: bool) -> Receiver<Frame> {
        let frames = self
            .engine
            .open_line_input(Some(CARD), monitor)
            .expect("the card's input opens");
        self.engine.sync();
        frames
    }
}

fn drain(frames: &Receiver<Frame>) -> Vec<Frame> {
    frames.try_iter().collect()
}

fn samples(frames: &[Frame]) -> Vec<i16> {
    frames.iter().flat_map(|f| f.samples.clone()).collect()
}

fn channel(interleaved: &[i16], index: usize) -> Vec<i16> {
    interleaved.iter().skip(index).step_by(2).copied().collect()
}

/// The power of `freq` in `samples` (48 kHz), by the Goertzel algorithm, relative to the
/// signal's length.
fn goertzel(samples: &[i16], freq: f32) -> f32 {
    let coefficient = 2.0 * (TAU * freq / SAMPLE_RATE as f32).cos();
    let (mut previous, mut before) = (0.0f32, 0.0f32);
    for &sample in samples {
        let current = f32::from(sample) / 32_768.0 + coefficient * previous - before;
        before = previous;
        previous = current;
    }
    let power = previous * previous + before * before - coefficient * previous * before;
    power / samples.len().max(1) as f32
}

/// A chain that leaves the microphone alone, apart from a gate set to cut quiet sound.
fn gated() -> ChainConfig {
    ChainConfig {
        denoise: Denoiser::None,
        gate: Some(GateConfig {
            mode: GateMode::Manual {
                threshold_rms: gate::threshold_rms_for_slider(50.0),
            },
            ..GateConfig::default()
        }),
        input_volume_percent: 100.0,
        stereo: false,
    }
}

// ---------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------

#[test]
fn line_input_delivers_stereo_48k_10ms_frames() {
    let rig = rig();
    // The card is a stereo device: the game's left channel at 440 Hz, its right at 880 Hz.
    rig.control
        .set_stereo_tone(CARD, Some([(440.0, 0.25), (880.0, 0.25)]));
    let frames = rig.open_card(false);
    assert_eq!(rig.control.open_devices(Direction::Input), [CARD]);
    assert_eq!(
        rig.line_events(),
        [LineInputEvent::Started {
            name: CARD.to_owned()
        }]
    );

    rig.run(200);
    let captured = drain(&frames);
    assert_eq!(captured.len(), 20, "200 ms is twenty 10 ms frames");
    for frame in &captured {
        assert_eq!(frame.channels, 2);
        assert_eq!(frame.samples.len(), FRAME_LEN * 2);
    }
    // Left and right stay apart: the stream sends the game in stereo.
    let all = samples(&captured);
    let (left, right) = (channel(&all, 0), channel(&all, 1));
    assert!(goertzel(&left, 440.0) > 100.0 * goertzel(&left, 880.0));
    assert!(goertzel(&right, 880.0) > 100.0 * goertzel(&right, 440.0));
    assert!((level::rms(&left) - 0.25 / 2f32.sqrt()).abs() < 0.005);
    assert!((level::rms(&right) - 0.25 / 2f32.sqrt()).abs() < 0.005);
    // Nothing else was opened: no microphone, no loudspeaker.
    assert!(!rig.control.is_open(Direction::Output));
    // The delay line is there, and empty (spec §5.3).
    assert_eq!(LINE_DELAY_MS, 0);
}

#[test]
fn mono_device_is_doubled() {
    let rig = rig();
    let frames = rig.open_card(false);
    let fed = sine(440.0, 0.25, SAMPLE_RATE, 0, 4_800);
    rig.control.feed_input(&fed);
    rig.run(100);
    let all = samples(&drain(&frames));
    assert_eq!(all.len(), 4_800 * 2);
    // The mono card plays on both channels, sample for sample what it delivered.
    assert_eq!(channel(&all, 0), fed);
    assert_eq!(channel(&all, 1), fed);
}

#[test]
fn other_rates_are_resampled() {
    for (rate, channels) in [(44_100, 2), (96_000, 1), (32_000, 2)] {
        let rig = rig_with(NullConfig {
            input_rate: rate,
            input_channels: channels,
            ..NullConfig::default()
        });
        let frames = rig.open_card(false);
        rig.control
            .feed_input(&sine(440.0, 0.25, rate, 0, rate as usize));
        rig.run(1_000);
        let captured = drain(&frames);
        // One second of device audio is about a hundred 48 kHz frames (the resampler holds
        // back up to one chunk).
        assert!(
            (98..=100).contains(&captured.len()),
            "{rate} Hz × {channels}: {} frames",
            captured.len()
        );
        assert!(
            captured
                .iter()
                .all(|f| f.channels == 2 && f.samples.len() == FRAME_LEN * 2)
        );
        // Away from the start, the tone keeps its level and pitch.
        let all = samples(&captured[10..90]);
        let left = channel(&all, 0);
        assert!(
            (level::rms(&left) - 0.25 / 2f32.sqrt()).abs() < 0.01,
            "{rate} Hz: rms {}",
            level::rms(&left)
        );
        assert!(goertzel(&left, 440.0) > 100.0 * goertzel(&left, 880.0));
        assert_eq!(channel(&all, 0), channel(&all, 1));
    }
}

#[test]
fn quiet_tone_below_the_gate_arrives_unchanged() {
    let rig = rig();
    // The microphone captures too, through a chain whose gate cuts quiet sound.
    let microphone = rig.engine.start_capture(gated());
    let line = rig.open_card(false);
    // A quiet passage of a game: well below the gate's threshold.
    let quiet = sine(440.0, 0.004, SAMPLE_RATE, 0, 48_000);
    assert!(level::rms(&quiet) < gate::threshold_rms_for_slider(50.0) / 2.0);
    rig.control.feed_input(&quiet);
    rig.run(1_000);

    // No gate, no gain, no noise suppression on the line input: every sample as delivered.
    let all = samples(&drain(&line));
    assert_eq!(channel(&all, 0), quiet);
    assert_eq!(channel(&all, 1), quiet);
    // The microphone, same signal, was gated: what was cut is not cut on the line input.
    let gated = samples(&drain(&microphone));
    assert!(level::rms(&gated[24_000..]) < level::rms(&quiet) / 4.0);
}

/// What the microphone delivers over `ms` of a deterministic signal, and the levels the
/// chain reported, with or without a line input open (on `line_device`).
fn microphone_run(line_device: Option<&str>, monitor: bool) -> (Vec<Frame>, Vec<(f32, bool)>) {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    let microphone = rig.engine.start_capture(ChainConfig {
        denoise: Denoiser::Rnnoise,
        ..gated()
    });
    rig.engine.sync();
    let line = line_device.map(|device| {
        rig.engine
            .open_line_input(Some(device), monitor)
            .expect("the line input opens")
    });
    rig.engine.sync();
    let mut signal = sine(440.0, 0.3, SAMPLE_RATE, 0, 24_000);
    signal.extend(sine(440.0, 0.002, SAMPLE_RATE, 24_000, 24_000));
    signal.extend(sine(220.0, 0.2, SAMPLE_RATE, 48_000, 24_000));
    rig.control.feed_input(&signal);
    rig.run(1_500);
    if let Some(line) = &line {
        assert_eq!(drain(line).len(), 150, "the line input ran alongside");
        rig.engine.close_line_input();
    }
    rig.engine.sync();
    let levels = rig
        .drain_events()
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::LocalLevel { rms, gate_open, .. } => Some((rms, gate_open)),
            _ => None,
        })
        .collect();
    // The microphone is still open and capturing after the line input closed.
    assert!(
        rig.control
            .open_devices(Direction::Input)
            .contains(&MICROPHONE.to_owned())
    );
    (drain(&microphone), levels)
}

#[test]
fn microphone_capture_is_unaffected_by_line_input() {
    let (alone, alone_levels) = microphone_run(None, false);
    assert_eq!(alone.len(), 150);
    // Bit for bit the same frames and the same chain state (its levels and gate), whether
    // the line input runs beside it on another device, on the same device, or is heard.
    for (device, monitor) in [(CARD, false), (MICROPHONE, false), (CARD, true)] {
        let (beside, levels) = microphone_run(Some(device), monitor);
        assert_eq!(beside, alone, "line input on {device}, monitor {monitor}");
        assert_eq!(
            levels, alone_levels,
            "line input on {device}, monitor {monitor}"
        );
    }
}

// ---------------------------------------------------------------------------
// Monitoring
// ---------------------------------------------------------------------------

#[test]
fn output_route_of_line_monitor_is_sound() {
    assert_eq!(output_route(&SourceId::LineMonitor), OutputRoute::Sound);
}

#[test]
fn monitor_plays_on_the_sounds_output_device_when_set() {
    let rig = rig();
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    rig.engine.sync();
    let frames = rig.open_card(true);
    rig.control.set_tone(Some((440.0, 0.4)));
    rig.run(500);
    assert_eq!(drain(&frames).len(), 50, "heard and handed out");
    // Only the sounds' loudspeaker opened, and it plays the card at its own level.
    assert_eq!(rig.control.open_devices(Direction::Output), [HEADSET]);
    let played = rig.control.take_output_of(HEADSET);
    let tail = &played[played.len() - 200 * 96..];
    assert!(
        (level::rms(tail) - 0.4 / 2f32.sqrt()).abs() < 0.02,
        "{}",
        level::rms(tail)
    );
    assert!(rig.control.take_output_of(SPEAKERS).is_empty());

    // Deafening and the watched streams' volumes are gains of other sources: a participant's
    // stream turned down leaves the own card as it is.
    rig.engine.set_gain(SourceId::Stream("ada".into()), 0.0);
    rig.run(200);
    let played = rig.control.take_output_of(HEADSET);
    assert!((level::rms(&played) - 0.4 / 2f32.sqrt()).abs() < 0.02);
    assert_eq!(drain(&frames).len(), 20);

    // Switched off while live: silence there, the hand-out goes on.
    rig.engine.set_line_monitor(false);
    rig.run(300);
    let played = rig.control.take_output_of(HEADSET);
    assert!(level::rms(&played[played.len() - 100 * 96..]) < 0.001);
    assert_eq!(drain(&frames).len(), 30);

    // And on again; without a sounds output device it plays with everything else.
    rig.engine.set_line_monitor(true);
    rig.engine.set_stream_output(StreamOutput::SameAsOutput);
    rig.run(300);
    let played = rig.control.take_output_of(SPEAKERS);
    assert!((level::rms(&played[played.len() - 100 * 96..]) - 0.4 / 2f32.sqrt()).abs() < 0.02);
}

#[test]
fn monitor_off_plays_nothing() {
    let rig = rig();
    let frames = rig.open_card(false);
    rig.control.set_tone(Some((440.0, 0.4)));
    rig.run(500);
    assert_eq!(drain(&frames).len(), 50);
    // No loudspeaker was opened for it, so nothing was played.
    assert!(rig.control.open_devices(Direction::Output).is_empty());
    assert!(rig.control.take_output().is_empty());
}

// ---------------------------------------------------------------------------
// Ending
// ---------------------------------------------------------------------------

#[test]
fn device_loss_reports_lost_and_closes() {
    let rig = rig();
    let microphone = rig.engine.start_capture(gated());
    let frames = rig.open_card(true);
    rig.control.set_tone(Some((440.0, 0.4)));
    rig.run(200);
    assert_eq!(drain(&frames).len(), 20);
    rig.drain_events();

    // The card's USB cable is pulled.
    rig.control.unplug(Direction::Input, CARD);
    rig.engine.sync();
    rig.run(100);
    let events = rig.drain_events();
    let line: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::LineInput(event) => Some(event.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(line, [LineInputEvent::Lost]);
    // The microphone's own fallback is not set off: it never was on the card.
    assert!(!events.contains(&EngineEvent::DeviceLost { input: true }));

    // Closed: the receiver ends, nothing is reopened (not even the default input for it),
    // and the monitor left the mix.
    drain(&frames);
    assert!(
        frames
            .try_recv()
            .is_err_and(|e| e == mpsc::TryRecvError::Disconnected)
    );
    assert_eq!(rig.control.open_devices(Direction::Input), [MICROPHONE]);
    rig.control.plug(Direction::Input, CARD, "USB Video");
    rig.engine.sync();
    rig.run(3_000);
    std::thread::sleep(Duration::from_millis(2_100));
    rig.run(20);
    assert_eq!(rig.control.open_devices(Direction::Input), [MICROPHONE]);
    assert!(rig.line_events().is_empty());
    assert!(
        !rig.control.is_open(Direction::Output),
        "the monitor's loudspeaker closed"
    );
    // The microphone carried on throughout.
    assert!(drain(&microphone).len() >= 330);
}

#[test]
fn a_failing_stream_is_lost_too() {
    let rig = rig();
    let frames = rig.open_card(false);
    rig.drain_events();
    // A driver that gives up while the card stays listed.
    rig.control.fail_stream(Direction::Input);
    rig.run(20);
    assert_eq!(rig.line_events(), [LineInputEvent::Lost]);
    assert!(!rig.control.is_open(Direction::Input));
    drain(&frames);
    assert!(
        frames
            .try_recv()
            .is_err_and(|e| e == mpsc::TryRecvError::Disconnected)
    );
}

#[test]
fn an_input_that_cannot_be_opened_fails_and_opens_nothing() {
    let rig = rig();
    rig.drain_events();
    let opened = rig.engine.open_line_input(Some("gone"), true);
    assert!(opened.is_err());
    rig.engine.sync();
    let events = rig.line_events();
    assert!(
        matches!(events.as_slice(), [LineInputEvent::Failed(_)]),
        "{events:?}"
    );
    rig.run(500);
    // Never the default input instead, never the microphone (spec §5.1), and no retry.
    assert!(!rig.control.is_open(Direction::Input));
    assert!(!rig.control.is_open(Direction::Output));
    assert!(rig.line_events().is_empty());
}

#[test]
fn close_releases_the_stream() {
    let rig = rig();
    let frames = rig.open_card(true);
    assert!(matches!(
        rig.line_events().as_slice(),
        [LineInputEvent::Started { .. }]
    ));
    rig.control.set_tone(Some((440.0, 0.4)));
    rig.run(200);
    assert!(rig.control.is_open(Direction::Input));
    assert!(rig.control.is_open(Direction::Output));

    rig.engine.close_line_input();
    rig.engine.sync();
    assert!(!rig.control.is_open(Direction::Input));
    drain(&frames);
    assert!(
        frames
            .try_recv()
            .is_err_and(|e| e == mpsc::TryRecvError::Disconnected)
    );
    // The monitor left the mix: the loudspeaker plays silence, then closes.
    rig.run(200);
    let played = rig.control.take_output();
    assert!(level::rms(&played[played.len() - 100 * 96..]) < 0.001);
    std::thread::sleep(Duration::from_millis(2_100));
    rig.run(20);
    assert!(!rig.control.is_open(Direction::Output));
    // Closing reports nothing: the caller asked for it.
    assert!(rig.line_events().is_empty());
    // Closing again, or with nothing open, is harmless.
    rig.engine.close_line_input();
    rig.engine.set_line_monitor(true);
    rig.engine.sync();
    assert!(!rig.control.is_open(Direction::Input));
}

#[test]
fn opening_again_replaces_the_line_input() {
    let rig = rig();
    let first = rig.open_card(false);
    let second = rig
        .engine
        .open_line_input(Some(MICROPHONE), false)
        .expect("opens");
    rig.engine.sync();
    assert_eq!(rig.control.open_devices(Direction::Input), [MICROPHONE]);
    drain(&first);
    assert!(
        first
            .try_recv()
            .is_err_and(|e| e == mpsc::TryRecvError::Disconnected)
    );
    rig.run(100);
    assert_eq!(drain(&second).len(), 10);
}

#[test]
fn dropping_the_receiver_closes_the_line_input() {
    let rig = rig();
    let frames = rig.open_card(false);
    rig.run(50);
    drop(frames);
    rig.run(50);
    assert!(!rig.control.is_open(Direction::Input));
}

#[test]
fn line_input_callbacks_do_not_allocate() {
    // A card at 44.1 kHz stereo, heard on the sounds' loudspeaker, beside the microphone.
    let rig = rig_with(NullConfig {
        input_rate: 44_100,
        input_channels: 2,
        output_rate: 44_100,
        output_channels: 2,
    });
    rig.engine
        .set_stream_output(StreamOutput::Device(Some(HEADSET.to_owned())));
    let microphone = rig.engine.start_capture(ChainConfig::default());
    let frames = rig.open_card(true);
    rig.control.set_tone(Some((440.0, 0.25)));
    let step = || {
        let allocations = allocations_during(|| rig.control.advance(TEN_MS));
        rig.engine.sync();
        allocations
    };
    for _ in 0..50 {
        step();
    }
    let allocations: usize = (0..200).map(|_| step()).sum();
    assert_eq!(
        allocations, 0,
        "the device callbacks allocated {allocations} times in 2 s"
    );
    assert!(drain(&frames).len() > 200);
    assert!(drain(&microphone).len() > 200);
    assert!(level::rms(&rig.control.take_output_of(HEADSET)) > 0.05);
}

#[test]
fn dropping_the_engine_closes_the_line_input() {
    let rig = rig();
    let frames = rig.open_card(true);
    let Rig {
        engine, control, ..
    } = rig;
    drop(engine);
    assert!(!control.is_open(Direction::Input));
    assert!(frames.recv().is_err());
}
