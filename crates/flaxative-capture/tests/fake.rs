//! The fake capture backends (feature `fake`) and the `Unsupported` stubs of
//! `default_backends()`: what the runtime and the devserver drive in tests (Screen share 3).

use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use flaxative_capture::fake::{FakeAudioCapturer, FakeCaptureControl, FakeScreenCapturer};
use std::collections::BTreeMap;

use flaxative_capture::{
    AppMatch, AudioMode, AudioRule, AudioTarget, CaptureError, CaptureOutput, CaptureTarget,
    EndReason, FRAME_SAMPLES, SAMPLE_RATE, STALL_AFTER, ScreenCapturer, SourceChoice, SourceKind,
    StreamAudioCapturer, StreamAudioFrame, Unsupported, default_backends,
};
use flaxative_video::pattern::read_counter;

fn target(max_width: u32, max_height: u32, fps: u32) -> CaptureTarget {
    CaptureTarget {
        max_width,
        max_height,
        fps,
    }
}

/// A started fake screen capturer and the receiving end of its sink.
fn started(
    source: SourceChoice,
    target: CaptureTarget,
) -> (
    FakeScreenCapturer,
    FakeCaptureControl,
    Receiver<CaptureOutput>,
) {
    let control = FakeCaptureControl::new();
    let mut capturer = FakeScreenCapturer::new(control.clone());
    let (tx, rx) = channel();
    capturer
        .start(
            &source,
            target,
            Box::new(move |out| {
                let _ = tx.send(out);
            }),
        )
        .expect("the fake starts");
    (capturer, control, rx)
}

fn first_source_id(control: &FakeCaptureControl) -> String {
    control.sources()[0].id.clone()
}

/// Drains `rx` for `window`, returning everything that arrived.
fn collect(rx: &Receiver<CaptureOutput>, window: Duration) -> Vec<CaptureOutput> {
    let deadline = Instant::now() + window;
    let mut out = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return out;
        }
        match rx.recv_timeout(left) {
            Ok(o) => out.push(o),
            Err(RecvTimeoutError::Timeout) => return out,
            Err(RecvTimeoutError::Disconnected) => return out,
        }
    }
}

fn frames(outputs: &[CaptureOutput]) -> usize {
    outputs
        .iter()
        .filter(|o| matches!(o, CaptureOutput::Frame(_)))
        .count()
}

#[test]
fn fake_lists_screens_and_windows_with_optional_thumbnails() {
    let control = FakeCaptureControl::new();
    let mut capturer = FakeScreenCapturer::new(control.clone());
    assert!(capturer.capabilities().in_app_picker);

    let bare = capturer.list_sources(false).unwrap();
    assert!(bare.iter().any(|s| s.kind == SourceKind::Screen));
    assert!(
        bare.iter()
            .any(|s| s.kind == SourceKind::Window && s.pid.is_some())
    );
    assert!(bare.iter().all(|s| s.thumbnail.is_none()));

    let with = capturer.list_sources(true).unwrap();
    assert_eq!(with.len(), bare.len());
    for source in &with {
        let thumb = source.thumbnail.as_ref().expect("a thumbnail");
        assert_eq!((thumb.width, thumb.height), (480, 270));
    }
}

#[test]
fn fake_delivers_frames_at_target_rate_and_size() {
    let control = FakeCaptureControl::new();
    let id = first_source_id(&control);
    drop(control);
    let (mut capturer, control, rx) =
        started(SourceChoice::Source(id.clone()), target(640, 360, 30));
    assert_eq!(control.current_source(), Some(SourceChoice::Source(id)));
    assert!(control.is_running());

    // `Started` comes first, with the size of the frames that follow. (The waits for what is
    // expected only bound a hang: generous for a loaded or parallel CI runner.)
    match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
        CaptureOutput::Started { width, height } => assert_eq!((width, height), (640, 360)),
        other => panic!("expected Started, got {other:?}"),
    }

    let outputs = collect(&rx, Duration::from_secs(1));
    let n = frames(&outputs);
    assert!((25..=35).contains(&n), "{n} frames in 1 s at 30 fps");

    let mut last = None;
    for out in &outputs {
        let CaptureOutput::Frame(frame) = out else {
            panic!("only frames after Started, got {out:?}");
        };
        assert_eq!((frame.width, frame.height), (640, 360));
        frame.validate().unwrap();
        let counter = read_counter(frame).expect("a test pattern frame");
        if let Some(prev) = last {
            assert!(counter > prev, "frame counters increase");
        }
        last = Some(counter);
    }

    // `update` changes size and rate on the fly.
    capturer.update(target(320, 180, 10));
    assert_eq!(control.target(), Some(target(320, 180, 10)));
    let _ = collect(&rx, Duration::from_millis(150));
    let outputs = collect(&rx, Duration::from_secs(1));
    let n = frames(&outputs);
    assert!((7..=13).contains(&n), "{n} frames in 1 s at 10 fps");
    for out in &outputs {
        if let CaptureOutput::Frame(frame) = out {
            assert_eq!((frame.width, frame.height), (320, 180));
        }
    }
    capturer.stop();
}

