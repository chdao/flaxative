//! The LiveKit room against a real `livekit-server` (Voice spec §7, plan Voice 13).
//!
//! These tests need a local server in dev mode (`tools/livekit-test-server.sh`, the version
//! the instance runs). They are `#[ignore]`d, and do nothing unless `FLUXER_LIVEKIT_TESTS=1`;
//! `cargo xtask ci` starts the server and runs them when that variable is set (Linux runner).
//! By hand:
//!
//! ```text
//! tools/livekit-test-server.sh &
//! FLUXER_LIVEKIT_TESTS=1 cargo test -p flaxative-voice --test livekit_interop -- --ignored
//! ```
//!
//! End-to-end encryption (Voice 23, spec §8) is checked between two native sessions only:
//! whether the frames interoperate with the JS client cannot be tested without the instance.
//!
//! Every session reaches the server the way the client reaches the instance's: through a
//! reverse proxy that serves it under `/livekit` only (the proxy is in this file). Tokens
//! are minted with the key pair `livekit_server` reads (the dev pair, public knowledge,
//! without one).

#[path = "support/livekit_server.rs"]
mod livekit_server;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative_core::voice::{
    CodecCap, Degradation, EncodeParams, EncoderBackend, TrackSource, VideoCodec, VoiceCommand,
    VoiceEvent,
};
use flaxative_video::check::{SolidSequence, check_sequence_frame};
use flaxative_video::pattern::{TestPattern, read_counter};
use flaxative_voice::{
    FRAME_LEN, LiveKitRoom, RemoteAudio, RemoteVideo, Room, RoomEvent, RoomOptions, SAMPLE_RATE,
    VoiceHandle, VoiceSession, tone_frame,
};
use fluxer_proto::rtc::{CODEC_NEGOTIATION_TOPIC, CodecMessage, SelectProtocol};
use livekit::rtc_engine::peer_connection_audit;
use livekit::webrtc::peer_connection::{PeerConnectionState, SignalingState};
use livekit_api::access_token::VideoGrants;
use livekit_server::{access_token, server};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use url::Url;

const ENABLE_ENV: &str = "FLUXER_LIVEKIT_TESTS";
/// The path the proxy mounts the server under, as the instance's reverse proxy does.
const PREFIX: &str = "/livekit";

const ALICE: &str = "user_1001_quiet-otter";
const BOB: &str = "user_1002_brave-finch";

const TONE_HZ: f32 = 440.0;
/// Samples in the 100 ms windows the tone is looked for in: 44 whole cycles of 440 Hz.
const WINDOW: usize = FRAME_LEN * 10;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const AUDIO_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the original waits for a participant's codec advertisement before treating it
/// as unknown (`SCREEN_SHARE_CODEC_ADVERTISEMENT_GRACE_MS`).
const ADVERT_GRACE: Duration = Duration::from_millis(3000);

/// Whether the interop tests are asked for; says so when they are not.
fn enabled() -> bool {
    let enabled = std::env::var(ENABLE_ENV).is_ok_and(|value| value == "1");
    if !enabled {
        eprintln!("skipped: {ENABLE_ENV} is not 1");
    }
    enabled
}

// ---------------------------------------------------------------------------
// The reverse proxy
// ---------------------------------------------------------------------------

/// A reverse proxy in front of the test server that answers 404 to everything outside
/// [`PREFIX`], and remembers the request targets it saw.
struct Proxy {
    port: u16,
    targets: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Proxy {
    async fn start() -> Self {
        let server = server();
        let server = Url::parse(&server).expect("the test server's URL");
        let upstream = format!(
            "{}:{}",
            server.host_str().expect("a host in the test server's URL"),
            server.port_or_known_default().unwrap_or(7880)
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind proxy");
        let port = listener.local_addr().expect("proxy address").port();
        let targets = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&targets);
        let task = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                tokio::spawn(serve(client, upstream.clone(), Arc::clone(&seen)));
            }
        });
        Self {
            port,
            targets,
            task,
        }
    }

    /// The endpoint a client is given: the proxy's address with the path prefix.
    fn endpoint(&self) -> Url {
        Url::parse(&format!("ws://127.0.0.1:{}{PREFIX}", self.port)).expect("proxy URL")
    }

    /// The paths (without query) of the requests seen so far.
    fn paths(&self) -> Vec<String> {
        self.targets
            .lock()
            .expect("proxy targets")
            .iter()
            .map(|target| target.split('?').next().unwrap_or_default().to_owned())
            .collect()
    }
}

/// One client connection: rewrite the request line, then pipe bytes both ways (a WebSocket
/// upgrade passes through as it is).
async fn serve(mut client: TcpStream, upstream: String, seen: Arc<Mutex<Vec<String>>>) {
    let mut head = Vec::new();
    let mut buffer = [0_u8; 4096];
    let end = loop {
        match client.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => head.extend_from_slice(&buffer[..read]),
        }
        if let Some(end) = head.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
        if head.len() > 256 * 1024 {
            return;
        }
    };
    let Some(line_end) = head.windows(2).position(|window| window == b"\r\n") else {
        return;
    };
    let line = String::from_utf8_lossy(&head[..line_end]).into_owned();
    let mut parts = line.splitn(3, ' ');
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return;
    };
    seen.lock().expect("proxy targets").push(target.to_owned());

    let inner = target
        .strip_prefix(PREFIX)
        .filter(|rest| rest.starts_with('/'));
    let Some(inner) = inner else {
        let _ = client
            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .await;
        return;
    };
    let Ok(mut server) = TcpStream::connect(&upstream).await else {
        let _ = client
            .write_all(
                b"HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            )
            .await;
        return;
    };
    let request_line = format!("{method} {inner} {version}");
    if server.write_all(request_line.as_bytes()).await.is_err()
        || server.write_all(&head[line_end..end]).await.is_err()
        || server.write_all(&head[end..]).await.is_err()
    {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

/// A room name no other test (or earlier run against the same server) uses.
fn unique_room(test: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("fluxer-interop-{test}-{}-{nanos}", std::process::id())
}

fn token(room: &str, identity: &str) -> SecretString {
    let jwt = access_token()
        .with_identity(identity)
        .with_name(identity)
        .with_grants(VideoGrants {
            room_join: true,
            room: room.to_owned(),
            ..VideoGrants::default()
        })
        .to_jwt()
        .expect("a token signed with the test key pair");
    SecretString::from(jwt)
}

/// One session in a room.
struct Peer {
    identity: &'static str,
    handle: Arc<VoiceHandle>,
    events: mpsc::Receiver<VoiceEvent>,
}

impl Peer {
    /// Starts a session and joins `room` at `endpoint`; `Connected` is consumed.
    async fn join(endpoint: Url, room: &str, identity: &'static str) -> Self {
        Self::join_encrypted(endpoint, room, identity, None).await
    }

    /// As [`Peer::join`], with the channel's shared end-to-end key `e2ee_key`.
    async fn join_encrypted(
        endpoint: Url,
        room: &str,
        identity: &'static str,
        e2ee_key: Option<&str>,
    ) -> Self {
        let (sender, events) = mpsc::channel(256);
        let handle = Arc::new(VoiceSession::livekit(sender));
        handle.send(VoiceCommand::Connect {
            url: endpoint,
            token: token(room, identity),
            e2ee_key: e2ee_key.map(|key| SecretString::from(key.to_owned())),
            max_bitrate: 64_000,
            stereo: false,
        });
        let mut peer = Self {
            identity,
            handle,
            events,
        };
        let first = peer.wait_for(CONNECT_TIMEOUT, |_| true).await;
        assert_eq!(first, VoiceEvent::Connected, "{identity} did not connect");
        peer
    }

    /// The next event `wanted` accepts; the others are skipped.
    async fn wait_for(
        &mut self,
        within: Duration,
        wanted: impl Fn(&VoiceEvent) -> bool,
    ) -> VoiceEvent {
        let deadline = Instant::now() + within;
        loop {
            let event = tokio::time::timeout_at(deadline, self.events.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "{}: the expected event did not come within {within:?}",
                        self.identity
                    )
                })
                .unwrap_or_else(|| panic!("{}: the session ended", self.identity));
            if wanted(&event) {
                return event;
            }
        }
    }

    /// Feeds a continuous 440 Hz tone to the microphone, 10 ms every 10 ms, until the
    /// returned guard is dropped.
    fn play_tone(&self) -> Tone {
        let handle = Arc::clone(&self.handle);
        Tone(tokio::spawn(async move {
            let mut clock = tokio::time::interval(Duration::from_millis(10));
            let mut index = 0;
            loop {
                clock.tick().await;
                let frame = tone_frame(TONE_HZ, index);
                handle.push_microphone(&frame.samples, frame.channels);
                index += 1;
            }
        }))
    }

    fn subscribe(&self, identity: &str, subscribed: bool) {
        self.handle.send(VoiceCommand::SetSubscribed {
            identity: identity.to_owned(),
            source: TrackSource::Microphone,
            subscribed,
        });
    }

    async fn leave(mut self) {
        self.handle.send(VoiceCommand::Disconnect);
        self.wait_for(CONNECT_TIMEOUT, |event| {
            matches!(event, VoiceEvent::Disconnected { .. })
        })
        .await;
    }
}

struct Tone(JoinHandle<()>);

impl Drop for Tone {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// ---------------------------------------------------------------------------
// Listening
// ---------------------------------------------------------------------------

/// Root mean square of `samples`, in `i16` units.
fn rms(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let energy: f64 = samples
        .iter()
        .map(|&sample| f64::from(sample).powi(2))
        .sum();
    (energy / samples.len() as f64).sqrt()
}

/// The share of the energy of `samples` that sits at `hz` (0 to 1; 1 for a pure tone whose
/// period divides the window).
fn tone_share(samples: &[i16], hz: f32) -> f64 {
    let count = samples.len() as f64;
    let step = std::f64::consts::TAU * f64::from(hz) / f64::from(SAMPLE_RATE);
    let (mut cos_sum, mut sin_sum, mut energy) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (index, &sample) in samples.iter().enumerate() {
        let value = f64::from(sample);
        let angle = step * index as f64;
        cos_sum += value * angle.cos();
        sin_sum += value * angle.sin();
        energy += value * value;
    }
    if energy == 0.0 {
        return 0.0;
    }
    2.0 * (cos_sum.powi(2) + sin_sum.powi(2)) / (count * energy)
}

/// A 100 ms window that is audibly the tone: loud enough, and mostly at 440 Hz.
fn is_tone(window: &[i16]) -> bool {
    rms(window) > 500.0 && tone_share(window, TONE_HZ) > 0.5
}

/// The first channel of a frame.
fn first_channel(frame: &RemoteAudio) -> impl Iterator<Item = i16> + '_ {
    frame
        .samples
        .iter()
        .step_by(usize::from(frame.channels.max(1)))
        .copied()
}

/// Listens to `identity` until a 100 ms window is the tone; `false` if none is within
/// `within`.
async fn hears_tone(
    audio: &mut mpsc::Receiver<RemoteAudio>,
    identity: &str,
    within: Duration,
) -> bool {
    let deadline = Instant::now() + within;
    let mut window = Vec::with_capacity(WINDOW);
    loop {
        let Ok(Some(frame)) = tokio::time::timeout_at(deadline, audio.recv()).await else {
            return false;
        };
        if frame.identity != identity {
            continue;
        }
        window.extend(first_channel(&frame));
        if window.len() >= WINDOW {
            if is_tone(&window[..WINDOW]) {
                return true;
            }
            window.clear();
        }
    }
}

/// Everything that arrives during `span`, as frames.
async fn collect(audio: &mut mpsc::Receiver<RemoteAudio>, span: Duration) -> Vec<RemoteAudio> {
    let deadline = Instant::now() + span;
    let mut frames = Vec::new();
    while let Ok(Some(frame)) = tokio::time::timeout_at(deadline, audio.recv()).await {
        frames.push(frame);
    }
    frames
}

/// The least a subscribed, unmuted microphone track adds to what a connection receives in a
/// second: far below the 64 kbit/s the tone is sent at, far above the connection's idle
/// traffic (connectivity checks and receiver reports).
const MIN_TONE_BYTES_PER_SECOND: u64 = 3000;

/// How many bytes `room`'s connection receives from the server in one second.
async fn received_in_one_second(room: &LiveKitRoom) -> u64 {
    let before = room.bytes_received().await.expect("statistics");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = room.bytes_received().await.expect("statistics");
    after.saturating_sub(before)
}

/// Whether any 100 ms window of `frames` is the tone.
fn any_tone(frames: &[RemoteAudio]) -> bool {
    let samples: Vec<i16> = frames.iter().flat_map(first_channel).collect();
    samples
        .as_chunks::<WINDOW>()
        .0
        .iter()
        .any(|window| is_tone(window))
}

// ---------------------------------------------------------------------------
// The tests
// ---------------------------------------------------------------------------

