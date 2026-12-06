//! Stream audio end to end on a real desktop (#751): what an application plays is captured
//! by the PipeWire backend with the "Entire system audio" rule, fed to a screen share's
//! `screen_share_audio` track exactly as the capture runtime feeds it
//! (`VoiceHandle::push_screen_audio`), published on a local `livekit-server --dev`, and heard
//! by a second session as the tone that was played, also after another application's sound
//! ended during the share (what stopped the capture in #751).
//!
//! It needs both a desktop with PipeWire, a session manager and `pw-play`, and the local
//! media server, so it is `#[ignore]`d and does nothing unless both
//! `FLUXER_CAPTURE_TESTS=1` and `FLUXER_LIVEKIT_TESTS=1` (CI sets only the latter: it has no
//! PipeWire daemon). By hand:
//!
//! ```text
//! FLUXER_CAPTURE_TESTS=1 FLUXER_LIVEKIT_TESTS=1 cargo xtask livekit-server -- \
//!     cargo test -p flaxative --test stream_audio_livekit -- --ignored --nocapture
//! ```
//!
//! (`cargo xtask livekit-server` starts a server of the run's own and hands its URL and key
//! pair to the command; against a server already running, `FLUXER_LIVEKIT_URL`,
//! `FLUXER_LIVEKIT_KEY` and `FLUXER_LIVEKIT_SECRET` name it, else the dev server on port 7880.)
//!
//! The tone is played with `pw-play` to the default sink; to keep it off the speakers, put
//! a `pw-play` wrapper first in `PATH` that adds `--target <a null sink of your own>`.
#![cfg(target_os = "linux")]

#[path = "../../../crates/flaxative-voice/tests/support/livekit_server.rs"]
mod livekit_server;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use flaxative_capture::pipewire_audio::PipeWireAudioCapturer;
use flaxative_capture::{AudioRule, StreamAudioCapturer, StreamAudioFrame};
use flaxative_core::voice::{
    Degradation, EncodeParams, EncoderBackend, TrackSource, VideoCodec, VoiceCommand, VoiceEvent,
};
use flaxative_voice::{RemoteAudio, VoiceHandle, VoiceSession};
use livekit_api::access_token::VideoGrants;
use secrecy::SecretString;
use tokio::sync::mpsc;
use tokio::time::Instant;
use url::Url;

const SHARER: &str = "user_1001_quiet-otter";
const VIEWER: &str = "user_1002_brave-finch";

/// The played tone: unusual enough that other sound on the desktop does not look like it.
const TONE_HZ: f64 = 1234.0;
const RATE: u32 = 48_000;
const TIMEOUT: Duration = Duration::from_secs(30);

fn enabled() -> bool {
    let on = |name: &str| std::env::var(name).is_ok_and(|value| value == "1");
    let enabled = on("FLUXER_CAPTURE_TESTS") && on("FLUXER_LIVEKIT_TESTS");
    if enabled {
        let _ = tracing_subscriber::fmt()
            .with_test_writer()
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "flaxative_capture=info,flaxative_voice=info",
            ))
            .try_init();
    } else {
        eprintln!("skipped: needs FLUXER_CAPTURE_TESTS=1 and FLUXER_LIVEKIT_TESTS=1");
    }
    enabled
}

fn token(room: &str, identity: &str) -> SecretString {
    let jwt = livekit_server::access_token()
        .with_identity(identity)
        .with_name(identity)
        .with_grants(VideoGrants {
            room_join: true,
            room: room.to_owned(),
            ..VideoGrants::default()
        })
        .to_jwt()
        .expect("a token signed with the dev key");
    SecretString::from(jwt)
}

struct Peer {
    handle: Arc<VoiceHandle>,
    events: mpsc::Receiver<VoiceEvent>,
}

impl Peer {
    async fn join(room: &str, identity: &str) -> Self {
        let server = livekit_server::server();
        let (sender, events) = mpsc::channel(256);
        let handle = Arc::new(VoiceSession::livekit(sender));
        handle.send(VoiceCommand::Connect {
            url: Url::parse(&server).expect("the test server's URL"),
            token: token(room, identity),
            e2ee_key: None,
            max_bitrate: 64_000,
            stereo: false,
        });
        let mut peer = Self { handle, events };
        peer.wait_for(|event| *event == VoiceEvent::Connected).await;
        peer
    }

    async fn wait_for(&mut self, wanted: impl Fn(&VoiceEvent) -> bool) -> VoiceEvent {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let event = tokio::time::timeout_at(deadline, self.events.recv())
                .await
                .expect("the expected voice event came in time")
                .expect("the session runs");
            if wanted(&event) {
                return event;
            }
        }
    }
}

/// A stereo 16-bit WAV of the tone, `millis` long.
fn write_tone(dir: &Path, name: &str, millis: usize) -> PathBuf {
    let path = dir.join(name);
    let frames = RATE as usize * millis / 1000;
    let mut data = Vec::with_capacity(frames * 4);
    for n in 0..frames {
        let s = (0.5
            * (2.0 * std::f64::consts::PI * TONE_HZ * n as f64 / f64::from(RATE)).sin()
            * 32767.0) as i16;
        data.extend_from_slice(&s.to_le_bytes());
        data.extend_from_slice(&s.to_le_bytes());
    }
    let mut header = Vec::new();
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&2u16.to_le_bytes());
    header.extend_from_slice(&RATE.to_le_bytes());
    header.extend_from_slice(&(RATE * 4).to_le_bytes());
    header.extend_from_slice(&4u16.to_le_bytes());
    header.extend_from_slice(&16u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&(data.len() as u32).to_le_bytes());
    let mut file = std::fs::File::create(&path).expect("create wav");
    file.write_all(&header).expect("write header");
    file.write_all(&data).expect("write data");
    path
}

