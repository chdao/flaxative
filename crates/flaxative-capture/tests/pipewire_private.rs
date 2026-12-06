//! Stream audio against a private PipeWire + pipewire-pulse + WirePlumber session (#1162):
//! a PulseAudio client (`pacat`) whose playback stream starts **after** the capture started,
//! then pauses (the stream is destroyed) and resumes (a new stream), routed by the process id
//! the window list gives for the shared window.
//!
//! The processes, started through a small shell wrapper:
//!
//! ```text
//! wrapper (W) ── parent (M): sleep; pacat A (child P, a later child); sleep; exec pacat B
//! ```
//!
//! W is detached from the test process (started through a shell that exits at once): the
//! client's own process tree is never captured. The second stream belongs to M itself (the player's main process, as a media player's
//! window does) and the first to a process that did not exist when the capture started.
//!
//! It runs only when opted in with `FLUXER_PRIVATE_PIPEWIRE_TESTS=1` **and** inside
//! `tools/pipewire-private-session.sh` (which sets `FLUXER_PRIVATE_PIPEWIRE` to its private
//! runtime directory); opted in anywhere else it refuses before any connection.
//!
//! ```text
//! FLUXER_PRIVATE_PIPEWIRE_TESTS=1 tools/pipewire-private-session.sh -- \
//!     cargo test -p flaxative-capture --test pipewire_private -- --test-threads=1 --nocapture
//! ```
#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use flaxative_capture::pipewire_audio::PipeWireAudioCapturer;
use flaxative_capture::{AppMatch, AudioMode, AudioRule, SAMPLE_RATE, StreamAudioCapturer};

const TONE_HZ: f64 = 1234.0;
/// When the first stream starts, after the capture started.
const START_DELAY: Duration = Duration::from_millis(1500);
/// How long each stream plays.
const PLAY: Duration = Duration::from_millis(2500);
/// The pause between the two streams (no stream at all).
const PAUSE: Duration = Duration::from_millis(1500);

/// Whether to run; panics when opted in outside the private session.
fn enabled() -> bool {
    if std::env::var("FLUXER_PRIVATE_PIPEWIRE_TESTS").as_deref() != Ok("1") {
        return false;
    }
    let private = std::env::var("FLUXER_PRIVATE_PIPEWIRE").unwrap_or_default();
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let pw_runtime = std::env::var("PIPEWIRE_RUNTIME_DIR").unwrap_or_default();
    let pulse = std::env::var("PULSE_SERVER").unwrap_or_default();
    assert!(
        !private.is_empty()
            && !private.starts_with("/run/user/")
            && runtime == private
            && pw_runtime == private
            && pulse == format!("unix:{private}/pulse/native")
            && std::env::var_os("PIPEWIRE_REMOTE").is_none(),
        "refused: run inside tools/pipewire-private-session.sh"
    );
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("flaxative_capture=debug")),
        )
        .try_init();
    true
}

/// Raw 48 kHz stereo s16le of the test tone, `millis` long (what `pacat` plays).
fn write_tone(dir: &Path, name: &str, millis: u128) -> PathBuf {
    let path = dir.join(name);
    let frames = SAMPLE_RATE as usize * millis as usize / 1000;
    let mut data = Vec::with_capacity(frames * 4);
    for n in 0..frames {
        let s = (0.5
            * (2.0 * std::f64::consts::PI * TONE_HZ * n as f64 / f64::from(SAMPLE_RATE)).sin()
            * 32767.0) as i16;
        data.extend_from_slice(&s.to_le_bytes());
        data.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::File::create(&path)
        .and_then(|mut f| f.write_all(&data))
        .expect("write tone");
    path
}

/// The wrapper of the module docs, normally detached from this process (started through a
/// shell that exits at once, so it is re-parented away: our own tree is never captured); its
/// pid and the parent's are written to files.
struct Player {
    dir: tempfile::TempDir,
    /// The wrapper when it is our own child.
    child: Option<Child>,
}

/// How the player plays.
#[derive(Clone, Copy, Debug)]
enum Client {
    /// A PulseAudio client through `pipewire-pulse` (`pacat`): the issue's case.
    Pulse,
    /// A native PipeWire client (`pw-cat`).
    Native,
    /// An ALSA application through PipeWire's ALSA plug-in (`aplay -D pipewire`; never a
    /// hardware device).
    Alsa,
}

impl Client {
    fn command(self) -> &'static str {
        match self {
            Client::Pulse => {
                "pacat --format=s16le --rate=48000 --channels=2 --client-name=TestPlayer"
            }
            Client::Native => "pw-cat -p --raw --format s16 --rate 48000 --channels 2",
            Client::Alsa => "aplay -q -D pipewire -t raw -f S16_LE -r 48000 -c 2",
        }
    }
}

