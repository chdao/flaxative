//! The PipeWire stream audio backend (Screen share 14).
//!
//! `no_pipewire_daemon_is_an_error` runs everywhere (CI has no PipeWire daemon; here it
//! points the backend at a remote that does not exist). The others need a running PipeWire
//! with a session manager and `pw-play`, and run only with `FLUXER_CAPTURE_TESTS=1`:
//!
//! ```text
//! FLUXER_CAPTURE_TESTS=1 cargo test -p flaxative-capture --test pipewire_real -- --test-threads 1
//! ```
#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use flaxative_capture::pipewire_audio::{PipeWireAudioCapturer, READY_TIMEOUT};
use flaxative_capture::{
    AppMatch, AudioMode, AudioRule, CaptureError, FRAME_SAMPLES, SAMPLE_RATE, StreamAudioCapturer,
    StreamAudioFrame,
};

/// The test tone: unusual enough that other audio on the desktop does not look like it.
const TONE_HZ: f64 = 1234.0;

fn real_tests_enabled() -> bool {
    let enabled = std::env::var("FLUXER_CAPTURE_TESTS").is_ok_and(|v| v == "1");
    if enabled {
        // The backend's log, shown with `--nocapture` (`RUST_LOG` overrides the level).
        let _ = tracing_subscriber::fmt()
            .with_test_writer()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                    tracing_subscriber::EnvFilter::new("flaxative_capture=info")
                }),
            )
            .try_init();
    }
    enabled
}

/// The `node.name`s of this process's stream audio sinks and capture streams still in the
/// PipeWire graph (`pw-dump`).
fn own_nodes_left() -> Vec<String> {
    let out = Command::new("pw-dump")
        .output()
        .expect("pw-dump is installed");
    let prefix = format!("flaxative-stream-audio-{}-", std::process::id());
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|line| line.contains("\"node.name\"") && line.contains(&prefix))
        .map(|line| line.trim().to_owned())
        .collect()
}

#[test]
fn no_pipewire_daemon_is_an_error() {
    let result = PipeWireAudioCapturer::with_remote("flaxative-test-no-such-pipewire-remote");
    assert!(
        matches!(result, Err(CaptureError::Unsupported(_))),
        "{:?}",
        result.err()
    );
}

/// A 3 s stereo 16-bit WAV of the test tone at 48 kHz.
fn write_tone(dir: &Path) -> PathBuf {
    write_tone_named(dir, "tone.wav", 3000)
}

/// A stereo 16-bit WAV of the test tone at 48 kHz, `millis` long.
fn write_tone_named(dir: &Path, name: &str, millis: usize) -> PathBuf {
    let path = dir.join(name);
    let frames = SAMPLE_RATE as usize * millis / 1000;
    let mut data = Vec::with_capacity(frames * 4);
    for n in 0..frames {
        let s = (0.5
            * (2.0 * std::f64::consts::PI * TONE_HZ * n as f64 / f64::from(SAMPLE_RATE)).sin()
            * 32767.0) as i16;
        data.extend_from_slice(&s.to_le_bytes());
        data.extend_from_slice(&s.to_le_bytes());
    }
    let mut file = std::fs::File::create(&path).expect("create wav");
    let mut header = Vec::new();
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes()); // PCM
    header.extend_from_slice(&2u16.to_le_bytes()); // channels
    header.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    header.extend_from_slice(&(SAMPLE_RATE * 4).to_le_bytes());
    header.extend_from_slice(&4u16.to_le_bytes());
    header.extend_from_slice(&16u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&(data.len() as u32).to_le_bytes());
    file.write_all(&header).expect("write header");
    file.write_all(&data).expect("write data");
    path
}

fn play(path: &Path) -> Child {
    Command::new("pw-play")
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("pw-play is installed")
}

/// Kills the child on drop, so a failed assertion does not leave a tone playing.
struct Playing(Child);