#[test]
fn the_tone_detector_tells_a_tone_from_silence_and_noise() {
    let tone: Vec<i16> = (0..10)
        .flat_map(|index| tone_frame(TONE_HZ, index).samples)
        .collect();
    assert!(is_tone(&tone));
    assert!(tone_share(&tone, TONE_HZ) > 0.99);
    assert!(!is_tone(&vec![0; WINDOW]));
    let other: Vec<i16> = (0..10)
        .flat_map(|index| tone_frame(1000.0, index).samples)
        .collect();
    assert!(!is_tone(&other));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn two_sessions_hear_a_tone() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("tone");
    let alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;

    // Bob learns about Alice and her microphone, which the room publishes at once, muted.
    bob.wait_for(
        CONNECT_TIMEOUT,
        |event| matches!(event, VoiceEvent::ParticipantJoined { identity } if identity == ALICE),
    )
    .await;
    let published = bob
        .wait_for(CONNECT_TIMEOUT, |event| {
            matches!(event, VoiceEvent::TrackPublished { identity, .. } if identity == ALICE)
        })
        .await;
    assert!(
        matches!(
            published,
            VoiceEvent::TrackPublished {
                source: TrackSource::Microphone,
                ..
            }
        ),
        "{published:?}"
    );

    // Nothing is subscribed automatically: no audio before Bob asks for it.
    let mut audio = bob.handle.remote_audio();
    alice.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    let _tone = alice.play_tone();
    let early = collect(&mut audio, Duration::from_secs(2)).await;
    assert!(early.is_empty(), "audio without a subscription");

    bob.subscribe(ALICE, true);
    assert!(
        hears_tone(&mut audio, ALICE, AUDIO_TIMEOUT).await,
        "Bob did not hear Alice's 440 Hz tone"
    );

    alice.leave().await;
    bob.leave().await;
}

/// Issue #587: what a listener receives is at the level the speaker sent. The tone is a
/// quarter of full scale (−15.05 dBFS RMS); after Opus, the server and the SDK's mono stream it
/// arrives within half a decibel of that.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_tone_arrives_at_the_level_it_was_sent() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("level");
    let alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    bob.wait_for(
        CONNECT_TIMEOUT,
        |event| matches!(event, VoiceEvent::TrackPublished { identity, .. } if identity == ALICE),
    )
    .await;
    let mut audio = bob.handle.remote_audio();
    alice.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    let _tone = alice.play_tone();
    bob.subscribe(ALICE, true);
    assert!(hears_tone(&mut audio, ALICE, AUDIO_TIMEOUT).await);

    let sent: Vec<i16> = (0..100)
        .flat_map(|index| tone_frame(TONE_HZ, index).samples)
        .collect();
    let frames = collect(&mut audio, Duration::from_secs(2)).await;
    let received: Vec<i16> = frames
        .iter()
        .filter(|frame| frame.identity == ALICE)
        .flat_map(first_channel)
        .collect();
    // The windows that are the tone: a frame lost on the way is not a level change.
    let tone: Vec<i16> = received
        .as_chunks::<WINDOW>()
        .0
        .iter()
        .filter(|window| is_tone(&window[..]))
        .flatten()
        .copied()
        .collect();
    assert!(tone.len() >= WINDOW * 10, "{} tone samples", tone.len());
    let db = |samples: &[i16]| 20.0 * (rms(samples) / 32_768.0).log10();
    let (sent_db, received_db) = (db(&sent), db(&tone));
    eprintln!("receive path: sent {sent_db:.2} dBFS, received {received_db:.2} dBFS");
    assert!(
        (received_db - sent_db).abs() <= 0.5,
        "sent {sent_db:.2} dBFS, received {received_db:.2} dBFS"
    );

    alice.leave().await;
    bob.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn mute_and_unsubscribe_stop_audio() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("mute");
    let alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let mut audio = bob.handle.remote_audio();

    alice.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    let _tone = alice.play_tone();
    bob.subscribe(ALICE, true);
    assert!(
        hears_tone(&mut audio, ALICE, AUDIO_TIMEOUT).await,
        "no tone to begin with"
    );

    // Mute: the tone keeps being fed, and stops arriving.
    alice.handle.send(VoiceCommand::SetMicrophoneMuted(true));
    collect(&mut audio, Duration::from_secs(2)).await;
    let muted = collect(&mut audio, Duration::from_secs(1)).await;
    assert!(!any_tone(&muted), "the tone got through a muted microphone");

    alice.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    assert!(
        hears_tone(&mut audio, ALICE, AUDIO_TIMEOUT).await,
        "no tone after unmuting"
    );

    // Unsubscribe: nothing of the track is received any more, not even silence.
    bob.subscribe(ALICE, false);
    collect(&mut audio, Duration::from_secs(2)).await;
    let unsubscribed = collect(&mut audio, Duration::from_secs(1)).await;
    assert!(
        unsubscribed.is_empty(),
        "{} frames arrived from an unsubscribed track",
        unsubscribed.len()
    );

    // And it comes back, so the stop was the subscription and not a dead track.
    bob.subscribe(ALICE, true);
    assert!(
        hears_tone(&mut audio, ALICE, AUDIO_TIMEOUT).await,
        "no tone after subscribing again"
    );

    alice.leave().await;
    bob.leave().await;
}

/// Below the session, which gates audio on its own: the room itself must not receive a track
/// nobody subscribed to, and must stop receiving it when the subscription is taken back
/// (Review Focus 1: deafen is "stop receiving", not "play silence").
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn room_receives_only_subscribed_tracks() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room_name = unique_room("room");
    let alice = Peer::join(proxy.endpoint(), &room_name, ALICE).await;
    alice.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    let _tone = alice.play_tone();

    let mut room = LiveKitRoom::new();
    let mut events = tokio::time::timeout(
        CONNECT_TIMEOUT,
        room.connect(
            &proxy.endpoint(),
            &token(&room_name, BOB),
            RoomOptions::default(),
        ),
    )
    .await
    .expect("connect in time")
    .expect("connect");

    // Alice's microphone is announced; nothing of it is received.
    let mut alice_track = None;
    let mut audio_frames = 0;
    let deadline = Instant::now() + Duration::from_secs(3);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
        match event {
            RoomEvent::TrackPublished {
                identity,
                sid,
                source: TrackSource::Microphone,
            } if identity == ALICE => alice_track = Some(sid),
            RoomEvent::Audio { .. } => audio_frames += 1,
            _ => {}
        }
    }
    let sid = alice_track.expect("Alice's microphone track was announced");
    assert_eq!(audio_frames, 0, "audio without a subscription");

    // Subscribed: the tone arrives.
    room.set_subscribed(ALICE, &sid, true)
        .await
        .expect("subscribe");
    let mut window = Vec::new();
    let mut heard = false;
    let deadline = Instant::now() + AUDIO_TIMEOUT;
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
        if let RoomEvent::Audio {
            identity, samples, ..
        } = event
        {
            assert_eq!(identity, ALICE);
            assert_eq!(
                samples.samples.len(),
                FRAME_LEN * usize::from(samples.channels)
            );
            window.extend(
                samples
                    .samples
                    .iter()
                    .step_by(usize::from(samples.channels))
                    .copied(),
            );
            if window.len() >= WINDOW {
                if is_tone(&window[..WINDOW]) {
                    heard = true;
                    break;
                }
                window.clear();
            }
        }
    }
    assert!(heard, "the room did not deliver Alice's tone");
    let subscribed_rate = received_in_one_second(&room).await;
    eprintln!("received while subscribed: {subscribed_rate} bytes/s");

    // Unsubscribed: after what was in flight, not a single frame.
    room.set_subscribed(ALICE, &sid, false)
        .await
        .expect("unsubscribe");
    let settle = Instant::now() + Duration::from_secs(2);
    while let Ok(Some(_)) = tokio::time::timeout_at(settle, events.recv()).await {}

    // No frames could also mean that the room stopped reading a track that still arrives.
    // The connection's byte counter tells the two apart: the server stopped sending.
    let unsubscribed_rate = received_in_one_second(&room).await;
    eprintln!("received while unsubscribed: {unsubscribed_rate} bytes/s");
    assert!(
        subscribed_rate > MIN_TONE_BYTES_PER_SECOND,
        "{subscribed_rate} bytes/s is not a subscribed audio track"
    );
    assert!(
        unsubscribed_rate < subscribed_rate / 4,
        "the server kept sending the unsubscribed track: {unsubscribed_rate} bytes/s, \
         {subscribed_rate} bytes/s while subscribed"
    );
    let mut late_frames = 0;
    let deadline = Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
        if matches!(event, RoomEvent::Audio { .. }) {
            late_frames += 1;
        }
    }
    assert_eq!(
        late_frames, 0,
        "the room kept receiving an unsubscribed track"
    );

    room.disconnect().await;
    alice.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn data_round_trip_on_negotiation_topic() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("data");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;

    // The newcomer advertises as soon as it is connected (Review Focus 2); the advertisement
    // must be with the participant who was already there within the original's grace period.
    // It travels on the data channel and overtakes Bob's announcement on Alice's signalling
    // connection, so Alice's room has to keep it until it knows who Bob is.
    let from_bob = SelectProtocol::voice_only("rtc_bob".to_owned()).encode();
    bob.handle.send(VoiceCommand::PublishData {
        topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
        payload: from_bob.clone(),
        reliable: true,
    });
    let received = alice
        .wait_for(ADVERT_GRACE, |event| {
            matches!(event, VoiceEvent::Data { .. })
        })
        .await;
    assert_eq!(
        received,
        VoiceEvent::Data {
            identity: BOB.to_owned(),
            topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
            payload: from_bob.clone(),
        }
    );
    assert!(matches!(
        CodecMessage::parse(&from_bob),
        Ok(CodecMessage::SelectProtocol(_))
    ));

    // ... and the answer goes back the other way.
    let from_alice = SelectProtocol::voice_only("rtc_alice".to_owned()).encode();
    alice.handle.send(VoiceCommand::PublishData {
        topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
        payload: from_alice.clone(),
        reliable: true,
    });
    let answered = bob
        .wait_for(ADVERT_GRACE, |event| {
            matches!(event, VoiceEvent::Data { .. })
        })
        .await;
    assert_eq!(
        answered,
        VoiceEvent::Data {
            identity: ALICE.to_owned(),
            topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
            payload: from_alice,
        }
    );

    alice.leave().await;
    bob.leave().await;
}

/// The other half of Review Focus 2: the advertisement goes out "again for each newly joined
/// participant". What a participant sends the moment it learns of a newcomer must reach the
/// newcomer, although the server announces a participant before every data path is proven.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn data_sent_on_participant_joined_reaches_the_newcomer() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("newcomer");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;

    // Bob joins on his own task, so that Alice reacts to his arrival and not to the end of
    // his connecting.
    let endpoint = proxy.endpoint();
    let bob_room = room.clone();
    let joining = tokio::spawn(async move { Peer::join(endpoint, &bob_room, BOB).await });

    alice
        .wait_for(
            CONNECT_TIMEOUT,
            |event| matches!(event, VoiceEvent::ParticipantJoined { identity } if identity == BOB),
        )
        .await;
    let advertisement = SelectProtocol::voice_only("rtc_alice".to_owned()).encode();
    alice.handle.send(VoiceCommand::PublishData {
        topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
        payload: advertisement.clone(),
        reliable: true,
    });

    let mut bob = joining.await.expect("Bob's join");
    let received = bob
        .wait_for(ADVERT_GRACE, |event| {
            matches!(event, VoiceEvent::Data { .. })
        })
        .await;
    assert_eq!(
        received,
        VoiceEvent::Data {
            identity: ALICE.to_owned(),
            topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
            payload: advertisement,
        }
    );

    alice.leave().await;
    bob.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn connects_through_path_prefix() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("prefix");

    // The proxy answers 404 outside `/livekit`, so connecting at all means the signalling
    // URL kept the prefix (Review Focus 4); the request it saw says so too.
    let alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let paths = proxy.paths();
    assert!(
        paths
            .iter()
            .any(|path| path == "/livekit/rtc" || path == "/livekit/rtc/v1"),
        "no signalling request under the prefix: {paths:?}"
    );

    // An endpoint written with a trailing slash is the same endpoint.
    let slashed = Url::parse(&format!("{}/", proxy.endpoint())).expect("URL");
    let mut bob = Peer::join(slashed, &room, BOB).await;
    let paths = proxy.paths();
    assert!(
        paths
            .iter()
            .all(|path| path.starts_with("/livekit/") && !path.contains("//")),
        "a request left the prefix: {paths:?}"
    );

    // Both are in the same room, so the proxied connection is a working one.
    bob.wait_for(
        CONNECT_TIMEOUT,
        |event| matches!(event, VoiceEvent::ParticipantJoined { identity } if identity == ALICE),
    )
    .await;

    alice.leave().await;
    bob.leave().await;
}

// ---------------------------------------------------------------------------
// End-to-end encryption (spec §8)
// ---------------------------------------------------------------------------

/// A key as the gateway hands them out: 32 random bytes, base64url without padding. The
/// room uses the string's UTF-8 bytes as they are.
const SHARED_KEY: &str = "q3Jm0vJ2rWbS9yJ8kz1X0n4dT5uQ7cE2hL6aP9fG3sY";
const OTHER_KEY: &str = "Zt8wK1pN4bV7xC0mQ3rS6uY9eH2jL5aD8gF1iO4kM7n";

