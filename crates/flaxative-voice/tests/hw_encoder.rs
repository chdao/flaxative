//! Linux hardware encoding against a real `livekit-server` and a real VAAPI device (Screen
//! share spec §7.2, §13 "Hardware"; plan Screen share 18).
//!
//! Not part of `cargo xtask ci`: these tests need a GPU whose VAAPI driver encodes H.264, a
//! build of `webrtc-sys` that found libva's headers (the CI images and the release build
//! install `libva-dev`), and a local server in dev mode. They are `#[ignore]`d and do nothing
//! unless `FLUXER_HW_ENCODER_TESTS=1`. By hand:
//!
//! ```text
//! tools/livekit-test-server.sh &
//! env -u LIBVA_DRIVER_NAME FLUXER_HW_ENCODER_TESTS=1 \
//!     cargo test -p flaxative-voice --test hw_encoder -- --ignored --nocapture --test-threads=1
//! ```
//!
//! `LIBVA_DRIVER_NAME` set to a driver that cannot encode, such as `nvidia`, no longer hides
//! VAAPI: each render node is tried with its kernel driver's VA driver too (#857). The H.264
//! shares are published on the first GPU whose encoder is VAAPI (the "Encoding GPU" setting),
//! so a machine with NVENC too still tests VAAPI; `vaapi_encodes_1080p60_on_every_vaapi_gpu`
//! encodes 1920x1080 at 60 fps on each such GPU. `vaapi_against_software_cost` prints the
//! table of spikes §5; `FLUXER_HW_NOISE_BITS` (0–8, default 2) sets how hard its content is
//! to encode. Tokens are
//! minted with the key pair of `support/livekit_server.rs` (`FLUXER_LIVEKIT_KEY` and
//! `FLUXER_LIVEKIT_SECRET`, else the dev pair); `cargo xtask livekit-server -- <command>` runs
//! the tests against a server of their own.

#[path = "support/livekit_server.rs"]
mod livekit_server;

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::voice::{
    CodecCap, Degradation, EncodeParams, EncoderBackend, TrackSource, VideoCodec, VoiceCommand,
    VoiceEvent,
};
use flaxative_video::pattern::{TestPattern, read_counter};
use flaxative_voice::{RemoteVideo, VoiceHandle, VoiceSession};
use livekit_api::access_token::VideoGrants;
use secrecy::SecretString;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use url::Url;

const ENABLE_ENV: &str = "FLUXER_HW_ENCODER_TESTS";

const ALICE: &str = "user_1001_quiet-otter";
const BOB: &str = "user_1002_brave-finch";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// VAAPI takes up to about 1.2 s to start (spikes §1.4); the first statistics come 2 s later.
const VIDEO_TIMEOUT: Duration = Duration::from_secs(20);
/// Frames with rising pattern counters that prove the stream decodes.
const PATTERN_FRAMES: u32 = 10;

/// The SDK's name for its VAAPI encoder in the sender statistics (spikes §1.4).
const VAAPI_IMPLEMENTATION: &str = "VAAPI";

/// Whether the hardware tests are asked for; says so when they are not.
fn enabled() -> bool {
    let enabled = std::env::var(ENABLE_ENV).is_ok_and(|value| value == "1");
    if !enabled {
        eprintln!("skipped: {ENABLE_ENV} is not 1");
    }
    enabled
}

fn server() -> Url {
    let server = livekit_server::server();
    Url::parse(&server).expect("the test server's URL")
}