impl Drop for Playing {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `pw-play` started through a shell that exits at once: the player is re-parented away
/// from this process, so it is "another process", outside our tree. Killed on drop.
struct Detached(u32);

impl Detached {
    fn play(path: &Path) -> Self {
        let out = Command::new("sh")
            .arg("-c")
            .arg("pw-play \"$1\" >/dev/null 2>&1 & echo $!")
            .arg("sh")
            .arg(path)
            .output()
            .expect("sh runs");
        let pid = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .expect("pw-play pid");
        Detached(pid)
    }
}

impl Drop for Detached {
    fn drop(&mut self) {
        // It may have ended by itself already.
        let _ = Command::new("kill")
            .arg(self.0.to_string())
            .stderr(Stdio::null())
            .status();
    }
}

enum Player {
    Child,
    Detached,
}

/// Amplitude (0..1) of `TONE_HZ` in the left channel (Goertzel). Other audio playing on the
/// desktop does not change it much, unlike a ratio to the total power.
fn tone_amplitude(frames: &[StreamAudioFrame]) -> f64 {
    let left: Vec<f64> = frames
        .iter()
        .flat_map(|f| f.samples.iter().step_by(2).map(|&s| f64::from(s) / 32768.0))
        .collect();
    if left.is_empty() {
        return 0.0;
    }
    let k = 2.0 * (2.0 * std::f64::consts::PI * TONE_HZ / f64::from(SAMPLE_RATE)).cos();
    let (mut s1, mut s2) = (0.0, 0.0);
    for &x in &left {
        let s0 = x + k * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let magnitude = (s1 * s1 + s2 * s2 - k * s1 * s2).max(0.0).sqrt();
    2.0 * magnitude / left.len() as f64
}

fn collect(rx: &Receiver<StreamAudioFrame>, window: Duration) -> Vec<StreamAudioFrame> {
    let deadline = Instant::now() + window;
    let mut out = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(frame) => out.push(frame),
            Err(_) => break,
        }
    }
    out
}

fn capture_while_playing(rule: &AudioRule, player: Player) -> Vec<StreamAudioFrame> {
    let dir = tempfile::tempdir().expect("tempdir");
    let wav = write_tone(dir.path());
    let mut capturer = PipeWireAudioCapturer::new().expect("PipeWire is running");
    let (tx, rx) = channel();
    capturer
        .start(
            rule,
            std::process::id(),
            Box::new(move |frame| {
                let _ = tx.send(frame);
            }),
        )
        .expect("capture starts");
    let _child;
    let _detached;
    match player {
        Player::Child => _child = Playing(play(&wav)),
        Player::Detached => _detached = Detached::play(&wav),
    }
    // Let the session manager link pw-play and the routing link it into the sink.
    std::thread::sleep(Duration::from_millis(700));
    let frames = collect(&rx, Duration::from_millis(1500));
    capturer.stop();
    frames
}

#[test]
fn system_capture_hears_a_test_tone_from_another_process() {
    if !real_tests_enabled() {
        return;
    }
    let frames = capture_while_playing(&AudioRule::default(), Player::Detached);
    assert!(frames.len() >= 100, "only {} frames in 1.5 s", frames.len());
    for frame in &frames {
        assert_eq!(frame.channels, 2);
        assert_eq!(frame.samples.len(), FRAME_SAMPLES * 2);
    }
    let amplitude = tone_amplitude(&frames);
    assert!(amplitude > 0.1, "tone not captured: amplitude {amplitude}");
}

/// #751: a playback stream that ends while the share runs (a notification, a paused video)
/// takes its links with it. The session must carry on and hear the next stream, not treat
/// the daemon's complaint about the gone link as a dead connection and stop for good.
#[test]
fn system_capture_survives_a_stream_that_ends() {
    if !real_tests_enabled() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let short = write_tone_named(dir.path(), "short.wav", 600);
    let long = write_tone(dir.path());
    let mut capturer = PipeWireAudioCapturer::new().expect("PipeWire is running");
    let (tx, rx) = channel();
    capturer
        .start(
            &AudioRule::default(),
            std::process::id(),
            Box::new(move |frame| {
                let _ = tx.send(frame);
            }),
        )
        .expect("capture starts");
    {
        let _first = Detached::play(&short);
        // The first stream plays, ends and is removed from the graph with its links.
        std::thread::sleep(Duration::from_millis(2500));
    }
    let first = collect(&rx, Duration::from_millis(10));
    assert!(
        tone_amplitude(&first) > 0.05,
        "first tone not captured: amplitude {}",
        tone_amplitude(&first)
    );
    let _second = Detached::play(&long);
    std::thread::sleep(Duration::from_millis(700));
    let _ = collect(&rx, Duration::from_millis(10));
    let frames = collect(&rx, Duration::from_millis(1500));
    capturer.stop();
    assert!(
        frames.len() >= 100,
        "the session stopped after the first stream ended: only {} frames in 1.5 s",
        frames.len()
    );
    let amplitude = tone_amplitude(&frames);
    assert!(
        amplitude > 0.1,
        "second tone not captured: amplitude {amplitude}"
    );
    // Stopping leaves nothing of ours in the graph (the links go with the sink).
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        own_nodes_left(),
        Vec::<String>::new(),
        "own sink left behind"
    );
}