/// Alice and Bob in an encrypted room, Alice playing the tone and Bob subscribed to her.
async fn encrypted_pair(
    test: &str,
    alice_key: &str,
    bob_key: &str,
) -> (Proxy, Peer, Peer, Tone, mpsc::Receiver<RemoteAudio>) {
    let proxy = Proxy::start().await;
    let room = unique_room(test);
    let alice = Peer::join_encrypted(proxy.endpoint(), &room, ALICE, Some(alice_key)).await;
    let mut bob = Peer::join_encrypted(proxy.endpoint(), &room, BOB, Some(bob_key)).await;
    bob.wait_for(
        CONNECT_TIMEOUT,
        |event| matches!(event, VoiceEvent::TrackPublished { identity, .. } if identity == ALICE),
    )
    .await;
    let audio = bob.handle.remote_audio();
    alice.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    let tone = alice.play_tone();
    bob.subscribe(ALICE, true);
    (proxy, alice, bob, tone, audio)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn two_sessions_with_same_key_hear_tone() {
    if !enabled() {
        return;
    }
    let (_proxy, alice, mut bob, tone, mut audio) =
        encrypted_pair("e2ee-same", SHARED_KEY, SHARED_KEY).await;
    assert!(
        hears_tone(&mut audio, ALICE, AUDIO_TIMEOUT).await,
        "Bob did not hear Alice's tone through the shared key"
    );
    // Bob's frame cryptor for Alice's track says it decrypts.
    let state = bob
        .wait_for(
            CONNECT_TIMEOUT,
            |event| matches!(event, VoiceEvent::E2eeState { identity, .. } if identity == ALICE),
        )
        .await;
    assert_eq!(
        state,
        VoiceEvent::E2eeState {
            identity: ALICE.to_owned(),
            ok: true,
        }
    );
    drop(tone);
    alice.leave().await;
    bob.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn wrong_key_hears_nothing_and_reports_e2ee_state() {
    if !enabled() {
        return;
    }
    let (_proxy, alice, mut bob, tone, mut audio) =
        encrypted_pair("e2ee-wrong", SHARED_KEY, OTHER_KEY).await;
    // The frames arrive and cannot be decrypted: Bob hears nothing of the tone ...
    let frames = collect(&mut audio, Duration::from_secs(5)).await;
    assert!(!any_tone(&frames), "the tone got through the wrong key");
    // ... and is told why.
    let state = bob
        .wait_for(
            AUDIO_TIMEOUT,
            |event| matches!(event, VoiceEvent::E2eeState { identity, .. } if identity == ALICE),
        )
        .await;
    assert_eq!(
        state,
        VoiceEvent::E2eeState {
            identity: ALICE.to_owned(),
            ok: false,
        }
    );
    drop(tone);
    alice.leave().await;
    bob.leave().await;
}

/// Without a key a session cannot hear an encrypted one: the encryption is real, not a
/// flag on the track.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_session_without_the_key_hears_no_tone() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("e2ee-none");
    let alice = Peer::join_encrypted(proxy.endpoint(), &room, ALICE, Some(SHARED_KEY)).await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    bob.wait_for(
        CONNECT_TIMEOUT,
        |event| matches!(event, VoiceEvent::TrackPublished { identity, .. } if identity == ALICE),
    )
    .await;
    let mut audio = bob.handle.remote_audio();
    alice.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    let _tone = alice.play_tone();
    bob.subscribe(ALICE, true);
    let frames = collect(&mut audio, Duration::from_secs(5)).await;
    assert!(
        !any_tone(&frames),
        "a session without the key heard the encrypted tone"
    );
    alice.leave().await;
    bob.leave().await;
}

/// The codec advertisement stays readable in an encrypted room: data packets are not
/// encrypted, as with the original's `e2ee` room option.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn data_is_readable_without_the_key_in_an_encrypted_room() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("e2ee-data");
    let alice = Peer::join_encrypted(proxy.endpoint(), &room, ALICE, Some(SHARED_KEY)).await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    bob.wait_for(
        CONNECT_TIMEOUT,
        |event| matches!(event, VoiceEvent::ParticipantJoined { identity } if identity == ALICE),
    )
    .await;
    let advertisement = SelectProtocol::voice_only("rtc_alice".to_owned()).encode();
    alice.handle.send(VoiceCommand::PublishData {
        topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
        payload: advertisement.clone(),
        reliable: true,
    });
    let received = bob
        .wait_for(ADVERT_GRACE, |event| {
            matches!(event, VoiceEvent::Data { .. })
        })
        .await;
    assert_eq!(
        received,
        VoiceEvent::Data {
            identity: ALICE.to_owned(),
            topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
            payload: advertisement,
        }
    );
    alice.leave().await;
    bob.leave().await;
}

// ---------------------------------------------------------------------------
// Screen share (Screen share spec §7.3, §8.1; plan Screen share 17)
// ---------------------------------------------------------------------------

const VIDEO_TIMEOUT: Duration = Duration::from_secs(20);
/// How many frames of the pattern, with rising counters, make "the share arrives".
const PATTERN_FRAMES: usize = 10;
/// The stream audio's channels carry different tones, so that a mix-down shows.
const LEFT_HZ: f32 = 440.0;
const RIGHT_HZ: f32 = 660.0;
/// How much stream audio the stereo test measures, once it is audible.
const STEREO_SPAN: Duration = Duration::from_secs(2);
/// How far each channel's own tone must stand above the other's (energy ratio).
const STEREO_SEPARATION: f64 = 10.0;
/// The least a subscribed screen share adds to what a connection receives in a second.
const MIN_VIDEO_BYTES_PER_SECOND: u64 = 10_000;

fn screen_params(width: u32, height: u32, max_bitrate: u32) -> EncodeParams {
    EncodeParams {
        width,
        height,
        fps: 30,
        max_bitrate,
        degradation: Degradation::MaintainResolution,
        scalability_mode: None,
        backend: EncoderBackend::Auto,
        encoder_gpu: None,
        motion: false,
    }
}

/// 10 ms of stereo with [`LEFT_HZ`] on the left and [`RIGHT_HZ`] on the right.
fn two_tone_frame(index: usize) -> Vec<i16> {
    let left = tone_frame(LEFT_HZ, index).samples;
    let right = tone_frame(RIGHT_HZ, index).samples;
    left.into_iter()
        .zip(right)
        .flat_map(|(left, right)| [left, right])
        .collect()
}

/// A guard that stops a feeding task when dropped.
struct Feed(JoinHandle<()>);

impl Drop for Feed {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Peer {
    /// The codecs this session can encode and decode, from its `CodecCapabilities` (sent
    /// once, after the first connect).
    async fn capabilities(&mut self) -> (Vec<CodecCap>, Vec<VideoCodec>) {
        match self
            .wait_for(CONNECT_TIMEOUT, |event| {
                matches!(event, VoiceEvent::CodecCapabilities { .. })
            })
            .await
        {
            VoiceEvent::CodecCapabilities { encode, decode } => (encode, decode),
            _ => unreachable!(),
        }
    }

    /// Feeds the test pattern to the screen share at 30 fps until the guard is dropped.
    fn share_pattern(&self, width: u32, height: u32) -> Feed {
        let handle = Arc::clone(&self.handle);
        Feed(tokio::spawn(async move {
            let pattern = TestPattern::new(width, height);
            let mut clock = tokio::time::interval(Duration::from_secs(1) / 30);
            let mut number = 0;
            loop {
                clock.tick().await;
                handle.push_video(pattern.frame(number));
                number += 1;
            }
        }))
    }

    /// Feeds [`two_tone_frame`]s to the stream audio, 10 ms every 10 ms.
    fn play_screen_audio(&self) -> Feed {
        let handle = Arc::clone(&self.handle);
        Feed(tokio::spawn(async move {
            let mut clock = tokio::time::interval(Duration::from_millis(10));
            let mut index = 0;
            loop {
                clock.tick().await;
                handle.push_screen_audio(&two_tone_frame(index));
                index += 1;
            }
        }))
    }

    fn watch(&self, identity: &str, source: TrackSource, subscribed: bool) {
        self.handle.send(VoiceCommand::SetSubscribed {
            identity: identity.to_owned(),
            source,
            subscribed,
        });
    }

    /// The sid of this session's own track of `source`, once published.
    async fn local_track(&mut self, source: TrackSource) -> String {
        match self
            .wait_for(VIDEO_TIMEOUT, |event| {
                matches!(event, VoiceEvent::LocalTrackPublished { source: published, .. } if *published == source)
            })
            .await
        {
            VoiceEvent::LocalTrackPublished { sid, .. } => sid,
            _ => unreachable!(),
        }
    }

    /// The codec of the next encoder report naming `codec`; panics if none comes.
    async fn encoder_reports(&mut self, codec: VideoCodec) -> VoiceEvent {
        self.wait_for(VIDEO_TIMEOUT, |event| {
            matches!(event, VoiceEvent::EncoderStats { codec: reported, fps, .. } if *reported == codec && *fps > 0.0)
        })
        .await
    }
}

/// Reads `identity`'s frames until [`PATTERN_FRAMES`] of them show the pattern with rising
/// counters; returns the sid they came on, `None` if that did not happen within `within`.
/// Frames of another sid than `sid` (when given) do not count.
async fn sees_pattern(
    video: &mut mpsc::Receiver<RemoteVideo>,
    identity: &str,
    sid: Option<&str>,
    within: Duration,
) -> Option<String> {
    let deadline = Instant::now() + within;
    let mut last: Option<u32> = None;
    let mut rising = 0;
    loop {
        let Ok(Some(remote)) = tokio::time::timeout_at(deadline, video.recv()).await else {
            return None;
        };
        if remote.identity != identity || sid.is_some_and(|sid| sid != remote.sid) {
            continue;
        }
        let Some(counter) = read_counter(&remote.frame) else {
            continue;
        };
        if last.is_some_and(|last| counter > last) {
            rising += 1;
        }
        last = Some(counter);
        if rising >= PATTERN_FRAMES {
            return Some(remote.sid);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn screen_share_pattern_arrives_for_each_encodable_codec() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("screen");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let (encode, _) = alice.capabilities().await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let (_, decode) = bob.capabilities().await;
    let codecs: Vec<VideoCodec> = encode
        .iter()
        .map(|cap| cap.codec)
        .filter(|codec| decode.contains(codec))
        .collect();
    eprintln!("encode {encode:?}, decode {decode:?}: trying {codecs:?}");
    assert!(codecs.contains(&VideoCodec::Vp8), "VP8 is always there");

    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    let _feed = alice.share_pattern(640, 360);
    for codec in codecs {
        alice.handle.send(VoiceCommand::PublishScreenShare {
            share: flaxative_core::voice::ShareId(1),
            codec,
            params: screen_params(640, 360, 1_500_000),
            with_audio: false,
        });
        let sid = alice.local_track(TrackSource::ScreenShare).await;
        let seen = sees_pattern(&mut video, ALICE, Some(&sid), VIDEO_TIMEOUT).await;
        assert_eq!(seen.as_deref(), Some(sid.as_str()), "{codec:?}: no pattern");
        let stats = alice.encoder_reports(codec).await;
        eprintln!("{codec:?}: {stats:?}");
        alice.handle.send(VoiceCommand::UnpublishScreenShare);
        alice
            .wait_for(VIDEO_TIMEOUT, |event| {
                matches!(event, VoiceEvent::LocalTrackUnpublished { sid: gone } if *gone == sid)
            })
            .await;
    }

    alice.leave().await;
    bob.leave().await;
}

impl Peer {
    /// One reading of `target`'s statistics (the stream details panel, #1166).
    async fn read_stats(
        &mut self,
        target: &flaxative_core::voice::details::DetailsTarget,
    ) -> Option<flaxative_core::voice::details::TrackStats> {
        self.handle
            .send(VoiceCommand::ReadStreamStats(target.clone()));
        match self
            .wait_for(VIDEO_TIMEOUT, |event| {
                matches!(event, VoiceEvent::StreamStats { target: read, .. } if read == target)
            })
            .await
        {
            VoiceEvent::StreamStats { stats, .. } => stats,
            _ => unreachable!(),
        }
    }

    /// Reads `target` once a second, as the open panel does, until two readings in a row
    /// give `rows` with a bitrate and a codec; returns those rows. Panics after
    /// [`VIDEO_TIMEOUT`].
    async fn details_rows(
        &mut self,
        target: &flaxative_core::voice::details::DetailsTarget,
    ) -> Vec<flaxative_core::voice::details::DetailRow> {
        use flaxative_core::voice::details::{
            BITRATE, CODEC, SenderContext, TrackStats, received_rows, sent_rows,
        };
        let deadline = Instant::now() + VIDEO_TIMEOUT;
        let mut before: Option<TrackStats> = None;
        while Instant::now() < deadline {
            let now = self.read_stats(target).await;
            let rows = match (&before, &now) {
                (Some(TrackStats::Sent(before)), Some(TrackStats::Sent(now))) => {
                    sent_rows(Some(before), now, &SenderContext::default())
                }
                (Some(TrackStats::Received(before)), Some(TrackStats::Received(now))) => {
                    received_rows(Some(before), now)
                }
                _ => Vec::new(),
            };
            let has = |label| rows.iter().any(|row| row.label == label);
            let moving = rows
                .iter()
                .any(|row| row.label == BITRATE && !row.value.starts_with("0 "));
            if has(CODEC) && moving {
                return rows;
            }
            if now.is_some() {
                before = now;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        panic!("{}: no bitrate and codec for {target:?}", self.identity);
    }
}

/// The stream details panel's statistics (#1166) of a real share: the sender's and the
/// receiver's readings name the codec and give a bitrate above zero within a few seconds,
/// in a plausible range (the statistics' clock is in microseconds).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn stream_details_read_a_real_share() {
    use flaxative_core::voice::details::{BITRATE, CODEC, DetailsTarget, RESOLUTION};

    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("stream-details");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    let _feed = alice.share_pattern(640, 360);
    // Nothing published yet: nothing to read.
    assert_eq!(alice.read_stats(&DetailsTarget::OwnScreenShare).await, None);
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec: VideoCodec::Vp8,
        params: screen_params(640, 360, 1_500_000),
        with_audio: false,
    });
    let sid = alice.local_track(TrackSource::ScreenShare).await;
    let seen = sees_pattern(&mut video, ALICE, Some(&sid), VIDEO_TIMEOUT).await;
    assert_eq!(seen.as_deref(), Some(sid.as_str()), "no pattern");

    let value = |rows: &[flaxative_core::voice::details::DetailRow], label: &str| {
        rows.iter()
            .find(|row| row.label == label)
            .map(|row| row.value.clone())
            .unwrap_or_default()
    };
    // Between 10 kbit/s and 50 Mbit/s: a share of 640×360 at 30 fps capped at 1.5 Mbit/s.
    let plausible = |bitrate: &str| {
        let (number, unit) = bitrate.split_once(' ').expect("a number and a unit");
        let number: f64 = number.parse().expect("a number");
        match unit {
            "kbit/s" => number >= 10.0,
            "Mbit/s" => number <= 50.0,
            other => panic!("unit {other}"),
        }
    };
    let sent = alice.details_rows(&DetailsTarget::OwnScreenShare).await;
    eprintln!("sent: {sent:#?}");
    assert_eq!(value(&sent, CODEC), "VP8");
    assert!(plausible(&value(&sent, BITRATE)), "{sent:?}");
    assert!(
        value(&sent, RESOLUTION).starts_with("640 \u{d7} 360"),
        "{sent:?}"
    );

    let received = bob
        .details_rows(&DetailsTarget::Remote { sid: sid.clone() })
        .await;
    eprintln!("received: {received:#?}");
    assert_eq!(value(&received, CODEC), "VP8");
    assert!(plausible(&value(&received, BITRATE)), "{received:?}");

    // A video the room does not have.
    assert_eq!(
        bob.read_stats(&DetailsTarget::Remote {
            sid: "TR_nobody".to_owned()
        })
        .await,
        None
    );
    alice.leave().await;
    bob.leave().await;
}

/// The stream audio arrives in stereo: the left channel carries the left tone and the right
/// channel the right one. Against an SDK that publishes no audio track as stereo (`livekit`
/// 0.10.1 as published) both channels carry the same mix-down (#223); `third_party/livekit`
/// marks the track stereo and asks the encoder for it (Text chat 54).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn screen_share_audio_arrives_in_stereo() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("screen-audio");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let mut audio = bob.handle.remote_audio();
    bob.watch(ALICE, TrackSource::ScreenShareAudio, true);

    let _video = alice.share_pattern(640, 360);
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec: VideoCodec::Vp8,
        params: screen_params(640, 360, 1_000_000),
        with_audio: true,
    });
    alice.local_track(TrackSource::ScreenShareAudio).await;
    let _audio = alice.play_screen_audio();

    // Wait for the sound, then measure STEREO_SPAN of it.
    let deadline = Instant::now() + AUDIO_TIMEOUT;
    let wanted = SAMPLE_RATE as usize * STEREO_SPAN.as_secs() as usize;
    let (mut left, mut right) = (Vec::with_capacity(wanted), Vec::with_capacity(wanted));
    let mut audible = false;
    while left.len() < wanted {
        let Ok(Some(frame)) = tokio::time::timeout_at(deadline, audio.recv()).await else {
            break;
        };
        if frame.identity != ALICE {
            continue;
        }
        assert_eq!(frame.channels, 2, "screen audio arrives in two channels");
        left.extend(frame.samples.iter().step_by(2).copied());
        right.extend(frame.samples.iter().skip(1).step_by(2).copied());
        if !audible {
            if left.len() < WINDOW {
                continue;
            }
            audible = rms(&left[..WINDOW]) > 500.0 || rms(&right[..WINDOW]) > 500.0;
            left.clear();
            right.clear();
        }
    }
    assert!(audible, "Bob did not hear Alice's stream audio");
    assert_eq!(
        left.len(),
        wanted,
        "Bob heard less than {STEREO_SPAN:?} of stream audio"
    );

    let (left, right) = (&left[..wanted], &right[..wanted]);
    let energy = |channel: &[i16]| (tone_share(channel, LEFT_HZ), tone_share(channel, RIGHT_HZ));
    let (left_own, left_other) = energy(left);
    let (right_other, right_own) = energy(right);
    eprintln!(
        "left: {LEFT_HZ} Hz {left_own:.4}, {RIGHT_HZ} Hz {left_other:.4}; \
         right: {LEFT_HZ} Hz {right_other:.4}, {RIGHT_HZ} Hz {right_own:.4}"
    );
    assert!(
        rms(left) > 500.0 && rms(right) > 500.0,
        "both channels are loud"
    );
    assert!(left != right, "the channels carry the same samples");
    assert!(
        left_own >= STEREO_SEPARATION * left_other,
        "the left channel is the left tone ({left_own:.4} vs {left_other:.4}): mixed down?"
    );
    assert!(
        right_own >= STEREO_SEPARATION * right_other,
        "the right channel is the right tone ({right_own:.4} vs {right_other:.4}): mixed down?"
    );

    alice.leave().await;
    bob.leave().await;
}

