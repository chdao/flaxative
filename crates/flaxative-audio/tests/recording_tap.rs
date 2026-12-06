//! The recording tap (voice messages, plan Task 2): a second consumer of the microphone,
//! on the `NullHost`. The call's capture and the tap each get the frames, through chains of
//! their own; the tap has no gate and is not paused by the microphone test.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use flaxative_audio::{
    AudioEngine, ChainConfig, Denoiser, Direction, EngineEvent, FRAME_LEN, Frame, GateConfig,
    GateMode, NullConfig, NullControl, NullHost,
};

const TEN_MS: Duration = Duration::from_millis(10);

struct Rig {
    engine: AudioEngine,
    control: NullControl,
    _events: Receiver<EngineEvent>,
}

fn rig_with(config: NullConfig) -> Rig {
    let (host, control) = NullHost::with_config(config);
    let (tx, events) = mpsc::channel();
    let engine = AudioEngine::start(Arc::new(host), tx);
    Rig {
        engine,
        control,
        _events: events,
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
}

fn passthrough() -> ChainConfig {
    ChainConfig {
        denoise: Denoiser::None,
        gate: None,
        input_volume_percent: 100.0,
        stereo: false,
    }
}

fn drain(frames: &Receiver<Frame>) -> Vec<Frame> {
    frames.try_iter().collect()
}

fn rms(frames: &[Frame]) -> f64 {
    let (sum, n) =
        frames
            .iter()
            .flat_map(|f| f.samples.iter())
            .fold((0.0f64, 0usize), |(sum, n), &s| {
                let x = f64::from(s) / 32_768.0;
                (sum + x * x, n + 1)
            });
    if n == 0 { 0.0 } else { (sum / n as f64).sqrt() }
}

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-9).log10()
}

#[test]
fn tap_and_call_get_the_same_audio() {
    let rig = rig();
    let call = rig.engine.start_capture(passthrough());
    let tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.sync();
    rig.control.set_tone(Some((1000.0, 0.5)));
    rig.run(1000);
    let call = drain(&call);
    let tap = drain(&tap);
    assert_eq!(call.len(), 100);
    assert_eq!(tap.len(), 100);
    assert!(
        tap.iter()
            .all(|f| f.channels == 1 && f.samples.len() == FRAME_LEN)
    );
    let (a, b) = (db(rms(&call)), db(rms(&tap)));
    assert!((a - b).abs() < 1.0, "call {a} dB, tap {b} dB");
    assert!(b > -12.0, "the tap hears the tone: {b} dB");
}

#[test]
fn tap_has_no_gate() {
    let rig = rig();
    let gated = ChainConfig {
        gate: Some(GateConfig {
            mode: GateMode::Manual { threshold_rms: 0.5 },
            ..GateConfig::default()
        }),
        ..passthrough()
    };
    let call = rig.engine.start_capture(gated);
    // The same settings for the tap: the engine drops its gate.
    let tap = rig.engine.start_recording(gated, None);
    rig.engine.sync();
    rig.control.set_tone(Some((800.0, 0.05)));
    rig.run(1000);
    let call = drain(&call);
    let tap = drain(&tap);
    assert!(rms(&call[50..]) < 1e-4, "the call's gate stays shut");
    assert!(rms(&tap[50..]) > 0.02, "the tap records the tone");
}

#[test]
fn mic_test_does_not_pause_the_tap() {
    let rig = rig();
    let call = rig.engine.start_capture(passthrough());
    let tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.start_mic_test();
    rig.engine.sync();
    rig.control.set_tone(Some((1000.0, 0.5)));
    rig.run(1000);
    assert_eq!(drain(&tap).len(), 100);
    assert!(
        drain(&call).is_empty(),
        "the test keeps the call's frames (#1353)"
    );
}

#[test]
fn stopping_one_leaves_the_other() {
    // The call stops first.
    let rig = rig();
    let call = rig.engine.start_capture(passthrough());
    let tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.sync();
    rig.run(100);
    rig.engine.stop_capture();
    rig.engine.sync();
    let _ = (drain(&call), drain(&tap));
    rig.run(1000);
    assert!(drain(&call).is_empty());
    assert_eq!(drain(&tap).len(), 100);

    // The tap stops first.
    let rig = self::rig();
    let call = rig.engine.start_capture(passthrough());
    let tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.sync();
    rig.run(100);
    rig.engine.stop_recording();
    rig.engine.sync();
    let _ = (drain(&call), drain(&tap));
    rig.run(1000);
    assert_eq!(drain(&call).len(), 100);
    assert!(drain(&tap).is_empty());
}

#[test]
fn device_closes_with_the_last_consumer() {
    let rig = rig();
    let _tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.sync();
    assert!(
        rig.control.is_open(Direction::Input),
        "the tap alone opens it"
    );
    let _call = rig.engine.start_capture(passthrough());
    rig.engine.sync();
    rig.engine.stop_capture();
    rig.engine.sync();
    assert!(
        rig.control.is_open(Direction::Input),
        "the tap still wants it"
    );
    rig.engine.stop_recording();
    rig.engine.sync();
    assert!(!rig.control.is_open(Direction::Input));
}