impl Player {
    /// Starts the wrapper detached from this process, or (`detached == false`) as a
    /// descendant of it.
    fn start(client: Client, detached: bool) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        write_tone(dir.path(), "a.raw", PLAY.as_millis());
        write_tone(dir.path(), "b.raw", PLAY.as_millis());
        let pacat = client.command();
        let parent = format!(
            "echo $$ > \"$1/parent.pid\"\nsleep {start}\n{pacat} \"$1/a.raw\"\nsleep {pause}\n\
             exec {pacat} \"$1/b.raw\"\n",
            start = START_DELAY.as_secs_f32(),
            pause = PAUSE.as_secs_f32(),
        );
        // `& wait` keeps the wrapper a process of its own (no exec of its last command).
        let wrapper = "echo $$ > \"$1/wrapper.pid\"\nsh \"$1/parent.sh\" \"$1\" &\nwait\n";
        std::fs::write(dir.path().join("parent.sh"), parent).expect("write parent.sh");
        std::fs::write(dir.path().join("wrapper.sh"), wrapper).expect("write wrapper.sh");
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(if detached {
                "sh \"$1/wrapper.sh\" \"$1\" >/dev/null 2>&1 &"
            } else {
                "exec sh \"$1/wrapper.sh\" \"$1\" >/dev/null 2>&1"
            })
            .arg("sh")
            .arg(dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = if detached {
            assert!(command.status().expect("sh runs").success());
            None
        } else {
            Some(command.spawn().expect("sh runs"))
        };
        let player = Player { dir, child };
        let deadline = Instant::now() + Duration::from_secs(2);
        while (player.pid("parent").is_none() || player.pid("wrapper").is_none())
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(player.pid("parent").is_some(), "the parent did not start");
        assert!(player.pid("wrapper").is_some(), "the wrapper did not start");
        player
    }