/// What a listener hears of `identity`'s audio once it is audible in `channels` channels:
/// [`STEREO_SPAN`] of its left and right channels (for one channel, the same twice). Frames
/// in another count (the track before a republish) are skipped.
async fn hear_in_channels(
    audio: &mut mpsc::Receiver<RemoteAudio>,
    identity: &str,
    channels: u8,
) -> (Vec<i16>, Vec<i16>) {
    let deadline = Instant::now() + AUDIO_TIMEOUT;
    let wanted = SAMPLE_RATE as usize * STEREO_SPAN.as_secs() as usize;
    let (mut left, mut right) = (Vec::with_capacity(wanted), Vec::with_capacity(wanted));
    let mut audible = false;
    while left.len() < wanted {
        let Ok(Some(frame)) = tokio::time::timeout_at(deadline, audio.recv()).await else {
            break;
        };
        if frame.identity != identity || frame.channels != channels {
            continue;
        }
        let step = usize::from(channels);
        left.extend(frame.samples.iter().step_by(step).copied());
        right.extend(frame.samples.iter().skip(step - 1).step_by(step).copied());
        if !audible {
            if left.len() < WINDOW {
                continue;
            }
            audible = rms(&left[..WINDOW]) > 500.0 || rms(&right[..WINDOW]) > 500.0;
            left.clear();
            right.clear();
        }
    }
    assert!(
        audible,
        "nothing audible of {identity} in {channels} channel(s)"
    );
    assert_eq!(left.len(), wanted, "less than {STEREO_SPAN:?} heard");
    (left, right)
}

/// #1562: a microphone published in stereo (stereo capture at 64 kbit/s or more, the
/// original's `forceStereo`) reaches a listener of the real server in two channels, each the
/// one it was sent; published again in mono it arrives in one channel, the two mixed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_stereo_microphone_arrives_in_stereo() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("stereo-mic");
    let alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let mut audio = bob.handle.remote_audio();
    bob.subscribe(ALICE, true);

    alice
        .handle
        .send(VoiceCommand::SetMicrophoneBitrate(96_000));
    alice.handle.send(VoiceCommand::SetMicrophoneStereo(true));
    alice.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    // What the capture gives in stereo: the left tone on the left, the right on the right.
    let _voice = {
        let handle = Arc::clone(&alice.handle);
        Feed(tokio::spawn(async move {
            let mut clock = tokio::time::interval(Duration::from_millis(10));
            let mut index = 0;
            loop {
                clock.tick().await;
                handle.push_microphone(&two_tone_frame(index), 2);
                index += 1;
            }
        }))
    };

    let (left, right) = hear_in_channels(&mut audio, ALICE, 2).await;
    let energy = |channel: &[i16]| (tone_share(channel, LEFT_HZ), tone_share(channel, RIGHT_HZ));
    let (left_own, left_other) = energy(&left);
    let (right_other, right_own) = energy(&right);
    eprintln!(
        "stereo microphone: left: {LEFT_HZ} Hz {left_own:.4}, {RIGHT_HZ} Hz {left_other:.4}; \
         right: {LEFT_HZ} Hz {right_other:.4}, {RIGHT_HZ} Hz {right_own:.4}"
    );
    assert!(
        left_own >= STEREO_SEPARATION * left_other,
        "the left channel is the left tone ({left_own:.4} vs {left_other:.4}): mixed down?"
    );
    assert!(
        right_own >= STEREO_SEPARATION * right_other,
        "the right channel is the right tone ({right_own:.4} vs {right_other:.4}): mixed down?"
    );

    // Back to one channel (the channel's bitrate went below 64 kbit/s): the listener, who
    // asked for Alice's microphone and not for a track, gets the new one, mixed down.
    alice
        .handle
        .send(VoiceCommand::SetMicrophoneBitrate(48_000));
    alice.handle.send(VoiceCommand::SetMicrophoneStereo(false));
    let (mono, _) = hear_in_channels(&mut audio, ALICE, 1).await;
    let (left_hz, right_hz) = (tone_share(&mono, LEFT_HZ), tone_share(&mono, RIGHT_HZ));
    eprintln!("mono microphone: {LEFT_HZ} Hz {left_hz:.4}, {RIGHT_HZ} Hz {right_hz:.4}");
    assert!(
        left_hz > 0.2 && right_hz > 0.2,
        "both tones in the one channel ({left_hz:.4}, {right_hz:.4})"
    );

    alice.leave().await;
    bob.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn republish_with_other_codec_reaches_viewer() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("republish");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let (encode, _) = alice.capabilities().await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let (_, decode) = bob.capabilities().await;
    let other = encode
        .iter()
        .map(|cap| cap.codec)
        .find(|codec| *codec != VideoCodec::Vp8 && decode.contains(codec))
        .expect("a second codec both ends have");

    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    let _feed = alice.share_pattern(640, 360);
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec: VideoCodec::Vp8,
        params: screen_params(640, 360, 1_500_000),
        with_audio: false,
    });
    let first = alice.local_track(TrackSource::ScreenShare).await;
    assert!(
        sees_pattern(&mut video, ALICE, Some(&first), VIDEO_TIMEOUT)
            .await
            .is_some(),
        "no pattern in VP8"
    );

    // Break before make: the old track goes, a new one comes, and the viewer, who asked
    // for Alice's screen share and not for a track, gets the new one without asking again.
    alice
        .handle
        .send(VoiceCommand::RepublishScreenShare { codec: other });
    alice
        .wait_for(
            VIDEO_TIMEOUT,
            |event| matches!(event, VoiceEvent::LocalTrackUnpublished { sid } if *sid == first),
        )
        .await;
    let second = alice.local_track(TrackSource::ScreenShare).await;
    assert_ne!(first, second);
    assert!(
        sees_pattern(&mut video, ALICE, Some(&second), VIDEO_TIMEOUT)
            .await
            .is_some(),
        "no pattern after the republish in {other:?}"
    );
    alice.encoder_reports(other).await;

    alice.leave().await;
    bob.leave().await;
}

/// Below the session: the room must not receive a screen share it unsubscribed from, as with
/// audio (`room_receives_only_subscribed_tracks`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn unsubscribe_stops_video_bytes() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room_name = unique_room("video-bytes");
    let mut alice = Peer::join(proxy.endpoint(), &room_name, ALICE).await;
    let _feed = alice.share_pattern(1280, 720);
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec: VideoCodec::Vp8,
        params: screen_params(1280, 720, 2_500_000),
        with_audio: false,
    });
    alice.local_track(TrackSource::ScreenShare).await;

    let mut room = LiveKitRoom::new();
    let mut events = tokio::time::timeout(
        CONNECT_TIMEOUT,
        room.connect(
            &proxy.endpoint(),
            &token(&room_name, BOB),
            RoomOptions::default(),
        ),
    )
    .await
    .expect("connect in time")
    .expect("connect");

    // The share is announced; nothing of it is received.
    let mut screen = None;
    let mut frames = 0;
    let deadline = Instant::now() + Duration::from_secs(3);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
        match event {
            RoomEvent::TrackPublished {
                identity,
                sid,
                source: TrackSource::ScreenShare,
            } if identity == ALICE => screen = Some(sid),
            RoomEvent::Video { .. } => frames += 1,
            _ => {}
        }
    }
    let sid = screen.expect("Alice's screen share was announced");
    assert_eq!(frames, 0, "video without a subscription");

    room.set_subscribed(ALICE, &sid, true)
        .await
        .expect("subscribe");
    let deadline = Instant::now() + VIDEO_TIMEOUT;
    let mut counted = 0;
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
        if let RoomEvent::Video {
            identity, frame, ..
        } = event
        {
            assert_eq!(identity, ALICE);
            assert_eq!((frame.width, frame.height), (1280, 720));
            if read_counter(&frame).is_some() {
                counted += 1;
            }
            if counted >= PATTERN_FRAMES {
                break;
            }
        }
    }
    assert!(
        counted >= PATTERN_FRAMES,
        "the room did not deliver the share"
    );
    let subscribed_rate = received_in_one_second(&room).await;
    eprintln!("received while subscribed: {subscribed_rate} bytes/s");

    room.set_subscribed(ALICE, &sid, false)
        .await
        .expect("unsubscribe");
    let settle = Instant::now() + Duration::from_secs(2);
    while let Ok(Some(_)) = tokio::time::timeout_at(settle, events.recv()).await {}
    let unsubscribed_rate = received_in_one_second(&room).await;
    eprintln!("received while unsubscribed: {unsubscribed_rate} bytes/s");
    assert!(
        subscribed_rate > MIN_VIDEO_BYTES_PER_SECOND,
        "{subscribed_rate} bytes/s is not a subscribed screen share"
    );
    assert!(
        unsubscribed_rate < subscribed_rate / 4,
        "the server kept sending the unsubscribed share: {unsubscribed_rate} bytes/s, \
         {subscribed_rate} bytes/s while subscribed"
    );
    let mut late = 0;
    let deadline = Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
        if matches!(event, RoomEvent::Video { .. }) {
            late += 1;
        }
    }
    assert_eq!(late, 0, "the room kept receiving an unsubscribed share");

    room.disconnect().await;
    alice.leave().await;
}