#[test]
fn stereo_follows_the_config() {
    let rig = rig_with(NullConfig {
        input_channels: 2,
        ..NullConfig::default()
    });
    let tap = rig.engine.start_recording(
        ChainConfig {
            stereo: true,
            ..passthrough()
        },
        None,
    );
    rig.engine.sync();
    rig.control.set_tone(Some((1000.0, 0.5)));
    rig.run(100);
    let frames = drain(&tap);
    assert_eq!(frames.len(), 10);
    assert!(
        frames
            .iter()
            .all(|f| f.channels == 2 && f.samples.len() == FRAME_LEN * 2)
    );

    // A mono tap beside a stereo call gets mono frames.
    let _call = rig.engine.start_capture(ChainConfig {
        stereo: true,
        ..passthrough()
    });
    let tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.sync();
    rig.run(100);
    let frames = drain(&tap);
    assert!(!frames.is_empty());
    assert!(
        frames
            .iter()
            .all(|f| f.channels == 1 && f.samples.len() == FRAME_LEN)
    );
}

#[test]
fn unplug_ends_the_tap() {
    let rig = rig();
    let tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.sync();
    rig.run(100);
    let _ = drain(&tap);
    // Both microphones go away, one after the other: the engine falls back to the second,
    // then gives up on the input.
    rig.control.unplug_input();
    rig.engine.sync();
    rig.run(100);
    assert!(
        rig.control.is_open(Direction::Input),
        "the headset took over"
    );
    let _ = drain(&tap);
    rig.control.unplug_input();
    rig.engine.sync();
    rig.run(100);
    let _ = drain(&tap);
    assert!(
        matches!(tap.try_recv(), Err(mpsc::TryRecvError::Disconnected)),
        "the tap's receiver is disconnected"
    );
}

#[test]
fn a_dropped_tap_receiver_stops_only_the_tap() {
    let rig = rig();
    let call = rig.engine.start_capture(passthrough());
    let tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.sync();
    rig.run(100);
    drop(tap);
    let _ = drain(&call);
    rig.run(1000);
    assert_eq!(drain(&call).len(), 100);
    assert!(rig.control.is_open(Direction::Input));
}

#[test]
fn call_frames_flow_while_the_tap_is_not_drained() {
    let rig = rig();
    let call = rig.engine.start_capture(passthrough());
    let _tap = rig.engine.start_recording(passthrough(), None);
    rig.engine.sync();
    let mut got = 0;
    for _ in 0..60 {
        rig.run(1000);
        got += drain(&call).len();
    }
    assert_eq!(got, 6000);
}

/// Review finding 7: with only the tap on the microphone, the call's chain does not run:
/// no local level is measured, while the tap gets its frames.
#[test]
fn tap_alone_runs_no_call_chain() {
    let (host, control) = NullHost::with_config(NullConfig::default());
    let (tx, events) = mpsc::channel();
    let engine = AudioEngine::start(Arc::new(host), tx);
    let rig = Rig {
        engine,
        control,
        _events: mpsc::channel().1,
    };
    let tap = rig.engine.start_recording(passthrough(), None);
    rig.run(1_000);
    assert!(!drain(&tap).is_empty(), "the tap records");
    let levels = events
        .try_iter()
        .filter(|event| matches!(event, EngineEvent::LocalLevel { .. }))
        .count();
    assert_eq!(levels, 0, "no call chain ran");
    // With a call, the chain runs again.
    let _call = rig.engine.start_capture(passthrough());
    rig.run(1_000);
    let levels = events
        .try_iter()
        .filter(|event| matches!(event, EngineEvent::LocalLevel { .. }))
        .count();
    assert!(levels > 0, "the call's chain measures its level");
}

/// A processor that doubles every sample, as a stand-in for the gain control.
#[derive(Debug)]
struct Double;

impl flaxative_audio::CaptureProcessor for Double {
    fn process(&mut self, samples: &mut [i16], _channels: u8) {
        for sample in samples {
            *sample = sample.saturating_mul(2);
        }
    }
}

/// #1570: the tap runs a processor of its own (the gain control); the call's capture,
/// without one, is left as it was.
#[test]
fn tap_runs_its_own_processor() {
    let rig = rig();
    let call = rig.engine.start_capture(passthrough());
    let tap = rig
        .engine
        .start_recording(passthrough(), Some(Box::new(Double)));
    rig.engine.sync();
    rig.control.set_tone(Some((1000.0, 0.1)));
    rig.run(500);
    let (call, tap) = (drain(&call), drain(&tap));
    assert_eq!(tap.len(), 50);
    let (a, b) = (db(rms(&call)), db(rms(&tap)));
    assert!((b - a - 6.0).abs() < 0.5, "call {a} dB, tap {b} dB");
}