/// A room name no other test (or earlier run against the same server) uses.
fn unique_room(test: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("fluxer-hw-{test}-{}-{nanos}", std::process::id())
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

/// One session in a room.
struct Peer {
    identity: &'static str,
    handle: Arc<VoiceHandle>,
    events: mpsc::Receiver<VoiceEvent>,
}

impl Peer {
    /// Starts a session and joins `room`; `Connected` is consumed.
    async fn join(room: &str, identity: &'static str) -> Self {
        let (sender, events) = mpsc::channel(256);
        let handle = Arc::new(VoiceSession::livekit(sender));
        handle.send(VoiceCommand::Connect {
            url: server(),
            token: token(room, identity),
            e2ee_key: None,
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

    /// What this session can encode, from its `CodecCapabilities`.
    async fn encodable(&mut self) -> Vec<CodecCap> {
        match self
            .wait_for(CONNECT_TIMEOUT, |event| {
                matches!(event, VoiceEvent::CodecCapabilities { .. })
            })
            .await
        {
            VoiceEvent::CodecCapabilities { encode, .. } => encode,
            _ => unreachable!(),
        }
    }

    /// Feeds the test pattern to the screen share at 30 fps until the guard is dropped.
    fn share_pattern(&self, width: u32, height: u32) -> Feed {
        self.share_pattern_at(width, height, 30)
    }

    /// Feeds the test pattern at `fps` until the guard is dropped.
    fn share_pattern_at(&self, width: u32, height: u32, fps: u32) -> Feed {
        let handle = Arc::clone(&self.handle);
        Feed(tokio::spawn(async move {
            let pattern = TestPattern::new(width, height);
            let mut clock = tokio::time::interval(Duration::from_secs(1) / fps);
            let mut number = 0;
            loop {
                clock.tick().await;
                handle.push_video(pattern.frame(number));
                number += 1;
            }
        }))
    }

    /// Publishes the screen share in H.264 with `backend` and returns its sid.
    async fn publish_h264(&mut self, backend: EncoderBackend) -> String {
        self.publish_h264_on(backend, vaapi_gpu(), (1280, 720, 30))
            .await
    }

    /// Publishes the screen share in H.264 with `backend` on GPU `gpu` (the "Encoding GPU"
    /// setting, #857) at `(width, height, fps)` and returns its sid.
    async fn publish_h264_on(
        &mut self,
        backend: EncoderBackend,
        gpu: Option<String>,
        (width, height, fps): (u32, u32, u32),
    ) -> String {
        self.handle.send(VoiceCommand::PublishScreenShare {
            share: flaxative_core::voice::ShareId(1),
            codec: VideoCodec::H264,
            params: EncodeParams {
                width,
                height,
                fps,
                max_bitrate: 6_000_000,
                degradation: Degradation::MaintainResolution,
                scalability_mode: None,
                backend,
                encoder_gpu: gpu,
                motion: false,
            },
            with_audio: false,
        });
        match self
            .wait_for(VIDEO_TIMEOUT, |event| {
                matches!(
                    event,
                    VoiceEvent::LocalTrackPublished {
                        source: TrackSource::ScreenShare,
                        ..
                    }
                )
            })
            .await
        {
            VoiceEvent::LocalTrackPublished { sid, .. } => sid,
            _ => unreachable!(),
        }
    }

    /// The first H.264 encoder report with frames in it: `(implementation, hardware)`.
    async fn h264_encoder(&mut self) -> (String, bool) {
        match self
            .wait_for(VIDEO_TIMEOUT, |event| {
                matches!(event, VoiceEvent::EncoderStats { codec: VideoCodec::H264, fps, .. } if *fps > 0.0)
            })
            .await
        {
            VoiceEvent::EncoderStats {
                implementation,
                hardware,
                fps,
                bitrate,
                ..
            } => {
                eprintln!("{implementation} hardware={hardware} {fps:.1} fps {bitrate} bit/s");
                (implementation, hardware)
            }
            _ => unreachable!(),
        }
    }

    async fn unpublish(&mut self, sid: &str) {
        self.handle.send(VoiceCommand::UnpublishScreenShare);
        self.wait_for(
            VIDEO_TIMEOUT,
            |event| matches!(event, VoiceEvent::LocalTrackUnpublished { sid: gone } if gone == sid),
        )
        .await;
    }

    async fn leave(mut self) {
        self.handle.send(VoiceCommand::Disconnect);
        self.wait_for(CONNECT_TIMEOUT, |event| {
            matches!(event, VoiceEvent::Disconnected { .. })
        })
        .await;
    }
}

/// The first GPU whose encoder is VAAPI (#857): on a machine with an NVIDIA GPU too, the
/// automatic order may start with NVENC.
fn vaapi_gpu() -> Option<String> {
    flaxative_voice::gpu::encoder_gpus()
        .into_iter()
        .find(|gpu| gpu.encoder.as_deref() == Some("vaapi"))
        .map(|gpu| gpu.id)
}

/// A guard that stops a feeding task when dropped.
struct Feed(JoinHandle<()>);

impl Drop for Feed {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Whether [`PATTERN_FRAMES`] frames of `identity` on `sid` show the pattern with rising
/// counters within `within`.
async fn sees_pattern(
    video: &mut mpsc::Receiver<RemoteVideo>,
    identity: &str,
    sid: &str,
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

/// VAAPI is reported as a hardware H.264 encoder, "Prefer hardware" publishes through it and
/// a viewer decodes the stream; "Prefer software" on the same machine uses OpenH264.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a VAAPI H.264 encoder and a local livekit-server; FLUXER_HW_ENCODER_TESTS=1"]
async fn vaapi_reports_hardware_and_publishes() {
    if !enabled() {
        return;
    }
    let room = unique_room("vaapi");
    let mut alice = Peer::join(&room, ALICE).await;
    let encodable = alice.encodable().await;
    eprintln!("encodable: {encodable:?}");
    assert!(
        encodable.contains(&CodecCap {
            codec: VideoCodec::H264,
            hardware: true,
        }),
        "no hardware H.264 encoder reported: is libva-dev installed at build time? \
         {encodable:?}"
    );

    let bob = Peer::join(&room, BOB).await;
    let mut video = bob.handle.remote_video();
    bob.handle.send(VoiceCommand::SetSubscribed {
        identity: ALICE.to_owned(),
        source: TrackSource::ScreenShare,
        subscribed: true,
    });
    let _feed = alice.share_pattern(1280, 720);

    let sid = alice.publish_h264(EncoderBackend::PreferHardware).await;
    assert!(
        sees_pattern(&mut video, ALICE, &sid, VIDEO_TIMEOUT).await,
        "the viewer did not decode the hardware-encoded pattern"
    );
    let (implementation, hardware) = alice.h264_encoder().await;
    assert!(
        hardware,
        "Prefer hardware: {implementation} is not hardware"
    );
    assert!(
        implementation.contains(VAAPI_IMPLEMENTATION),
        "Prefer hardware: encoder {implementation}"
    );
    alice.unpublish(&sid).await;

    // "Encoder path" is honoured the other way too.
    let sid = alice.publish_h264(EncoderBackend::PreferSoftware).await;
    assert!(
        sees_pattern(&mut video, ALICE, &sid, VIDEO_TIMEOUT).await,
        "the viewer did not decode the software-encoded pattern"
    );
    let (implementation, hardware) = alice.h264_encoder().await;
    assert!(!hardware, "Prefer software: {implementation} is hardware");
    assert!(
        !implementation.contains(VAAPI_IMPLEMENTATION),
        "Prefer software: encoder {implementation}"
    );
    alice.unpublish(&sid).await;

    alice.leave().await;
    bob.leave().await;
}

/// #857: every GPU whose encoder is VAAPI encodes H.264 at 1920x1080 and 60 fps (level 4.2,
/// which the VAAPI encoder used to announce as 4.1) for a viewer who decodes it, picked the
/// way the "Encoding GPU" setting picks it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a VAAPI H.264 encoder and a local livekit-server; FLUXER_HW_ENCODER_TESTS=1"]
async fn vaapi_encodes_1080p60_on_every_vaapi_gpu() {
    if !enabled() {
        return;
    }
    let gpus: Vec<_> = flaxative_voice::gpu::encoder_gpus()
        .into_iter()
        .filter(|gpu| gpu.encoder.as_deref() == Some("vaapi"))
        .collect();
    assert!(!gpus.is_empty(), "no GPU with a VAAPI H.264 encoder");
    let room = unique_room("vaapi-1080p60");
    let alice = Peer::join(&room, ALICE).await;
    let bob = Peer::join(&room, BOB).await;
    let mut video = bob.handle.remote_video();
    bob.handle.send(VoiceCommand::SetSubscribed {
        identity: ALICE.to_owned(),
        source: TrackSource::ScreenShare,
        subscribed: true,
    });
    let mut alice = alice;
    let _feed = alice.share_pattern_at(1920, 1080, 60);
    for gpu in gpus {
        eprintln!("{} ({}): {}", gpu.name, gpu.kind.word(), gpu.id);
        let sid = alice
            .publish_h264_on(EncoderBackend::Auto, Some(gpu.id.clone()), (1920, 1080, 60))
            .await;
        assert!(
            sees_pattern(&mut video, ALICE, &sid, VIDEO_TIMEOUT).await,
            "{}: the viewer did not decode the pattern",
            gpu.name
        );
        let (implementation, hardware) = alice.h264_encoder().await;
        assert!(
            hardware && implementation.contains(VAAPI_IMPLEMENTATION),
            "{}: encoder {implementation}",
            gpu.name
        );
        alice.unpublish(&sid).await;
    }
    alice.leave().await;
    bob.leave().await;
}

// ---------------------------------------------------------------------------
// Cost and quality (spikes §5)
// ---------------------------------------------------------------------------

/// Distinct frames fed in a loop, made before the measurement so that making them costs
/// nothing while it runs.
const POOL: u32 = 60;
/// Bits of noise added to the bars, so that the encoders have something to do: 0–8 from
/// `FLUXER_HW_NOISE_BITS`, default 2 (as the main table of spikes §1.4).
const NOISE_ENV: &str = "FLUXER_HW_NOISE_BITS";
const DEFAULT_NOISE_BITS: u32 = 2;

fn noise_bits() -> u32 {
    std::env::var(NOISE_ENV)
        .ok()
        .and_then(|bits| bits.parse().ok())
        .unwrap_or(DEFAULT_NOISE_BITS)
        .min(8)
}
/// How long a stream settles before it is measured, and how long it is measured.
const SETTLE: Duration = Duration::from_secs(3);
const MEASURE: Duration = Duration::from_secs(5);
/// Received frames kept to compare with what was sent.
const KEPT: usize = 30;
/// The clock of `/proc/self/stat`.
const CLOCK_TICKS: f64 = 100.0;

/// [`TestPattern`] frame `n` with deterministic noise in the bars (the counter row stays
/// clean, so it still reads back).
fn noisy_frame(pattern: &TestPattern, n: u32, bits: u32) -> flaxative_video::VideoFrame {
    let mut frame = pattern.frame(n);
    let (width, height) = (frame.width, frame.height);
    if let flaxative_video::FrameData::I420 { y, .. } = &mut frame.data {
        let mut plane = y.to_vec();
        let strip = (height / 4).max(1) as usize;
        let mut state = 0x9E37_79B9_u32 ^ n.wrapping_mul(0x85EB_CA6B);
        for value in &mut plane[strip * width as usize..] {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *value = value.saturating_add((state & ((1_u32 << bits) - 1)) as u8);
        }
        *y = plane.into();
    }
    frame
}

/// User + system time of this process, in seconds.
fn process_cpu() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // The fields after the command name, which is in parentheses and may hold spaces.
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .map(|(_, rest)| rest.split_whitespace().collect())
        .unwrap_or_default();
    // utime and stime are fields 14 and 15, i.e. 11 and 12 after the state field (3).
    let ticks = |index: usize| fields.get(index).and_then(|f| f.parse::<f64>().ok());
    (ticks(11).unwrap_or(0.0) + ticks(12).unwrap_or(0.0)) / CLOCK_TICKS
}

/// Peak signal-to-noise ratio of the luma below the counter row, in dB.
fn psnr_y(
    sent: &flaxative_video::VideoFrame,
    received: &flaxative_video::VideoFrame,
) -> Option<f64> {
    use flaxative_video::FrameData;
    if (sent.width, sent.height) != (received.width, received.height) {
        return None;
    }
    let (
        FrameData::I420 {
            y: a, strides: sa, ..
        },
        FrameData::I420 {
            y: b, strides: sb, ..
        },
    ) = (&sent.data, &received.data)
    else {
        return None;
    };
    let strip = (sent.height / 4).max(1);
    let mut squared = 0.0_f64;
    let mut count = 0.0_f64;
    for row in strip..sent.height {
        let ra = &a[(row * sa[0]) as usize..][..sent.width as usize];
        let rb = &b[(row * sb[0]) as usize..][..sent.width as usize];
        for (x, y) in ra.iter().zip(rb) {
            let d = f64::from(*x) - f64::from(*y);
            squared += d * d;
            count += 1.0;
        }
    }
    let mse = squared / count.max(1.0);
    Some(if mse == 0.0 {
        99.0
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    })
}

/// One row of the table in spikes §5.
#[derive(Debug)]
struct Cost {
    encoder: String,
    hardware: bool,
    encoder_fps: f32,
    bitrate: u32,
    decoded_fps: f64,
    cpu_ms_per_s: f64,
    psnr: Option<f64>,
}

/// What the process costs while `alice` sends `codec` with `backend` at 1080p and `fps`, and
/// what `video` (the viewer's) receives.
async fn measure(
    alice: &mut Peer,
    video: &mut mpsc::Receiver<RemoteVideo>,
    pool: &Arc<Vec<flaxative_video::VideoFrame>>,
    codec: VideoCodec,
    backend: EncoderBackend,
    fps: u32,
) -> Cost {
    let feed = {
        let handle = Arc::clone(&alice.handle);
        let pool = Arc::clone(pool);
        Feed(tokio::spawn(async move {
            let mut clock = tokio::time::interval(Duration::from_secs(1) / fps);
            let mut number = 0_usize;
            loop {
                clock.tick().await;
                handle.push_video(pool[number % pool.len()].clone());
                number += 1;
            }
        }))
    };
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec,
        params: EncodeParams {
            width: 1920,
            height: 1080,
            fps,
            // The original's floors for 1080p (spec §3.3).
            max_bitrate: if fps >= 60 { 6_000_000 } else { 4_500_000 },
            degradation: Degradation::MaintainResolution,
            scalability_mode: None,
            backend,
            encoder_gpu: None,
            motion: false,
        },
        with_audio: false,
    });
    let sid = match alice
        .wait_for(VIDEO_TIMEOUT, |event| {
            matches!(
                event,
                VoiceEvent::LocalTrackPublished {
                    source: TrackSource::ScreenShare,
                    ..
                }
            )
        })
        .await
    {
        VoiceEvent::LocalTrackPublished { sid, .. } => sid,
        _ => unreachable!(),
    };
    assert!(
        sees_pattern(video, ALICE, &sid, VIDEO_TIMEOUT).await,
        "{codec:?}/{backend:?}: no pattern"
    );
    let settled = Instant::now() + SETTLE;
    while let Ok(Some(_)) = tokio::time::timeout_at(settled, video.recv()).await {}

    let cpu_before = process_cpu();
    let started = Instant::now();
    let deadline = started + MEASURE;
    let mut decoded = 0_u32;
    let mut kept = Vec::new();
    while let Ok(Some(remote)) = tokio::time::timeout_at(deadline, video.recv()).await {
        if remote.sid != sid {
            continue;
        }
        decoded += 1;
        if kept.len() < KEPT && decoded.is_multiple_of(5) {
            kept.push(remote.frame);
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    let cpu_ms_per_s = (process_cpu() - cpu_before) * 1000.0 / seconds;

    // The last report of the window: the queue also holds those of the first seconds.
    let mut stats = None;
    while let Ok(event) = alice.events.try_recv() {
        if matches!(event, VoiceEvent::EncoderStats { .. }) {
            stats = Some(event);
        }
    }
    let stats = match stats {
        Some(stats) => stats,
        None => {
            alice
                .wait_for(VIDEO_TIMEOUT, |event| {
                    matches!(event, VoiceEvent::EncoderStats { .. })
                })
                .await
        }
    };
    drop(feed);
    let VoiceEvent::EncoderStats {
        implementation,
        hardware,
        fps: encoder_fps,
        bitrate,
        ..
    } = stats
    else {
        unreachable!()
    };
    alice.unpublish(&sid).await;

    let scores: Vec<f64> = kept
        .iter()
        .filter_map(|frame| {
            let counter = read_counter(frame)?;
            psnr_y(pool.get(counter as usize)?, frame)
        })
        .collect();
    let psnr = (!scores.is_empty()).then(|| scores.iter().sum::<f64>() / scores.len() as f64);
    Cost {
        encoder: implementation,
        hardware,
        encoder_fps,
        bitrate,
        decoded_fps: f64::from(decoded) / seconds,
        cpu_ms_per_s,
        psnr,
    }
}

/// The table of spikes §5: CPU and quality of VAAPI H.264 against the software encoders the
/// client would otherwise use, at 1080p30 and 1080p60. Prints it; asserts only that each
/// stream arrived.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a VAAPI H.264 encoder and a local livekit-server; FLUXER_HW_ENCODER_TESTS=1"]
async fn vaapi_against_software_cost() {
    if !enabled() {
        return;
    }
    let pattern = TestPattern::new(1920, 1080);
    let bits = noise_bits();
    eprintln!("{bits} bits of noise");
    let pool: Arc<Vec<_>> = Arc::new((0..POOL).map(|n| noisy_frame(&pattern, n, bits)).collect());

    let room = unique_room("cost");
    let mut alice = Peer::join(&room, ALICE).await;
    let bob = Peer::join(&room, BOB).await;
    let mut video = bob.handle.remote_video();
    bob.handle.send(VoiceCommand::SetSubscribed {
        identity: ALICE.to_owned(),
        source: TrackSource::ScreenShare,
        subscribed: true,
    });

    // What feeding frames costs without an encoder (they are dropped while nothing is
    // published): the floor of every row.
    for fps in [30, 60] {
        let handle = Arc::clone(&alice.handle);
        let frames = Arc::clone(&pool);
        let feed = Feed(tokio::spawn(async move {
            let mut clock = tokio::time::interval(Duration::from_secs(1) / fps);
            let mut number = 0_usize;
            loop {
                clock.tick().await;
                handle.push_video(frames[number % frames.len()].clone());
                number += 1;
            }
        }));
        let before = process_cpu();
        tokio::time::sleep(MEASURE).await;
        drop(feed);
        eprintln!(
            "| idle feed | – | 1920×1080 | {fps} | – | – | – | – | – | {:.0} | – |",
            (process_cpu() - before) * 1000.0 / MEASURE.as_secs_f64()
        );
    }

    let cases = [
        (VideoCodec::H264, EncoderBackend::PreferHardware),
        (VideoCodec::H264, EncoderBackend::PreferSoftware),
        (VideoCodec::Vp9, EncoderBackend::PreferSoftware),
        (VideoCodec::Vp8, EncoderBackend::PreferSoftware),
        (VideoCodec::Av1, EncoderBackend::PreferSoftware),
    ];
    for fps in [30, 60] {
        for (codec, backend) in cases {
            let cost = measure(&mut alice, &mut video, &pool, codec, backend, fps).await;
            eprintln!(
                "| {codec:?} | {backend:?} | 1920×1080 | {fps} | {} | {} | {:.1} | {} | {:.1} | {:.0} | {} |",
                cost.encoder,
                cost.hardware,
                cost.encoder_fps,
                cost.bitrate / 1000,
                cost.decoded_fps,
                cost.cpu_ms_per_s,
                cost.psnr
                    .map_or("–".to_owned(), |psnr| format!("{psnr:.1}")),
            );
        }
    }

    alice.leave().await;
    bob.leave().await;
}