/// #125: `ParticipantJoined` comes when the newcomer can receive data (the SDK's "active"),
/// still before its tracks, and what is sent in answer to it reaches the newcomer within the
/// original's grace period.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn advert_reaches_newcomer_after_active() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("active");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;

    let endpoint = proxy.endpoint();
    let bob_room = room.clone();
    let joining = tokio::spawn(async move { Peer::join(endpoint, &bob_room, BOB).await });

    // Bob's arrival comes first, then his microphone; nothing of his before the arrival.
    let first = alice
        .wait_for(CONNECT_TIMEOUT, |event| match event {
            VoiceEvent::ParticipantJoined { identity }
            | VoiceEvent::TrackPublished { identity, .. }
            | VoiceEvent::Data { identity, .. } => identity == BOB,
            _ => false,
        })
        .await;
    assert_eq!(
        first,
        VoiceEvent::ParticipantJoined {
            identity: BOB.to_owned()
        }
    );
    let advertisement = SelectProtocol::voice_only("rtc_alice".to_owned()).encode();
    alice.handle.send(VoiceCommand::PublishData {
        topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
        payload: advertisement.clone(),
        reliable: true,
    });
    alice
        .wait_for(
            CONNECT_TIMEOUT,
            |event| matches!(event, VoiceEvent::TrackPublished { identity, .. } if identity == BOB),
        )
        .await;

    let mut bob = joining.await.expect("Bob's join");
    let received = bob
        .wait_for(ADVERT_GRACE, |event| {
            matches!(event, VoiceEvent::Data { .. })
        })
        .await;
    assert_eq!(
        received,
        VoiceEvent::Data {
            identity: ALICE.to_owned(),
            topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
            payload: advertisement,
        }
    );

    alice.leave().await;
    bob.leave().await;
}

/// What a viewer received of one share in [`MEASURE_SPAN`].
#[derive(Debug, Default)]
struct Received {
    frames: usize,
    readable: usize,
    distinct: usize,
    sizes: std::collections::BTreeSet<(u32, u32)>,
}

const MEASURE_SPAN: Duration = Duration::from_secs(5);

/// Counts `identity`'s frames on `sid` for [`MEASURE_SPAN`], from the first frame on.
async fn measure(video: &mut mpsc::Receiver<RemoteVideo>, identity: &str, sid: &str) -> Received {
    let mut received = Received::default();
    let mut counters = std::collections::BTreeSet::new();
    let mut deadline = Instant::now() + VIDEO_TIMEOUT;
    let mut started = false;
    while let Ok(Some(remote)) = tokio::time::timeout_at(deadline, video.recv()).await {
        if remote.identity != identity || remote.sid != sid {
            continue;
        }
        if !started {
            started = true;
            deadline = Instant::now() + MEASURE_SPAN;
        }
        received.frames += 1;
        received
            .sizes
            .insert((remote.frame.width, remote.frame.height));
        if let Some(counter) = read_counter(&remote.frame) {
            received.readable += 1;
            counters.insert(counter);
        }
    }
    received.distinct = counters.len();
    received
}

/// Measurement, not a check: what a viewer receives in [`MEASURE_SPAN`] of a 30 fps share,
/// per codec and scalability mode (the original publishes VP9 and AV1 as `L3T3_KEY`). Runs
/// only with `FLUXER_MEASURE=1` besides [`ENABLE_ENV`], so that `cargo xtask ci` skips it;
/// `MEASURE_CODECS` (e.g. `Vp9Av1`) narrows the codecs, `MEASURE_SOFTWARE=1` asks for the
/// software encoders and `LK_DISABLE_NVDEC=1` turns the NVIDIA decoders off:
///
/// ```text
/// FLUXER_LIVEKIT_TESTS=1 FLUXER_MEASURE=1 cargo test -p flaxative-voice --test livekit_interop \
///     -- --ignored --nocapture measure_screen_share_frames_per_codec
/// ```
///
/// Measured with NVENC/NVDEC on an RTX 5090 (#366), 1280x720, 5 s: every codec and mode
/// 150 of 150 frames with 150 distinct counters, except H.264 through NVDEC (152 frames,
/// only 72 distinct, "Decode Error occurred for picture N" ten times; November, before
/// #764) and VP9 `L3T3_KEY` (nothing: the SDK's libvpx encodes no frame with spatial
/// layers, also `L2T3_KEY` and `L3T3`; the client publishes VP9 as `L1T3` only). With the
/// NVDEC patch of #366 (`third_party/webrtc-sys/PATCHES.md`, each frame handed over in its
/// own decode call), H.264 and H.265 through NVDEC: 152 frames, 152 distinct.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; a measurement, run by hand"]
async fn measure_screen_share_frames_per_codec() {
    if !enabled() || std::env::var("FLUXER_MEASURE").is_err() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("measure");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let (encode, _) = alice.capabilities().await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let (_, decode) = bob.capabilities().await;
    eprintln!("encode {encode:?}, decode {decode:?}");
    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    let (width, height) = (1280, 720);
    let _feed = alice.share_pattern(width, height);
    let only = std::env::var("MEASURE_CODECS").ok();
    for cap in &encode {
        let codec = cap.codec;
        if !decode.contains(&codec) {
            continue;
        }
        if only
            .as_deref()
            .is_some_and(|only| !only.contains(&format!("{codec:?}")))
        {
            continue;
        }
        let modes: &[Option<&str>] = match codec {
            VideoCodec::Vp9 | VideoCodec::Av1 => &[None, Some("L1T3"), Some("L3T3_KEY")],
            _ => &[None],
        };
        for mode in modes {
            let mut params = screen_params(width, height, 2_500_000);
            params.scalability_mode = mode.map(str::to_owned);
            if std::env::var("MEASURE_SOFTWARE").is_ok() {
                params.backend = EncoderBackend::PreferSoftware;
            }
            alice.handle.send(VoiceCommand::PublishScreenShare {
                share: flaxative_core::voice::ShareId(1),
                codec,
                params,
                with_audio: false,
            });
            let sid = alice.local_track(TrackSource::ScreenShare).await;
            let received = measure(&mut video, ALICE, &sid).await;
            eprintln!("MEASURE {codec:?} {mode:?}: {received:?}");
            alice.handle.send(VoiceCommand::UnpublishScreenShare);
            alice
                .wait_for(VIDEO_TIMEOUT, |event| {
                    matches!(event, VoiceEvent::LocalTrackUnpublished { sid: gone } if *gone == sid)
                })
                .await;
        }
    }
    alice.leave().await;
    bob.leave().await;
}

// --- #589: every received frame is one picture ---------------------------------------------

/// What a viewer received of a [`SolidSequence`] share.
#[derive(Debug, Default)]
struct Consistency {
    frames: usize,
    unreadable: usize,
    inconsistent: usize,
    black_top: usize,
    sizes: std::collections::BTreeSet<(u32, u32)>,
    examples: Vec<String>,
}

/// Feeds a [`SolidSequence`] at `fps`, `width` × `height`, switching to `then` after
/// `switch_after` frames when given (a resized window), until the guard is dropped.
fn share_solid(
    peer: &Peer,
    (width, height): (u32, u32),
    fps: u32,
    then: Option<(u32, (u32, u32))>,
) -> Feed {
    let handle = Arc::clone(&peer.handle);
    Feed(tokio::spawn(async move {
        let mut clock = tokio::time::interval(Duration::from_secs(1) / fps);
        let mut number = 0u32;
        loop {
            clock.tick().await;
            let (w, h) = match then {
                Some((after, size)) if number >= after => size,
                _ => (width, height),
            };
            handle.push_video(
                SolidSequence {
                    width: w,
                    height: h,
                }
                .frame(number),
            );
            number += 1;
        }
    }))
}

/// Checks every frame of `identity`'s `sid` for `span`, from the first frame on.
async fn check_frames(
    video: &mut mpsc::Receiver<RemoteVideo>,
    identity: &str,
    sid: &str,
    span: Duration,
) -> Consistency {
    let mut seen = Consistency::default();
    let mut deadline = Instant::now() + VIDEO_TIMEOUT;
    let mut started = false;
    while let Ok(Some(remote)) = tokio::time::timeout_at(deadline, video.recv()).await {
        if remote.identity != identity || remote.sid != sid {
            continue;
        }
        if !started {
            started = true;
            deadline = Instant::now() + span;
        }
        seen.frames += 1;
        seen.sizes.insert((remote.frame.width, remote.frame.height));
        let Some(verdict) = check_sequence_frame(&remote.frame) else {
            seen.unreadable += 1;
            continue;
        };
        if verdict.black_top() {
            seen.black_top += 1;
        }
        if !verdict.consistent() {
            seen.inconsistent += 1;
            if seen.examples.len() < 5 {
                seen.examples.push(format!("{:?}", verdict.bands));
            }
        }
    }
    seen
}

/// One share of `codec` checked frame by frame: publishes, checks for `span`, unpublishes.
async fn share_and_check(
    alice: &mut Peer,
    video: &mut mpsc::Receiver<RemoteVideo>,
    codec: VideoCodec,
    params: EncodeParams,
    span: Duration,
) -> Consistency {
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec,
        params,
        with_audio: false,
    });
    let sid = alice.local_track(TrackSource::ScreenShare).await;
    let seen = check_frames(video, ALICE, &sid, span).await;
    alice.handle.send(VoiceCommand::UnpublishScreenShare);
    alice
        .wait_for(VIDEO_TIMEOUT, |event| {
            matches!(event, VoiceEvent::LocalTrackUnpublished { sid: gone } if *gone == sid)
        })
        .await;
    seen
}