#[test]
fn own_playback_not_captured() {
    if !real_tests_enabled() {
        return;
    }
    // Ask for exactly pw-play's stream; when pw-play is our child it is part of our own
    // tree, and the exclusion wins.
    let rule = AudioRule {
        mode: AudioMode::Applications(vec![AppMatch::Name("pw-play".into())]),
        ..AudioRule::default()
    };
    let frames = capture_while_playing(&rule, Player::Child);
    let amplitude = tone_amplitude(&frames);
    assert!(
        amplitude < 0.01,
        "own playback captured: amplitude {amplitude}"
    );

    // Control: the same rule hears pw-play outside our tree.
    let frames = capture_while_playing(&rule, Player::Detached);
    let amplitude = tone_amplitude(&frames);
    assert!(
        amplitude > 0.1,
        "control: tone not captured: amplitude {amplitude}"
    );
}

#[test]
fn list_applications_shows_a_playing_stream_but_not_ourselves() {
    if !real_tests_enabled() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let wav = write_tone(dir.path());
    let capturer = PipeWireAudioCapturer::new().expect("PipeWire is running");
    let own = Playing(play(&wav));
    let other = Detached::play(&wav);
    std::thread::sleep(Duration::from_millis(500));
    let apps = capturer.list_applications();
    assert!(
        apps.iter()
            .any(|a| a.pid == Some(other.0) && a.name == "pw-play"),
        "other pw-play not listed: {apps:?}"
    );
    // Our child is part of our tree and hidden.
    assert!(
        !apps.iter().any(|a| a.pid == Some(own.0.id())),
        "own child listed: {apps:?}"
    );
    // The same listing through the trait (#225.1).
    let mut capturer: Box<dyn StreamAudioCapturer> = Box::new(capturer);
    let listed = capturer.list_applications().expect("listed");
    assert!(listed.iter().any(|a| a.pid == Some(other.0)), "{listed:?}");
}

/// #225.4: the private sink removed from under a running session is reported once through
/// `on_lost`; a stop afterwards, or a stop of a session that was not lost, reports nothing.
#[test]
fn a_removed_sink_is_reported_as_lost() {
    if !real_tests_enabled() {
        return;
    }
    let mut capturer = PipeWireAudioCapturer::new().expect("PipeWire is running");
    let (lost_tx, lost_rx) = channel();
    capturer.on_lost(std::sync::Arc::new(move |error| {
        let _ = lost_tx.send(error.to_string());
    }));
    // Stopped, not lost.
    capturer
        .start(&AudioRule::default(), std::process::id(), Box::new(|_| {}))
        .expect("started");
    capturer.stop();
    assert!(lost_rx.recv_timeout(Duration::from_millis(500)).is_err());

    capturer
        .start(&AudioRule::default(), std::process::id(), Box::new(|_| {}))
        .expect("started");
    let prefix = format!("flaxative-stream-audio-{}-", std::process::id());
    // The object id last named before the sink's `node.name` in `pw-dump`'s listing.
    let dump = Command::new("pw-dump")
        .output()
        .expect("pw-dump is installed");
    let dump = String::from_utf8_lossy(&dump.stdout);
    let mut last_id = None;
    let mut sink = None;
    for line in dump.lines() {
        let line = line.trim();
        if let Some(id) = line.strip_prefix("\"id\": ") {
            last_id = id.trim_end_matches(',').parse::<u32>().ok();
        } else if line.starts_with("\"node.name\"")
            && line.contains(&prefix)
            && !line.contains("-capture")
        {
            sink = last_id;
            break;
        }
    }
    let sink = sink.expect("the private sink");
    let destroyed = Command::new("pw-cli")
        .args(["destroy", &sink.to_string()])
        .status()
        .expect("pw-cli is installed");
    assert!(destroyed.success());
    let reason = lost_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the loss is reported");
    assert!(reason.contains("sink"), "{reason}");
    capturer.stop();
    assert!(
        lost_rx.recv_timeout(Duration::from_millis(500)).is_err(),
        "reported once"
    );
}