/// `pw-play` outside this process's tree (another application), killed on drop.
struct Player(u32);

impl Player {
    fn play(path: &Path) -> Self {
        let out = Command::new("sh")
            .arg("-c")
            .arg("pw-play \"$1\" >/dev/null 2>&1 & echo $!")
            .arg("sh")
            .arg(path)
            .output()
            .expect("sh runs");
        Self(
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse()
                .expect("pw-play's pid"),
        )
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .arg(self.0.to_string())
            .stderr(Stdio::null())
            .status();
    }
}

/// Amplitude (0..1) of [`TONE_HZ`] in the left channel of `frames` (Goertzel).
fn tone_amplitude(left: &[i16]) -> f64 {
    if left.is_empty() {
        return 0.0;
    }
    let k = 2.0 * (2.0 * std::f64::consts::PI * TONE_HZ / f64::from(RATE)).cos();
    let (mut s1, mut s2) = (0.0, 0.0);
    for &x in left {
        let s0 = f64::from(x) / 32768.0 + k * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    2.0 * (s1 * s1 + s2 * s2 - k * s1 * s2).max(0.0).sqrt() / left.len() as f64
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs PipeWire and a local livekit-server; FLUXER_CAPTURE_TESTS=1 FLUXER_LIVEKIT_TESTS=1"]
async fn system_audio_reaches_a_viewer_of_the_share() {
    if !enabled() {
        return;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let room = format!("fluxer-stream-audio-{}-{nanos}", std::process::id());
    let mut sharer = Peer::join(&room, SHARER).await;
    let viewer = Peer::join(&room, VIEWER).await;
    let mut heard = viewer.handle.remote_audio();
    viewer.handle.send(VoiceCommand::SetSubscribed {
        identity: SHARER.to_owned(),
        source: TrackSource::ScreenShareAudio,
        subscribed: true,
    });

    sharer.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec: VideoCodec::Vp8,
        params: EncodeParams {
            width: 640,
            height: 360,
            fps: 30,
            max_bitrate: 1_000_000,
            degradation: Degradation::MaintainResolution,
            scalability_mode: None,
            backend: EncoderBackend::Auto,
            encoder_gpu: None,
            motion: false,
        },
        with_audio: true,
    });
    sharer
        .wait_for(|event| {
            matches!(
                event,
                VoiceEvent::LocalTrackPublished {
                    source: TrackSource::ScreenShareAudio,
                    ..
                }
            )
        })
        .await;

    // "Entire system audio" with the original's defaults, never this process: what
    // `capture_rt` starts.
    let mut capturer = PipeWireAudioCapturer::new().expect("PipeWire is running");
    let voice = Arc::clone(&sharer.handle);
    capturer
        .start(
            &AudioRule::default(),
            std::process::id(),
            Box::new(move |frame: StreamAudioFrame| voice.push_screen_audio(&frame.samples)),
        )
        .expect("stream audio starts");
    let dir = tempfile::tempdir().expect("temp dir");
    // First a sound that ends while the share runs (a notification): its stream and links
    // go. Before #751 was fixed the capture ended there, and the share went on silent.
    {
        let _blip = Player::play(&write_tone(dir.path(), "blip.wav", 500));
        tokio::time::sleep(Duration::from_millis(2500)).await;
    }
    while heard.try_recv().is_ok() {}
    let _player = Player::play(&write_tone(dir.path(), "tone.wav", 6000));

    // Collect 2 s of what the viewer hears of the share, after the first loud 100 ms.
    let deadline = Instant::now() + TIMEOUT;
    let mut left: Vec<i16> = Vec::new();
    let mut audible = false;
    while left.len() < RATE as usize * 2 {
        let Ok(Some(RemoteAudio {
            identity,
            samples,
            channels,
            source,
        })) = tokio::time::timeout_at(deadline, heard.recv()).await
        else {
            break;
        };
        if identity != SHARER || source != TrackSource::ScreenShareAudio {
            continue;
        }
        let channels = usize::from(channels.max(1));
        let frame: Vec<i16> = samples.iter().step_by(channels).copied().collect();
        if !audible {
            audible = frame.iter().any(|s| s.unsigned_abs() > 1000);
            continue;
        }
        left.extend(frame);
    }
    capturer.stop();
    assert!(audible, "the viewer heard no sound from the share");
    let amplitude = tone_amplitude(&left);
    eprintln!(
        "viewer heard {} ms of the share, tone amplitude {amplitude:.3}",
        left.len() * 1000 / RATE as usize
    );
    assert!(
        left.len() >= RATE as usize * 2,
        "the viewer heard only {} samples",
        left.len()
    );
    assert!(
        amplitude > 0.1,
        "the played tone is not what the viewer heard: {amplitude}"
    );
}