/// #589: a viewer gets only whole pictures. The sender publishes a [`SolidSequence`] (frame
/// `n` one solid colour), and every frame the viewer's session delivers (what the runtime
/// puts on the `FrameBus`) must show one colour in all its bands and never a black top
/// strip, for every codec both sides have. A frame mixed from two pictures, a partly
/// written buffer or a partly decoded picture fails it.
///
/// With `FLUXER_MEASURE=1` it measures instead of checking (no assertion, more cases): 30
/// and 60 fps, 1080p, a size change mid-stream, `MEASURE_SPAN_S` seconds each (default 10);
/// `MEASURE_CASES` (e.g. `720p`) narrows the cases; `LK_DISABLE_NVDEC=1` turns the NVIDIA
/// decoders off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn received_screen_share_frames_are_whole_pictures() {
    if !enabled() {
        return;
    }
    let measuring = std::env::var("FLUXER_MEASURE").is_ok();
    let proxy = Proxy::start().await;
    let room = unique_room("consistency");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let (encode, _) = alice.capabilities().await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let (_, decode) = bob.capabilities().await;
    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    let codecs: Vec<VideoCodec> = encode
        .iter()
        .map(|cap| cap.codec)
        .filter(|codec| decode.contains(codec))
        .collect();
    eprintln!(
        "codecs {codecs:?}, NVDEC disabled: {}",
        std::env::var("LK_DISABLE_NVDEC").is_ok()
    );
    // (label, size, fps, size change)
    type Case = (&'static str, (u32, u32), u32, Option<(u32, (u32, u32))>);
    let cases: Vec<Case> = if measuring {
        vec![
            ("1080p30", (1920, 1080), 30, None),
            ("1080p60", (1920, 1080), 60, None),
            ("1080p30->720p", (1920, 1080), 30, Some((150, (1280, 720)))),
        ]
    } else {
        vec![("720p30", (1280, 720), 30, None)]
    };
    let span = if measuring {
        Duration::from_secs(
            std::env::var("MEASURE_SPAN_S")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(10),
        )
    } else {
        Duration::from_secs(3)
    };
    let mut failures = Vec::new();
    let only = std::env::var("MEASURE_CASES").ok();
    for (label, size, fps, then) in cases {
        if only.as_deref().is_some_and(|only| !label.contains(only)) {
            continue;
        }
        for &codec in &codecs {
            // A new feed per share, so that every codec sees the size change.
            let feed = share_solid(&alice, size, fps, then);
            let mut params = screen_params(size.0, size.1, 6_000_000);
            params.fps = fps;
            let seen = share_and_check(&mut alice, &mut video, codec, params, span).await;
            eprintln!(
                "CONSISTENCY {codec:?} {label}: frames={} unreadable={} inconsistent={} \
                 black_top={} sizes={:?} examples={:?}",
                seen.frames,
                seen.unreadable,
                seen.inconsistent,
                seen.black_top,
                seen.sizes,
                seen.examples
            );
            if seen.frames == 0 || seen.inconsistent > 0 || seen.black_top > 0 {
                failures.push(format!("{codec:?} {label}: {seen:?}"));
            }
            drop(feed);
        }
    }
    alice.leave().await;
    bob.leave().await;
    if !measuring {
        assert!(
            failures.is_empty(),
            "frames mixed from two pictures: {failures:#?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Camera (Camera spec §8.1; plan Camera 9)
// ---------------------------------------------------------------------------

/// How long a camera may take to show the pattern. Longer than [`VIDEO_TIMEOUT`]: the CI
/// runner encodes AV1 and VP9 with three spatial layers in software while the Windows job
/// builds beside it, and CI run 416 saw no AV1 picture within 20 s at 1280×720.
const CAMERA_TIMEOUT: Duration = Duration::from_secs(60);

/// The size the camera tests capture and encode at: the layers are the same as at 720p, and
/// the software encoders keep up on the runner.
const CAMERA_SIZE: (u32, u32) = (640, 360);

/// The camera's encoding in `codec` at [`CAMERA_SIZE`]@30 with the medium quality's bitrate
/// and the layers `flaxative_core::voice::camera::params` gives that codec.
fn camera_encode(codec: VideoCodec) -> flaxative_core::voice::camera::CameraEncode {
    use flaxative_core::voice::camera::params;
    let percent = match codec {
        VideoCodec::Vp9 => params::VP9_BITRATE_PERCENT,
        VideoCodec::Av1 => params::AV1_BITRATE_PERCENT,
        _ => 100,
    };
    flaxative_core::voice::camera::CameraEncode {
        width: CAMERA_SIZE.0,
        height: CAMERA_SIZE.1,
        fps: 30,
        max_bitrate: 1_700_000 / 100 * percent,
        layers: params::layers(codec),
    }
}

impl Peer {
    /// Feeds the camera look of the test pattern to the camera at 30 fps until the guard is
    /// dropped. No camera is opened.
    fn camera_pattern(&self, width: u32, height: u32) -> Feed {
        let handle = Arc::clone(&self.handle);
        Feed(tokio::spawn(async move {
            let pattern = TestPattern::camera(width, height);
            let mut clock = tokio::time::interval(Duration::from_secs(1) / 30);
            let mut number = 0;
            loop {
                clock.tick().await;
                handle.push_camera(pattern.frame(number));
                number += 1;
            }
        }))
    }

    fn publish_camera(&self, id: u64, codec: VideoCodec) {
        self.handle.send(VoiceCommand::PublishCamera {
            id: flaxative_core::voice::camera::CameraId(id),
            codec,
            encode: camera_encode(codec),
        });
    }

    async fn unpublished(&mut self, sid: &str) {
        self.wait_for(
            VIDEO_TIMEOUT,
            |event| matches!(event, VoiceEvent::LocalTrackUnpublished { sid: gone } if gone == sid),
        )
        .await;
    }
}

/// Reads `identity`'s frames of the track `sid` until [`PATTERN_FRAMES`] of them show the
/// pattern with rising counters, each carrying `source` and, for the camera look, not
/// mirrored; `false` if that did not happen within `within`.
async fn sees_source(
    video: &mut mpsc::Receiver<RemoteVideo>,
    identity: &str,
    sid: &str,
    source: TrackSource,
    within: Duration,
) -> bool {
    let deadline = Instant::now() + within;
    let mut last: Option<u32> = None;
    let mut rising = 0;
    loop {
        let Ok(Some(remote)) = tokio::time::timeout_at(deadline, video.recv()).await else {
            return false;
        };
        if remote.identity != identity || remote.sid != sid {
            continue;
        }
        assert_eq!(remote.source, source, "{sid}: frames carry their source");
        let mirrored = flaxative_video::pattern::is_mirrored(&remote.frame);
        if source == TrackSource::Camera {
            assert_ne!(mirrored, Some(true), "what is sent is never mirrored");
        } else {
            assert_eq!(mirrored, None, "a share's frame is not the camera look");
        }
        let Some(counter) = read_counter(&remote.frame) else {
            continue;
        };
        if last.is_some_and(|last| counter > last) {
            rising += 1;
        }
        last = Some(counter);
        if rising >= PATTERN_FRAMES {
            return true;
        }
    }
}

/// The camera's track reaches a viewer in every codec both sides have: published as source
/// `camera` with its layers (VP9 and AV1 in `L3T3_KEY`, the others simulcast), received
/// unmirrored, and gone once unpublished.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn camera_round_trip_per_codec() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("camera");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let (encode, _) = alice.capabilities().await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let (_, decode) = bob.capabilities().await;
    let codecs: Vec<VideoCodec> = encode
        .iter()
        .map(|cap| cap.codec)
        .filter(|codec| decode.contains(codec) && *codec != VideoCodec::H265)
        .collect();
    eprintln!("camera: trying {codecs:?}");
    assert!(codecs.contains(&VideoCodec::Vp8), "VP8 is always there");

    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::Camera, true);
    let _feed = alice.camera_pattern(CAMERA_SIZE.0, CAMERA_SIZE.1);
    for (n, codec) in codecs.into_iter().enumerate() {
        alice.publish_camera(n as u64 + 1, codec);
        let sid = alice.local_track(TrackSource::Camera).await;
        assert!(
            sees_source(&mut video, ALICE, &sid, TrackSource::Camera, CAMERA_TIMEOUT).await,
            "{codec:?}: the camera did not arrive"
        );
        alice.handle.send(VoiceCommand::UnpublishCamera);
        alice.unpublished(&sid).await;
        bob.wait_for(
            VIDEO_TIMEOUT,
            |event| matches!(event, VoiceEvent::TrackUnpublished { sid: gone, .. } if *gone == sid),
        )
        .await;
    }

    alice.leave().await;
    bob.leave().await;
}

/// The camera beside a screen share: each arrives on its own track with its own source, and
/// the share keeps arriving while the camera comes and goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn camera_beside_share() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("camera-share");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;

    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    bob.watch(ALICE, TrackSource::Camera, true);
    let _share = alice.share_pattern(640, 360);
    let _camera = alice.camera_pattern(640, 360);
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec: VideoCodec::Vp8,
        params: screen_params(640, 360, 1_500_000),
        with_audio: false,
    });
    let share = alice.local_track(TrackSource::ScreenShare).await;
    alice.publish_camera(1, VideoCodec::Vp8);
    let camera = alice.local_track(TrackSource::Camera).await;
    assert_ne!(share, camera);
    assert!(
        sees_source(
            &mut video,
            ALICE,
            &camera,
            TrackSource::Camera,
            VIDEO_TIMEOUT
        )
        .await,
        "the camera arrives beside the share"
    );
    assert!(
        sees_source(
            &mut video,
            ALICE,
            &share,
            TrackSource::ScreenShare,
            VIDEO_TIMEOUT
        )
        .await,
        "the share arrives beside the camera"
    );

    // The camera goes; the share keeps arriving on its track.
    alice.handle.send(VoiceCommand::UnpublishCamera);
    alice.unpublished(&camera).await;
    assert!(
        sees_source(
            &mut video,
            ALICE,
            &share,
            TrackSource::ScreenShare,
            VIDEO_TIMEOUT
        )
        .await,
        "the share outlives the camera"
    );

    // The camera comes back in VP9 beside it.
    alice.publish_camera(2, VideoCodec::Vp9);
    let camera = alice.local_track(TrackSource::Camera).await;
    assert!(
        sees_source(
            &mut video,
            ALICE,
            &camera,
            TrackSource::Camera,
            VIDEO_TIMEOUT
        )
        .await,
        "the camera comes back"
    );
    assert!(
        sees_source(
            &mut video,
            ALICE,
            &share,
            TrackSource::ScreenShare,
            VIDEO_TIMEOUT
        )
        .await,
        "and the share is still there"
    );

    alice.leave().await;
    bob.leave().await;
}

// ---------------------------------------------------------------------------
// #931: other people's voices go silent for the rest of the run
// ---------------------------------------------------------------------------

/// Alice waits for Bob's microphone, unmutes Bob, feeds Bob a tone and subscribes; `true` when
/// she hears it.
async fn hears_newcomer(
    alice: &mut Peer,
    bob: &Peer,
    audio: &mut mpsc::Receiver<RemoteAudio>,
) -> bool {
    alice
        .wait_for(
            CONNECT_TIMEOUT,
            |event| matches!(event, VoiceEvent::TrackPublished { identity, .. } if identity == BOB),
        )
        .await;
    bob.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    let _tone = bob.play_tone();
    alice.subscribe(BOB, true);
    hears_tone(audio, BOB, AUDIO_TIMEOUT).await
}

/// Leaves and joins `room` again on the same session, as the application does.
async fn rejoin(peer: &mut Peer, endpoint: Url, room: &str) {
    peer.handle.send(VoiceCommand::Disconnect);
    peer.wait_for(CONNECT_TIMEOUT, |event| {
        matches!(event, VoiceEvent::Disconnected { .. })
    })
    .await;
    peer.handle.send(VoiceCommand::Connect {
        url: endpoint,
        token: token(room, peer.identity),
        e2ee_key: None,
        max_bitrate: 64_000,
        stereo: false,
    });
    peer.wait_for(CONNECT_TIMEOUT, |event| {
        matches!(event, VoiceEvent::Connected)
    })
    .await;
}

/// #931, the reported sequence: alone in a channel (microphone fed, muted, as the
/// application does), then someone joins and speaks; then leave and join again on the same
/// session. Alice is alone for 3 s: how long plays no part (960 s, longer than the report's
/// 15 minutes, was tried by hand and is heard too); what silenced voices was leaving a room
/// in which nothing was received (`a_voice_is_heard_after_leaving_a_room_where_nothing_was_received`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_voice_is_heard_after_being_alone_and_after_rejoining() {
    if !enabled() {
        return;
    }
    let alone = Duration::from_secs(3);
    let proxy = Proxy::start().await;
    let room = unique_room("alone");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let _alice_mic = alice.play_tone();
    tokio::time::sleep(alone).await;

    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let mut audio = alice.handle.remote_audio();
    assert!(
        hears_newcomer(&mut alice, &bob, &mut audio).await,
        "after {alone:?} alone, Alice did not hear Bob"
    );
    let _tone = bob.play_tone();
    rejoin(&mut alice, proxy.endpoint(), &room).await;
    alice.subscribe(BOB, true);
    assert!(
        hears_tone(&mut audio, BOB, AUDIO_TIMEOUT).await,
        "after rejoining, Alice did not hear Bob"
    );
    alice.leave().await;
    bob.leave().await;
}

/// #931: what the session's watch and the room's first-frame check rely on. A subscribed
/// track hands out 10 ms every 10 ms even when its sender sends nothing at all, so a track
/// that hands out nothing means the audio device stopped pulling, not a quiet sender.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_subscribed_track_delivers_while_its_sender_sends_nothing() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("nofeed");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    alice
        .wait_for(
            CONNECT_TIMEOUT,
            |event| matches!(event, VoiceEvent::TrackPublished { identity, .. } if identity == BOB),
        )
        .await;
    let mut audio = alice.handle.remote_audio();
    // Unmuted, and never fed.
    bob.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    alice.subscribe(BOB, true);
    collect(&mut audio, Duration::from_secs(1)).await;
    let frames = collect(&mut audio, Duration::from_secs(2)).await;
    assert!(
        frames.len() >= 150,
        "{} frames in 2 s from a subscribed track whose sender sends nothing",
        frames.len()
    );
    alice.leave().await;
    bob.leave().await;
}

/// #931: voices come and go in one session for many calls, with unsubscribes and rejoins.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn voices_are_heard_across_many_calls_of_one_session() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("many");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let _alice_mic = alice.play_tone();
    let mut audio = alice.handle.remote_audio();
    for round in 0..6 {
        let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
        assert!(
            hears_newcomer(&mut alice, &bob, &mut audio).await,
            "round {round}: Alice did not hear Bob"
        );
        if round % 2 == 1 {
            let _tone = bob.play_tone();
            alice.subscribe(BOB, false);
            collect(&mut audio, Duration::from_millis(500)).await;
            alice.subscribe(BOB, true);
            assert!(
                hears_tone(&mut audio, BOB, AUDIO_TIMEOUT).await,
                "round {round}: not after subscribing again"
            );
        }
        bob.leave().await;
        collect(&mut audio, Duration::from_millis(500)).await;
        if round % 3 == 2 {
            rejoin(&mut alice, proxy.endpoint(), &room).await;
        }
    }
    alice.leave().await;
}

/// #931, the mitigation: once WebRTC handed a subscribed track no audio at all, the next join
/// makes the WebRTC runtime again (the old one released) and voices are heard with it. The
/// stop itself cannot be caused from outside libwebrtc, so the test says it happened.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_stalled_audio_device_makes_the_runtime_again_at_the_next_join() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("remake");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let mut audio = alice.handle.remote_audio();
    assert!(
        hears_newcomer(&mut alice, &bob, &mut audio).await,
        "no tone to begin with"
    );
    // Everyone else lets go of the runtime, as when the application is alone in a process.
    bob.leave().await;

    let before = livekit::rtc_engine::lk_runtime::LkRuntime::instance();
    let remade = flaxative_voice::webrtc_runtime_remade();
    flaxative_voice::webrtc_audio_stalled();
    rejoin(&mut alice, proxy.endpoint(), &room).await;
    assert_eq!(
        flaxative_voice::webrtc_runtime_remade(),
        remade + 1,
        "the runtime was not made again"
    );
    // A new factory although the old one is still held (here, by the test).
    let after = livekit::rtc_engine::lk_runtime::LkRuntime::instance();
    assert!(
        !Arc::ptr_eq(&before, &after),
        "the SDK handed out the old runtime"
    );
    drop(before);

    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    assert!(
        hears_newcomer(&mut alice, &bob, &mut audio).await,
        "Alice did not hear Bob with the new runtime"
    );
    alice.leave().await;
    bob.leave().await;
}

// #931, the cause: libwebrtc terminates the audio device when the factory's last peer
// connection goes (leaving a room in which nothing was received), and the published SDK
// never initialised it again, so no remote track of the process received audio after that.
// It shows only in a process where the receiver's session holds the only peer connections:
// any other session of the same process (every other test here) keeps the device alive.
// So the receiver runs in a process of its own: this test binary again, running
// `issue_931_receiver` only.