    fn pid(&self, which: &str) -> Option<u32> {
        std::fs::read_to_string(self.dir.path().join(format!("{which}.pid")))
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // The parent first (it may be `pacat` by now), then the wrapper; a child `pacat` of
        // the first phase has ended by itself or ends with its pipe.
        for which in ["parent", "wrapper"] {
            if let Some(pid) = self.pid(which) {
                let _ = Command::new("kill")
                    .arg(pid.to_string())
                    .stderr(Stdio::null())
                    .status();
            }
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Amplitude (0..1) of `TONE_HZ` in the left channel of interleaved stereo (Goertzel).
fn tone_amplitude(left_right: &[i16]) -> f64 {
    let left: Vec<f64> = left_right
        .iter()
        .step_by(2)
        .map(|&s| f64::from(s) / 32768.0)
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
    2.0 * (s1 * s1 + s2 * s2 - k * s1 * s2).max(0.0).sqrt() / left.len() as f64
}

/// Which process the "window" is.
#[derive(Clone, Copy, Debug)]
enum Window {
    Wrapper,
    Parent,
    /// An application rule naming nobody of the player's: the system rule's control case.
    System,
}

/// Starts the capture, then the player; returns the tone's amplitude while the first
/// stream plays, during the pause, and while the second plays.
fn run(window: Window, client: Client, detached: bool) -> (f64, f64, f64) {
    let mut capturer = PipeWireAudioCapturer::new().expect("the private PipeWire is running");
    // The player first (its pids name the window), silent until START_DELAY.
    let player = Player::start(client, detached);
    let started = Instant::now();
    let rule = match window {
        Window::Wrapper => AudioRule {
            mode: AudioMode::Applications(vec![AppMatch::Pid(
                player.pid("wrapper").expect("wrapper pid"),
            )]),
            ..AudioRule::default()
        },
        Window::Parent => AudioRule {
            mode: AudioMode::Applications(vec![AppMatch::Pid(
                player.pid("parent").expect("parent pid"),
            )]),
            ..AudioRule::default()
        },
        Window::System => AudioRule::default(),
    };
    let (tx, rx) = channel();
    capturer
        .start(
            &rule,
            std::process::id(),
            Box::new(move |frame| {
                let _ = tx.send((Instant::now(), frame));
            }),
        )
        .expect("capture starts");
    let end = START_DELAY + PLAY + PAUSE + PLAY + Duration::from_millis(500);
    let mut frames = Vec::new();
    while started.elapsed() < end {
        if let Ok(frame) = rx.recv_timeout(Duration::from_millis(100)) {
            frames.push(frame);
        }
    }
    capturer.stop();
    drop(player);
    // Windows well inside each phase (the session manager and our links take a moment).
    let window_amp = |from: Duration, to: Duration| {
        let samples: Vec<i16> = frames
            .iter()
            .filter(|(at, _)| {
                let t = at.duration_since(started);
                t >= from && t < to
            })
            .flat_map(|(_, f)| f.samples.iter().copied())
            .collect();
        tone_amplitude(&samples)
    };
    let ms = Duration::from_millis;
    let a_start = START_DELAY;
    let pause_start = a_start + PLAY;
    let b_start = pause_start + PAUSE;
    let amps = (
        window_amp(a_start + ms(800), pause_start - ms(200)),
        window_amp(pause_start + ms(500), b_start - ms(200)),
        window_amp(b_start + ms(800), b_start + PLAY - ms(200)),
    );
    eprintln!(
        "{window:?} {client:?} detached={detached}: amplitudes (first stream, pause, second stream) = {amps:?}"
    );
    amps
}

fn assert_heard(window: Window, client: Client) {
    let (first, pause, second) = run(window, client, true);
    assert!(
        first > 0.1,
        "{window:?} {client:?}: the stream that started after the capture was not captured: {first}"
    );
    assert!(
        pause < 0.05,
        "{window:?} {client:?}: tone during the pause: {pause}"
    );
    assert!(
        second > 0.1,
        "{window:?} {client:?}: the stream re-created after the pause was not captured: {second}"
    );
}

/// #1162 question 3: the system rule links streams that start after the capture.
#[test]
fn system_rule_hears_a_late_pulse_stream_and_its_successor() {
    if !enabled() {
        return;
    }
    assert_heard(Window::System, Client::Pulse);
}

/// #1162: the shared window is the player's main process (KWin gives the pid of the process
/// that owns the Wayland connection); its pulse stream starts after the capture, from a
/// child first and from itself after the pause.
#[test]
fn window_pid_of_the_player_hears_its_late_pulse_streams() {
    if !enabled() {
        return;
    }
    assert_heard(Window::Parent, Client::Pulse);
}

/// #1162: the shared window belongs to a launcher whose player processes start later.
#[test]
fn window_pid_of_a_launcher_hears_its_later_children() {
    if !enabled() {
        return;
    }
    assert_heard(Window::Wrapper, Client::Pulse);
}

/// The same for a native PipeWire client and an ALSA one.
#[test]
fn window_pid_hears_native_and_alsa_clients() {
    if !enabled() {
        return;
    }
    assert_heard(Window::Parent, Client::Native);
    assert_heard(Window::Wrapper, Client::Alsa);
}

/// A PulseAudio stream of the client's own process tree is never captured (its process id
/// is known only from the full properties: before #1162 it was not excluded).
#[test]
fn own_pulse_playback_is_not_captured() {
    if !enabled() {
        return;
    }
    let (first, _, second) = run(Window::System, Client::Pulse, false);
    assert!(
        first < 0.01 && second < 0.01,
        "own playback captured: {first} {second}"
    );
}

/// The listing for "Audio sources" names a PulseAudio client by its own process, as the
/// routing does (not by the `pipewire-pulse` daemon's).
#[test]
fn listing_names_a_pulse_client_by_its_own_process() {
    if !enabled() {
        return;
    }
    let capturer = PipeWireAudioCapturer::new().expect("the private PipeWire is running");
    let player = Player::start(Client::Pulse, true);
    std::thread::sleep(START_DELAY + Duration::from_millis(700));
    let apps = capturer.list_applications();
    let parent = player.pid("parent").expect("parent pid");
    let app = apps
        .iter()
        .find(|a| a.name == "TestPlayer")
        .unwrap_or_else(|| panic!("not listed: {apps:?}"));
    let pid = app.pid.expect("a process id");
    // The first stream is a child of the parent.
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("the player runs");
    let ppid: u32 = stat[stat.rfind(')').expect("stat") + 1..]
        .split_ascii_whitespace()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .expect("ppid");
    assert_eq!(ppid, parent, "listed with another process: {app:?}");
}

/// A Flatpak sandbox as PipeWire sees one (#1270): `bwrap` with a new pid namespace and a
/// `/.flatpak-info` naming `org.example.FakePlayer`, playing the tone with `pacat` after
/// `START_DELAY`. Started detached; its `bwrap` is killed on drop.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        write_tone(dir.path(), "a.raw", (PLAY * 2).as_millis());
        std::fs::write(
            dir.path().join("info"),
            "[Application]\nname=org.example.FakePlayer\n\n[Instance]\ninstance-id=1\n",
        )
        .expect("write the flatpak info");
        let runtime = std::env::var("XDG_RUNTIME_DIR").expect("the private runtime dir");
        let script = format!(
            "bwrap --unshare-pid --die-with-parent --ro-bind /usr /usr --symlink usr/lib /lib \
             --symlink usr/lib64 /lib64 --symlink usr/bin /bin --symlink usr/bin /sbin \
             --ro-bind /etc /etc --bind \"{runtime}\" \"{runtime}\" --bind \"$1\" \"$1\" \
             --proc /proc --dev /dev --ro-bind \"$1/info\" /.flatpak-info \
             sh -c 'sleep {start}; exec {pacat} \"$0/a.raw\"' \"$1\" >/dev/null 2>&1 &\n\
             echo $! > \"$1/bwrap.pid\"\n",
            start = START_DELAY.as_secs_f32(),
            pacat = Client::Pulse.command(),
        );
        assert!(
            Command::new("sh")
                .arg("-c")
                .arg(script)
                .arg("sh")
                .arg(dir.path())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("sh runs")
                .success()
        );
        Sandbox { dir }
    }

    fn bwrap(&self) -> Option<u32> {
        std::fs::read_to_string(self.dir.path().join("bwrap.pid"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// The host pid of a process inside the sandbox: the window's owner, as KWin names it.
    fn window_pid(&self) -> u32 {
        let bwrap = self.bwrap().expect("bwrap pid");
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let inside = std::fs::read_dir("/proc")
                .expect("/proc")
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
                .find(|pid| {
                    std::fs::read_to_string(format!("/proc/{pid}/stat"))
                        .ok()
                        .and_then(|stat| {
                            stat[stat.rfind(')')? + 1..]
                                .split_ascii_whitespace()
                                .nth(1)?
                                .parse::<u32>()
                                .ok()
                        })
                        == Some(bwrap)
                });
            if let Some(pid) = inside {
                return pid;
            }
            assert!(Instant::now() < deadline, "nothing runs in the sandbox");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Some(pid) = self.bwrap() {
            let _ = Command::new("kill")
                .arg(pid.to_string())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// #1270: the shared window belongs to a Flatpak app whose sound goes through
/// `pipewire-pulse`. Its stream carries the sandbox's pid and the daemon's, never the
/// window's host pid; it is found by the app id PipeWire gives it, which the window's
/// process shows in its `/.flatpak-info`.
#[test]
fn flatpak_window_hears_its_pulse_stream() {
    if !enabled() {
        return;
    }
    let mut capturer = PipeWireAudioCapturer::new().expect("the private PipeWire is running");
    let sandbox = Sandbox::start();
    let started = Instant::now();
    let window = sandbox.window_pid();
    assert_eq!(
        flaxative_capture::pipewire_audio::self_identity::flatpak_app_id(window).as_deref(),
        Some("org.example.FakePlayer")
    );
    let (tx, rx) = channel();
    capturer
        .start(
            &AudioRule {
                mode: AudioMode::Applications(vec![AppMatch::Pid(window)]),
                ..AudioRule::default()
            },
            std::process::id(),
            Box::new(move |frame| {
                let _ = tx.send((Instant::now(), frame));
            }),
        )
        .expect("capture starts");
    let from = START_DELAY + Duration::from_millis(800);
    let to = START_DELAY + PLAY;
    let mut samples = Vec::new();
    while started.elapsed() < to + Duration::from_millis(200) {
        if let Ok((at, frame)) = rx.recv_timeout(Duration::from_millis(100)) {
            let t = at.duration_since(started);
            if t >= from && t < to {
                samples.extend(frame.samples);
            }
        }
    }
    capturer.stop();
    drop(sandbox);
    let amplitude = tone_amplitude(&samples);
    eprintln!("flatpak pulse stream: amplitude {amplitude}");
    assert!(
        amplitude > 0.1,
        "the sandboxed stream was not captured: {amplitude}"
    );
}