#[test]
fn fake_switch_changes_source_without_ended() {
    let control = FakeCaptureControl::new();
    let sources = control.sources();
    let (a, b) = (sources[0].id.clone(), sources[1].id.clone());
    drop(control);
    let (mut capturer, control, rx) = started(SourceChoice::Source(a), target(320, 180, 30));
    let _ = collect(&rx, Duration::from_millis(200));

    capturer.switch(&SourceChoice::Source(b.clone()));
    assert_eq!(control.current_source(), Some(SourceChoice::Source(b)));
    let outputs = collect(&rx, Duration::from_millis(300));
    assert!(frames(&outputs) > 0, "frames keep coming after a switch");
    assert!(
        outputs
            .iter()
            .all(|o| !matches!(o, CaptureOutput::Ended(_) | CaptureOutput::Error(_))),
        "a switch neither ends nor fails the session: {outputs:?}"
    );
    capturer.stop();
}

#[test]
fn start_with_unknown_source_is_an_error() {
    let control = FakeCaptureControl::new();
    let mut capturer = FakeScreenCapturer::new(control.clone());
    let err = capturer
        .start(
            &SourceChoice::Source("nope".into()),
            target(320, 180, 30),
            Box::new(|_| {}),
        )
        .unwrap_err();
    assert!(
        matches!(err, CaptureError::SourceNotFound(ref id) if id == "nope"),
        "{err:?}"
    );
    assert!(!control.is_running());
}

#[test]
fn scripted_end_is_reported_once() {
    let (mut capturer, control, rx) = started(SourceChoice::SystemPicker, target(320, 180, 30));
    let _ = collect(&rx, Duration::from_millis(100));
    control.end(EndReason::SourceClosed);
    control.end(EndReason::SessionEnded);
    let outputs = collect(&rx, Duration::from_millis(300));
    let ends: Vec<_> = outputs
        .iter()
        .filter_map(|o| match o {
            CaptureOutput::Ended(reason) => Some(*reason),
            _ => None,
        })
        .collect();
    assert_eq!(ends, vec![EndReason::SourceClosed]);
    let after = outputs
        .iter()
        .position(|o| matches!(o, CaptureOutput::Ended(_)))
        .unwrap();
    assert_eq!(after, outputs.len() - 1, "nothing after Ended: {outputs:?}");
    assert!(!control.is_running());

    // Stopping an ended session reports nothing more.
    capturer.stop();
    assert!(collect(&rx, Duration::from_millis(100)).is_empty());
}

#[test]
fn stall_and_resume_after_3s_without_frames() {
    assert_eq!(STALL_AFTER, Duration::from_secs(3));
    let (mut capturer, control, rx) = started(SourceChoice::SystemPicker, target(160, 90, 30));
    let _ = collect(&rx, Duration::from_millis(200));

    let paused = Instant::now();
    control.stall();
    let stalled = loop {
        match rx
            .recv_timeout(Duration::from_secs(30))
            .expect("Stalled within 30 s")
        {
            CaptureOutput::Frame(_) => {}
            CaptureOutput::Stalled => break paused.elapsed(),
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(
        stalled >= Duration::from_millis(2900) && stalled < Duration::from_millis(4000),
        "Stalled after {stalled:?}"
    );
    // Reported once while the source stays silent.
    assert!(collect(&rx, Duration::from_millis(300)).is_empty());

    control.resume();
    match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
        CaptureOutput::Resumed => {}
        other => panic!("expected Resumed before the next frame, got {other:?}"),
    }
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(30)).unwrap(),
        CaptureOutput::Frame(_)
    ));
    capturer.stop();
}