/// Set in the receiver's process: what it checks (`cause` or `recovery`).
const RECEIVER_931_ENV: &str = "FLUXER_931_RECEIVER";
/// Set in the receiver's process: the endpoint and the room where Bob speaks.
const RECEIVER_931_ENDPOINT_ENV: &str = "FLUXER_931_ENDPOINT";
const RECEIVER_931_ROOM_ENV: &str = "FLUXER_931_ROOM";
/// Printed by the receiver when it heard Bob, so that a run that ran nothing is no pass.
const RECEIVER_931_HEARD: &str = "issue-931-receiver: heard";

/// Bob speaks in a room; a process of its own (this binary, `issue_931_receiver`) joins a
/// room alone, leaves it, joins Bob's and listens. `true` when it heard Bob and passed its
/// checks.
async fn receiver_931_hears_bob(check: &str) -> bool {
    let proxy = Proxy::start().await;
    let room = unique_room(&format!("931-{check}"));
    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    bob.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    let _tone = bob.play_tone();

    let endpoint = proxy.endpoint().to_string();
    let check = check.to_owned();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args([
                "issue_931_receiver",
                "--exact",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(ENABLE_ENV, "1")
            .env(RECEIVER_931_ENV, check)
            .env(RECEIVER_931_ENDPOINT_ENV, endpoint)
            .env(RECEIVER_931_ROOM_ENV, &room)
            .output()
            .expect("the receiver's process")
    })
    .await
    .expect("the receiver's process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    eprintln!("--- the receiver's process ---\n{stdout}\n{stderr}\n---");
    bob.leave().await;
    output.status.success() && stdout.contains(RECEIVER_931_HEARD)
}

/// #931: the first voice after leaving a room in which nothing was received is heard,
/// without the in-call recovery: the audio device was initialised again at the next join.
/// Before the fix of the vendored `webrtc-sys`, the track received nothing at all (the
/// recovery then brought it back, which this test does not accept).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_voice_is_heard_after_leaving_a_room_where_nothing_was_received() {
    if !enabled() {
        return;
    }
    assert!(
        receiver_931_hears_bob("cause").await,
        "after leaving a room in which nothing was received, the next voice was not heard \
         as it arrived (see the receiver's output)"
    );
}

/// #931, the recovery: with the audio device terminated and not initialised again (the
/// published `webrtc-sys`, which a test switch restores), the subscribed track receives
/// nothing; the room starts the device again in the call, and the voice is heard without
/// leaving. Linux only: the switch is in the `webrtc-sys` only Linux builds depend on
/// directly; the code is the same on every platform.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_stalled_audio_device_is_started_again_in_the_call() {
    if !enabled() {
        return;
    }
    assert!(
        receiver_931_hears_bob("recovery").await,
        "the in-call recovery did not bring the voice back (see the receiver's output)"
    );
}

/// The receiver of the #931 tests, in a process of its own; does nothing unless
/// [`RECEIVER_931_ENV`] says what to check. One session, as the application: joins a room
/// alone, leaves, waits 2 s, joins Bob's room and subscribes to him.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "the receiver's process of the #931 tests; does nothing on its own"]
async fn issue_931_receiver() {
    let Ok(check) = std::env::var(RECEIVER_931_ENV) else {
        return;
    };
    let endpoint = Url::parse(&std::env::var(RECEIVER_931_ENDPOINT_ENV).expect("an endpoint"))
        .expect("the endpoint");
    let room = std::env::var(RECEIVER_931_ROOM_ENV).expect("a room");
    let recovery = check == "recovery";
    if recovery {
        #[cfg(target_os = "linux")]
        webrtc_sys::audio_device_controller::ffi::set_adm_init_restarts_devices(false);
        #[cfg(not(target_os = "linux"))]
        panic!("the recovery check needs the webrtc-sys switch (Linux)");
    }

    // Alone, then left: the factory's last peer connection goes.
    let mut alice = Peer::join(endpoint.clone(), &unique_room("931-alone"), ALICE).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    alice.handle.send(VoiceCommand::Disconnect);
    alice
        .wait_for(CONNECT_TIMEOUT, |event| {
            matches!(event, VoiceEvent::Disconnected { .. })
        })
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    let mut audio = alice.handle.remote_audio();
    alice.handle.send(VoiceCommand::Connect {
        url: endpoint,
        token: token(&room, ALICE),
        e2ee_key: None,
        max_bitrate: 64_000,
        stereo: false,
    });
    alice
        .wait_for(CONNECT_TIMEOUT, |event| {
            matches!(event, VoiceEvent::Connected)
        })
        .await;
    alice
        .wait_for(
            CONNECT_TIMEOUT,
            |event| matches!(event, VoiceEvent::TrackPublished { identity, .. } if identity == BOB),
        )
        .await;
    let subscribed = Instant::now();
    alice.subscribe(BOB, true);
    let heard = hears_tone(&mut audio, BOB, AUDIO_TIMEOUT).await;
    let heard_after_ms = subscribed.elapsed().as_millis();
    let restarted = flaxative_voice::webrtc_audio_device_restarted();
    println!(
        "issue-931-receiver: {check}: heard={heard} after {heard_after_ms} ms, \
         {restarted} restart(s) of the audio device"
    );
    assert!(heard, "Bob was not heard ({check})");
    if recovery {
        assert!(
            restarted >= 1,
            "heard without the recovery: the stall was not brought about"
        );
    } else {
        assert_eq!(
            restarted, 0,
            "heard only after the in-call recovery: the audio device had stopped"
        );
    }
    assert_eq!(
        flaxative_voice::webrtc_runtime_remade(),
        0,
        "the runtime was made again"
    );
    println!("{RECEIVER_931_HEARD} ({check})");
    alice.leave().await;
}

// ---------------------------------------------------------------------------
// Motion shares: a capture device as the stream (Capture card spec §4.4; plan Capture card 4)
// ---------------------------------------------------------------------------

/// The size and rate of a capture card's feed the motion tests publish: 1080p60.
const MOTION_SIZE: (u32, u32) = (1920, 1080);
const MOTION_FPS: u32 = 60;
/// How long the received rate is counted, once the pattern arrived.
const MOTION_SPAN: Duration = Duration::from_secs(3);
/// How many distinct pattern frames the feed cycles through: making a 1080p frame for every
/// tick would cost more than the encoder in a debug build.
const MOTION_FRAMES: u32 = 30;
/// `FLUXER_MOTION_MEASURE=1`: also run the comparison against a screencast share.
const MEASURE_ENV: &str = "FLUXER_MOTION_MEASURE";

/// The encoding of a device share of a 1080p60 feed as `flaxative_core::voice::stream::params`
/// gives it with the entitlement: 6 Mbit/s (the 1080p rung's floor at 60 FPS), `L1T3` for
/// the codecs that take a scalability mode, the balanced preference, and `motion`.
fn motion_params(motion: bool) -> EncodeParams {
    EncodeParams {
        width: MOTION_SIZE.0,
        height: MOTION_SIZE.1,
        fps: MOTION_FPS,
        max_bitrate: 6_000_000,
        degradation: if motion {
            Degradation::Balanced
        } else {
            Degradation::MaintainFramerate
        },
        scalability_mode: Some("L1T3".to_owned()),
        backend: EncoderBackend::Auto,
        encoder_gpu: None,
        motion,
    }
}

impl Peer {
    /// Feeds the test pattern at `width` × `height` to the screen share at `fps` until the
    /// guard is dropped, cycling through [`MOTION_FRAMES`] frames made beforehand, each
    /// stamped with its own time. Nothing is captured.
    fn share_pattern_at(&self, width: u32, height: u32, fps: u32) -> Feed {
        let handle = Arc::clone(&self.handle);
        let pattern = TestPattern::new(width, height);
        let frames: Vec<_> = (0..MOTION_FRAMES).map(|n| pattern.frame(n)).collect();
        Feed(tokio::spawn(async move {
            let mut clock = tokio::time::interval(Duration::from_secs(1) / fps);
            clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut number: u64 = 0;
            loop {
                clock.tick().await;
                let mut frame = frames[(number % u64::from(MOTION_FRAMES)) as usize].clone();
                frame.timestamp_us =
                    i64::try_from(number * 1_000_000 / u64::from(fps)).unwrap_or(i64::MAX);
                handle.push_video(frame);
                number += 1;
            }
        }))
    }
}

/// What a viewer received of one track in a span.
#[derive(Debug)]
struct MotionRate {
    frames: u32,
    fps: f64,
    /// The smallest and largest frame received (width × height).
    smallest: (u32, u32),
    largest: (u32, u32),
}

/// Counts `identity`'s frames of `sid` for `span`.
async fn received(
    video: &mut mpsc::Receiver<RemoteVideo>,
    identity: &str,
    sid: &str,
    span: Duration,
) -> MotionRate {
    let start = Instant::now();
    let deadline = start + span;
    let mut frames = 0_u32;
    let mut smallest = (u32::MAX, u32::MAX);
    let mut largest = (0, 0);
    while let Ok(Some(remote)) = tokio::time::timeout_at(deadline, video.recv()).await {
        if remote.identity != identity || remote.sid != sid {
            continue;
        }
        frames += 1;
        let size = (remote.frame.width, remote.frame.height);
        let area = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
        if area(size) < area(smallest) {
            smallest = size;
        }
        if area(size) > area(largest) {
            largest = size;
        }
    }
    MotionRate {
        frames,
        fps: f64::from(frames) / start.elapsed().as_secs_f64(),
        smallest,
        largest,
    }
}

/// The CPU time each thread of this process has used so far, in clock ticks, by thread name
/// (Linux; empty elsewhere). Both sessions run in this process: the encoder's threads are
/// told apart by their names.
fn thread_cpu() -> std::collections::HashMap<String, u64> {
    let mut by_name = std::collections::HashMap::new();
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return by_name;
    };
    for task in tasks.flatten() {
        let Ok(stat) = std::fs::read_to_string(task.path().join("stat")) else {
            continue;
        };
        // `pid (comm) state ...`: the name may hold spaces and parentheses.
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let name = stat[open + 1..close].to_owned();
        let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        // utime and stime are fields 14 and 15 of the line, 12 and 13 after `state`.
        let ticks: u64 = [11, 12]
            .iter()
            .filter_map(|&i| fields.get(i).and_then(|f| f.parse::<u64>().ok()))
            .sum();
        *by_name.entry(name).or_insert(0) += ticks;
    }
    by_name
}

/// The threads that used the most CPU between `before` and `after`, as percent of a core
/// over `span` (clock ticks are 1/100 s on Linux).
fn busiest(
    before: &std::collections::HashMap<String, u64>,
    after: &std::collections::HashMap<String, u64>,
    span: Duration,
) -> Vec<(String, f64)> {
    let mut used: Vec<(String, f64)> = after
        .iter()
        .map(|(name, ticks)| {
            let delta = ticks.saturating_sub(before.get(name).copied().unwrap_or(0));
            #[allow(clippy::cast_precision_loss)]
            let percent = delta as f64 / span.as_secs_f64();
            (name.clone(), percent)
        })
        .filter(|(_, percent)| *percent >= 1.0)
        .collect();
    used.sort_by(|a, b| b.1.total_cmp(&a.1));
    used.truncate(6);
    used
}

/// The quality limitations the room logged ("voice: screen share quality limitation"),
/// collected by a subscriber of this test binary's own.
mod limitations {
    use std::fmt::Write as _;
    use std::sync::{Mutex, OnceLock};

    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static INSTALLED: OnceLock<bool> = OnceLock::new();

    struct Collect;

    #[derive(Default)]
    struct Line(String);