/// The threads of this process whose name starts with `prefix` (Linux truncates thread
/// names to 15 bytes).
fn threads_named(prefix: &str) -> usize {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return 0;
    };
    tasks
        .filter_map(Result::ok)
        .filter_map(|task| std::fs::read_to_string(task.path().join("comm")).ok())
        .filter(|comm| comm.trim().starts_with(prefix))
        .count()
}

#[test]
fn list_targets_sees_a_playing_tone_and_not_itself() {
    if !real_tests_enabled() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let wav = write_tone(dir.path());
    let mut capturer = PipeWireAudioCapturer::new().expect("PipeWire is running");
    // A running session: its private sink and capture stream are ours.
    let (tx, _rx) = channel();
    capturer
        .start(
            &AudioRule::default(),
            std::process::id(),
            Box::new(move |frame| {
                let _ = tx.send(frame);
            }),
        )
        .expect("capture starts");
    let own = Playing(play(&wav));
    let other = Detached::play(&wav);
    std::thread::sleep(Duration::from_millis(500));
    let targets = capturer.list_targets().expect("PipeWire lists targets");
    capturer.stop();
    let pid_of = |t: &flaxative_capture::AudioTarget| {
        t.props
            .get("application.process.id")
            .or_else(|| t.props.get("pipewire.sec.pid"))
            .and_then(|p| p.parse::<u32>().ok())
    };
    assert!(
        targets.iter().any(|t| pid_of(t) == Some(other.0)
            && t.props.get("media.class").map(String::as_str) == Some("Stream/Output/Audio")),
        "other pw-play not listed: {targets:?}"
    );
    assert!(
        !targets.iter().any(|t| pid_of(t) == Some(own.0.id())),
        "own child listed: {targets:?}"
    );
    assert!(
        !targets.iter().any(|t| t
            .props
            .get("node.name")
            .is_some_and(|n| n.starts_with("flaxative-stream-audio-")
                || n.starts_with("fluxer-native-stream-audio-"))),
        "own sink or capture stream listed: {targets:?}"
    );
    // A sink to play to is there too.
    assert!(
        targets
            .iter()
            .any(|t| t.props.get("media.class").map(String::as_str) == Some("Audio/Sink")),
        "no sink listed: {targets:?}"
    );
    for target in &targets {
        for key in target.props.keys() {
            assert!(flaxative_capture::AUDIO_TARGET_FIELDS.contains(&key.as_str()));
        }
    }
}

#[test]
fn list_targets_thread_ends_within_timeout() {
    if !real_tests_enabled() {
        return;
    }
    let mut capturer = PipeWireAudioCapturer::new().expect("PipeWire is running");
    let before = threads_named("fluxer-pipewire");
    let started = Instant::now();
    let _ = capturer.list_targets();
    let _ = capturer.list_applications();
    assert!(
        started.elapsed() <= 2 * READY_TIMEOUT + Duration::from_millis(500),
        "listing took {:?}",
        started.elapsed()
    );
    // The listing threads end by themselves (a loop timer quits their main loop at the
    // latest after READY_TIMEOUT).
    let deadline = Instant::now() + READY_TIMEOUT + Duration::from_secs(1);
    while threads_named("fluxer-pipewire") > before && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        threads_named("fluxer-pipewire"),
        before,
        "a listing thread is left"
    );
}