#[test]
fn stop_is_idempotent() {
    let control = FakeCaptureControl::new();
    let mut capturer = FakeScreenCapturer::new(control.clone());
    capturer.stop(); // before any start

    let (tx, rx) = channel();
    capturer
        .start(
            &SourceChoice::SystemPicker,
            target(160, 90, 60),
            Box::new(move |out| {
                let _ = tx.send(out);
            }),
        )
        .unwrap();
    let _ = collect(&rx, Duration::from_millis(100));
    capturer.stop();
    capturer.stop();
    assert!(!control.is_running());
    assert_eq!(control.current_source(), None);
    // The sink was dropped before `stop` returned: once what it sent before is drained, the
    // channel is closed rather than merely quiet.
    while rx.try_recv().is_ok() {}
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(200)).unwrap_err(),
        RecvTimeoutError::Disconnected
    );

    // A stopped capturer starts again.
    capturer
        .start(
            &SourceChoice::SystemPicker,
            target(160, 90, 30),
            Box::new(|_| {}),
        )
        .unwrap();
    assert!(control.is_running());
    drop(capturer);
    assert!(!control.is_running(), "dropping the capturer stops it");
}

#[test]
fn fake_audio_delivers_10ms_stereo_frames() {
    assert_eq!(SAMPLE_RATE, 48_000);
    assert_eq!(FRAME_SAMPLES, 480);

    let control = FakeCaptureControl::new();
    let mut audio = FakeAudioCapturer::new(control.clone());
    let (tx, rx) = channel::<StreamAudioFrame>();
    let rule = AudioRule::default();
    audio
        .start(
            &rule,
            4242,
            Box::new(move |frame| {
                let _ = tx.send(frame);
            }),
        )
        .unwrap();
    assert_eq!(control.audio_rule(), Some(rule.clone()));
    assert_eq!(control.excluded_pid(), Some(4242));

    let start = Instant::now();
    let mut got = Vec::new();
    while start.elapsed() < Duration::from_millis(500) {
        if let Ok(frame) = rx.recv_timeout(Duration::from_millis(100)) {
            got.push(frame);
        }
    }
    assert!(
        (40..=60).contains(&got.len()),
        "{} frames in 500 ms",
        got.len()
    );
    for frame in &got {
        assert_eq!(frame.channels, 2);
        assert_eq!(frame.samples.len(), 2 * FRAME_SAMPLES);
    }

    // A 440 Hz tone, the same on both channels: count the rising zero crossings of the left
    // channel over what arrived.
    let left: Vec<i16> = got
        .iter()
        .flat_map(|f| f.samples.chunks(2).map(|c| c[0]))
        .collect();
    for f in &got {
        for c in f.samples.chunks(2) {
            assert_eq!(c[0], c[1]);
        }
    }
    let crossings = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f64;
    let seconds = left.len() as f64 / 48_000.0;
    let hz = crossings / seconds;
    assert!((430.0..=450.0).contains(&hz), "{hz} Hz");
    let peak = left.iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!(peak > 1000, "audible, peak {peak}");

    let mut quieter = rule.clone();
    quieter.ignore_virtual = true;
    audio.set_rule(&quieter).unwrap();
    assert_eq!(control.audio_rule(), Some(quieter));

    audio.stop();
    audio.stop();
    let _ = collect_audio(&rx);
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
}

fn collect_audio(rx: &Receiver<StreamAudioFrame>) -> usize {
    let mut n = 0;
    while rx.try_recv().is_ok() {
        n += 1;
    }
    n
}

#[test]
fn audio_rule_defaults_match_the_original() {
    let rule = AudioRule::default();
    assert_eq!(rule.mode, flaxative_capture::AudioMode::System);
    assert!(rule.only_speakers);
    assert!(rule.only_default_speakers);
    assert!(rule.ignore_devices);
    assert!(rule.ignore_input_media);
    assert!(!rule.ignore_virtual);
}