    impl Visit for Line {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            let _ = write!(self.0, "{}={value:?} ", field.name());
        }
    }

    impl Subscriber for Collect {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.target().starts_with("flaxative_voice")
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            let mut line = Line::default();
            event.record(&mut line);
            if line.0.contains("quality limitation") {
                SEEN.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(line.0);
            }
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    /// Starts collecting (once per test binary); whether this binary's subscriber is the
    /// one in place.
    pub fn install() -> bool {
        *INSTALLED.get_or_init(|| tracing::subscriber::set_global_default(Collect).is_ok())
    }

    /// What was collected since the last call.
    pub fn take() -> Vec<String> {
        std::mem::take(
            &mut *SEEN
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

/// A participant that only looks at the room's publications, through the SDK directly: what
/// every client reads of a track (name, source, simulcast, codec).
struct Observer {
    room: livekit::Room,
    _events: mpsc::UnboundedReceiver<livekit::RoomEvent>,
}

impl Observer {
    async fn join(room: &str) -> Self {
        let server = server();
        let mut options = livekit::RoomOptions::default();
        options.auto_subscribe = false;
        let token = token(room, "user_1003_still-heron");
        let (room, events) = tokio::time::timeout(
            CONNECT_TIMEOUT,
            livekit::Room::connect(
                &server,
                secrecy::ExposeSecret::expose_secret(&token),
                options,
            ),
        )
        .await
        .expect("the observer connects in time")
        .expect("the observer connects");
        Self {
            room,
            _events: events,
        }
    }

    /// `identity`'s publication `sid`, once the observer knows of it: (name, source,
    /// simulcast, MIME type).
    async fn publication(
        &self,
        identity: &str,
        sid: &str,
    ) -> (String, livekit::track::TrackSource, bool, String) {
        let deadline = Instant::now() + VIDEO_TIMEOUT;
        loop {
            let found = self
                .room
                .remote_participants()
                .into_values()
                .filter(|participant| participant.identity().as_str() == identity)
                .flat_map(|participant| participant.track_publications().into_values())
                .find(|publication| publication.sid().as_str() == sid);
            if let Some(publication) = found {
                return (
                    publication.name(),
                    publication.source(),
                    publication.simulcasted(),
                    publication.mime_type(),
                );
            }
            assert!(
                Instant::now() < deadline,
                "the observer never saw {identity}'s {sid}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn leave(self) {
        let _ = self.room.close().await;
    }
}

/// The codecs Alice encodes and Bob decodes.
async fn shared_codecs(alice: &mut Peer, bob: &mut Peer) -> Vec<VideoCodec> {
    let (encode, _) = alice.capabilities().await;
    let (_, decode) = bob.capabilities().await;
    encode
        .iter()
        .map(|cap| cap.codec)
        .filter(|codec| decode.contains(codec))
        .collect()
}

/// One share of the 1080p60 pattern in `codec`, `motion` or not: published, seen by Bob as
/// a `screen_share` track with the pattern, its rate counted, the encoder's report and the
/// busiest threads printed, then unpublished. Returns what Bob received.
async fn share_and_measure(
    alice: &mut Peer,
    bob: &mut Peer,
    observer: &Observer,
    video: &mut mpsc::Receiver<RemoteVideo>,
    codec: VideoCodec,
    motion: bool,
) -> MotionRate {
    let label = if motion { "motion" } else { "screencast" };
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec,
        params: motion_params(motion),
        with_audio: false,
    });
    let sid = alice.local_track(TrackSource::ScreenShare).await;

    // What every client reads: the share's own name, source and layers.
    let (name, source, simulcast, mime) = observer.publication(ALICE, &sid).await;
    assert_eq!(name, "screen_share", "{codec:?} {label}: the track's name");
    assert_eq!(
        source,
        livekit::track::TrackSource::Screenshare,
        "{codec:?} {label}: published as a screen share"
    );
    assert!(!simulcast, "{codec:?} {label}: no simulcast");

    // Decodable: the pattern arrives with rising counters, as a screen share.
    assert!(
        sees_source(video, ALICE, &sid, TrackSource::ScreenShare, CAMERA_TIMEOUT).await,
        "{codec:?} {label}: the share did not arrive"
    );
    let _ = limitations::take();
    let cpu_before = thread_cpu();
    let got = received(video, ALICE, &sid, MOTION_SPAN).await;
    let cpu = busiest(&cpu_before, &thread_cpu(), MOTION_SPAN);
    let stats = alice.encoder_reports(codec).await;
    eprintln!(
        "motion-measure {codec:?} {label}: mime {mime}; received {} frames, {:.1} fps, \
         {}x{} to {}x{}; encoder {stats:?}; quality limitation {:?}; busiest threads \
         (% of a core) {cpu:?}",
        got.frames,
        got.fps,
        got.smallest.0,
        got.smallest.1,
        got.largest.0,
        got.largest.1,
        limitations::take()
    );
    assert!(got.frames > 0, "{codec:?} {label}: nothing received");

    alice.handle.send(VoiceCommand::UnpublishScreenShare);
    alice.unpublished(&sid).await;
    bob.wait_for(
        VIDEO_TIMEOUT,
        |event| matches!(event, VoiceEvent::TrackUnpublished { sid: gone, .. } if *gone == sid),
    )
    .await;
    got
}

/// A device share (`motion`, a source that is not a screencast) reaches a viewer in every
/// codec both sides have as an ordinary screen share: source `screen_share`, track name
/// `screen_share`, no simulcast, the pattern decodable. The rate received at 1080p60 is
/// printed (`motion-measure`): what the runner reaches is recorded in the camera spikes'
/// "Motion shares", not asserted, since a CI runner encodes AV1 and VP9 in software.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn motion_share_is_received_as_screen_share_track_per_codec() {
    if !enabled() {
        return;
    }
    limitations::install();
    let proxy = Proxy::start().await;
    let room = unique_room("motion");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let observer = Observer::join(&room).await;
    let codecs = shared_codecs(&mut alice, &mut bob).await;
    eprintln!("motion: trying {codecs:?}");
    assert!(codecs.contains(&VideoCodec::Vp8), "VP8 is always there");

    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    let _feed = alice.share_pattern_at(MOTION_SIZE.0, MOTION_SIZE.1, MOTION_FPS);
    for codec in codecs {
        share_and_measure(&mut alice, &mut bob, &observer, &mut video, codec, true).await;
    }

    observer.leave().await;
    alice.leave().await;
    bob.leave().await;
}

/// The measurement of the camera spikes' "Motion shares": per codec, the 1080p60 pattern as
/// a screencast share and as a motion share, one after the other in the same room. Only with
/// `FLUXER_MOTION_MEASURE=1` as well (not part of `cargo xtask ci`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server and FLUXER_MOTION_MEASURE=1"]
async fn motion_share_measured_against_a_screencast_share() {
    if !enabled() || !std::env::var(MEASURE_ENV).is_ok_and(|value| value == "1") {
        eprintln!("skipped: {MEASURE_ENV} is not 1");
        return;
    }
    limitations::install();
    let proxy = Proxy::start().await;
    let room = unique_room("motion-measure");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let mut bob = Peer::join(proxy.endpoint(), &room, BOB).await;
    let observer = Observer::join(&room).await;
    let codecs = shared_codecs(&mut alice, &mut bob).await;

    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    let _feed = alice.share_pattern_at(MOTION_SIZE.0, MOTION_SIZE.1, MOTION_FPS);
    for codec in codecs {
        for motion in [false, true] {
            share_and_measure(&mut alice, &mut bob, &observer, &mut video, codec, motion).await;
        }
    }

    observer.leave().await;
    alice.leave().await;
    bob.leave().await;
}

/// A device share beside the camera (a capture card and a webcam at once): each arrives on
/// its own track with its own source, and the share outlives the camera.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn motion_share_beside_camera() {
    if !enabled() {
        return;
    }
    let proxy = Proxy::start().await;
    let room = unique_room("motion-camera");
    let mut alice = Peer::join(proxy.endpoint(), &room, ALICE).await;
    let bob = Peer::join(proxy.endpoint(), &room, BOB).await;

    let mut video = bob.handle.remote_video();
    bob.watch(ALICE, TrackSource::ScreenShare, true);
    bob.watch(ALICE, TrackSource::Camera, true);
    let _share = alice.share_pattern_at(1280, 720, MOTION_FPS);
    let _camera = alice.camera_pattern(CAMERA_SIZE.0, CAMERA_SIZE.1);
    let mut params = motion_params(true);
    params.width = 1280;
    params.height = 720;
    params.max_bitrate = 4_500_000;
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec: VideoCodec::Vp8,
        params,
        with_audio: false,
    });
    let share = alice.local_track(TrackSource::ScreenShare).await;
    alice.publish_camera(1, VideoCodec::Vp8);
    let camera = alice.local_track(TrackSource::Camera).await;
    assert_ne!(share, camera);
    assert!(
        sees_source(
            &mut video,
            ALICE,
            &camera,
            TrackSource::Camera,
            CAMERA_TIMEOUT
        )
        .await,
        "the camera arrives beside the device share"
    );
    assert!(
        sees_source(
            &mut video,
            ALICE,
            &share,
            TrackSource::ScreenShare,
            CAMERA_TIMEOUT
        )
        .await,
        "the device share arrives beside the camera"
    );

    alice.handle.send(VoiceCommand::UnpublishCamera);
    alice.unpublished(&camera).await;
    assert!(
        sees_source(
            &mut video,
            ALICE,
            &share,
            TrackSource::ScreenShare,
            VIDEO_TIMEOUT
        )
        .await,
        "the device share outlives the camera"
    );

    alice.leave().await;
    bob.leave().await;
}

// ---------------------------------------------------------------------------
// Peer connections are closed before they are freed (#1572)
// ---------------------------------------------------------------------------

/// Whether every peer connection `recorded` holds is closed; the ones that are not, listed.
fn unclosed(recorded: &[peer_connection_audit::Recorded]) -> Vec<String> {
    recorded
        .iter()
        .map(|recorded| &recorded.peer_connection)
        .filter(|pc| pc.signaling_state() != SignalingState::Closed)
        .map(|pc| format!("{:?}/{:?}", pc.signaling_state(), pc.connection_state()))
        .collect()
}

/// Quitting right after clicking a voice channel (#1572): the session is closed while it
/// waits for the signalling server, and the publisher's peer connection, which the SDK makes
/// with its first offer before it signals, is closed by the time `close` returns. Dropped
/// unclosed, libwebrtc went on running it and called into its freed observer (SIGSEGV).
///
/// No server is needed: the "server" accepts the connection and never answers, which holds
/// the join exactly there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_while_joining_closes_the_peer_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url =
        Url::parse(&format!("ws://{}", listener.local_addr().expect("address"))).expect("URL");
    peer_connection_audit::record(true);
    let (sender, _events) = mpsc::channel(16);
    let handle = VoiceSession::spawn(LiveKitRoom::new(), sender);
    handle.send(VoiceCommand::Connect {
        url,
        token: SecretString::from("token".to_owned()),
        e2ee_key: None,
        max_bitrate: 64_000,
        stereo: false,
    });
    // Once the server has the connection, the peer connection and its offer exist.
    let _connection = tokio::time::timeout(CONNECT_TIMEOUT, listener.accept())
        .await
        .expect("the join reached the server")
        .expect("accept");
    tokio::time::timeout(CONNECT_TIMEOUT, handle.close())
        .await
        .expect("close returned");
    peer_connection_audit::record(false);

    let recorded = peer_connection_audit::take();
    assert!(!recorded.is_empty(), "the join made no peer connection");
    assert!(
        recorded
            .iter()
            .all(peer_connection_audit::Recorded::transport_dropped)
    );
    assert_eq!(unclosed(&recorded), Vec::<String>::new());
}

/// A join cancelled at any point (#1572): before signalling, while signalling, while the
/// peer connection connects, while the microphone is published. The room is then left as
/// the session leaves it, and every peer connection made is closed once that returns. A leave
/// cancelled halfway (a quit that does not wait for it, or a leave that timed out) closes
/// them too.
///
/// The points are spread over a whole join measured first; the windows that matter take most
/// of it on a local server, so several points land in each (where one lands depends on the
/// machine's timing: this is the strongest check short of a hook in the SDK's join).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server; run by `cargo xtask ci` when FLUXER_LIVEKIT_TESTS=1"]
async fn a_cancelled_join_or_leave_closes_the_peer_connections() {
    if !enabled() {
        return;
    }
    const POINTS: u32 = 16;
    let proxy = Proxy::start().await;
    let room_name = unique_room("cancelled-join");

    // How long a whole join takes here, once the WebRTC runtime is made (the first join
    // makes it).
    let mut whole = Duration::ZERO;
    for _ in 0..2 {
        let mut room = LiveKitRoom::new();
        let started = Instant::now();
        tokio::time::timeout(
            CONNECT_TIMEOUT,
            room.connect(
                &proxy.endpoint(),
                &token(&room_name, ALICE),
                RoomOptions::default(),
            ),
        )
        .await
        .expect("connect in time")
        .expect("connect");
        whole = started.elapsed();
        room.disconnect().await;
    }

    peer_connection_audit::record(true);
    let mut joined = 0;
    for point in 0..POINTS {
        let mut room = LiveKitRoom::new();
        let (endpoint, token) = (proxy.endpoint(), token(&room_name, BOB));
        let joining = room.connect(&endpoint, &token, RoomOptions::default());
        if let Ok(result) = tokio::time::timeout(whole * point / POINTS, joining).await {
            result.expect("connect");
            joined += 1;
        }
        // As the session does after a cancelled attempt (a join that got as far as the
        // microphone is left; one that did not has nothing to leave).
        room.disconnect().await;
        let recorded = peer_connection_audit::take();
        assert_eq!(
            unclosed(&recorded),
            Vec::<String>::new(),
            "cancelled at {:?} of {whole:?}",
            whole * point / POINTS
        );
    }
    assert!(
        joined < POINTS,
        "no join was cancelled (each took {whole:?})"
    );

    // Cancelled while the peer connection connects: the SDK's session is made and the join
    // waits for ICE and DTLS (a window of a few milliseconds here), retried until it lands
    // there.
    let mut landed = 0;
    for _ in 0..10 {
        let mut room = LiveKitRoom::new();
        let (endpoint, token) = (proxy.endpoint(), token(&room_name, BOB));
        let joining = room.connect(&endpoint, &token, RoomOptions::default());
        let connecting = async {
            while !peer_connection_audit::peek(|recorded| {
                recorded.iter().any(|recorded| {
                    recorded.peer_connection.connection_state() == PeerConnectionState::Connecting
                })
            }) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::select! {
            result = joining => {
                result.expect("connect");
            }
            () = connecting => landed += 1,
        }
        room.disconnect().await;
        let recorded = peer_connection_audit::take();
        assert_eq!(unclosed(&recorded), Vec::<String>::new());
        if landed > 0 {
            break;
        }
    }
    assert!(landed > 0, "no join was cancelled while connecting");

    // A leave given up on after its first step: the connections are closed all the same.
    let mut room = LiveKitRoom::new();
    tokio::time::timeout(
        CONNECT_TIMEOUT,
        room.connect(
            &proxy.endpoint(),
            &token(&room_name, BOB),
            RoomOptions::default(),
        ),
    )
    .await
    .expect("connect in time")
    .expect("connect");
    let _ = tokio::time::timeout(Duration::ZERO, room.disconnect()).await;
    let recorded = peer_connection_audit::take();
    peer_connection_audit::record(false);
    assert!(!recorded.is_empty(), "the join made no peer connection");
    assert_eq!(unclosed(&recorded), Vec::<String>::new());
}