#[test]
fn unsupported_backends_return_errors() {
    // `default_backends()` returns the real backends on a desktop (Screen share 4, 14, 15),
    // whose `start` would open the portal or capture audio; it must build without panicking,
    // and the stubs themselves are tested here.
    let _ = default_backends();
    let mut screen: Box<dyn ScreenCapturer> =
        Box::new(Unsupported::new("no screen capture backend in this build"));
    let mut audio: Box<dyn StreamAudioCapturer> =
        Box::new(Unsupported::new("no stream audio backend in this build"));
    let caps = screen.capabilities();
    assert!(!caps.in_app_picker && !caps.window_audio);
    assert!(matches!(
        screen.list_sources(true),
        Err(CaptureError::Unsupported(_))
    ));
    assert!(matches!(
        screen.start(
            &SourceChoice::SystemPicker,
            target(1280, 720, 30),
            Box::new(|_| {})
        ),
        Err(CaptureError::Unsupported(_))
    ));
    // The rest are no-ops, never panics.
    screen.switch(&SourceChoice::SystemPicker);
    screen.update(target(640, 360, 15));
    screen.stop();

    assert!(matches!(
        audio.start(&AudioRule::default(), std::process::id(), Box::new(|_| {})),
        Err(CaptureError::Unsupported(_))
    ));
    assert!(matches!(
        audio.set_rule(&AudioRule::default()),
        Err(CaptureError::Unsupported(_))
    ));
    audio.stop();
}

fn props(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn audio_rule_default_has_no_exclude() {
    assert!(AudioRule::default().exclude.is_empty());
}

#[test]
fn default_list_targets_is_unsupported() {
    let mut audio: Box<dyn StreamAudioCapturer> =
        Box::new(Unsupported::new("no stream audio backend in this build"));
    assert!(matches!(
        audio.list_targets(),
        Err(CaptureError::Unsupported(_))
    ));
}

#[test]
fn fake_lists_its_targets_and_records_props_rules() {
    let control = FakeCaptureControl::new();
    let mut audio = FakeAudioCapturer::new(control.clone());

    // The default inventory: two playback streams and the speakers.
    let targets = audio.list_targets().unwrap();
    let field = |t: &AudioTarget, key: &str| t.props.get(key).cloned().unwrap_or_default();
    let summary: Vec<(String, String, String)> = targets
        .iter()
        .map(|t| {
            (
                field(t, "media.class"),
                field(t, "application.name") + &field(t, "node.description"),
                field(t, "application.process.id"),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                "Stream/Output/Audio".to_owned(),
                "Firefox".to_owned(),
                "4242".to_owned()
            ),
            (
                "Stream/Output/Audio".to_owned(),
                "mpv".to_owned(),
                "4343".to_owned()
            ),
            (
                "Audio/Sink".to_owned(),
                "Speakers".to_owned(),
                String::new()
            ),
        ]
    );
    for target in &targets {
        for key in target.props.keys() {
            assert!(
                flaxative_capture::AUDIO_TARGET_FIELDS.contains(&key.as_str()),
                "{key}"
            );
        }
    }

    // Scripted inventory.
    let one = vec![AudioTarget {
        props: props(&[
            ("media.class", "Stream/Output/Audio"),
            ("application.name", "Game"),
        ]),
    }];
    control.set_audio_targets(one.clone());
    assert_eq!(audio.list_targets().unwrap(), one);
    control.set_audio_targets(Vec::new());
    assert!(audio.list_targets().unwrap().is_empty());

    // A property rule and an exclude list reach the backend as given.
    let rule = AudioRule {
        mode: AudioMode::Applications(vec![AppMatch::Props(props(&[
            ("application.name", "Game"),
            ("fluxer.display.name", "Game"),
        ]))]),
        exclude: vec![props(&[("application.name", "mpv")])],
        ..AudioRule::default()
    };
    audio.start(&rule, 1, Box::new(|_| {})).unwrap();
    assert_eq!(control.audio_rule(), Some(rule.clone()));
    let mut system = AudioRule {
        exclude: vec![props(&[("application.name", "Firefox")])],
        ..AudioRule::default()
    };
    audio.set_rule(&system).unwrap();
    assert_eq!(control.audio_rule(), Some(system.clone()));
    system.exclude.clear();
    audio.set_rule(&system).unwrap();
    assert_eq!(control.audio_rule(), Some(system));
    audio.stop();
}
