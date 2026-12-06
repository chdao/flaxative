//! Spike: LiveKit video publish/receive and codec facts (plan Screen share 2, spikes §1).
//!
//! This file answers questions, it does not test production code: the session has no video
//! yet (Screen share 16/17 add it), so it drives `livekit` directly. Its output is the table
//! recorded in `docs/superpowers/research/2026-11-11-screenshare-spikes.md` §1.
//!
//! - `encoder_backends`: `VideoEncoderBackend::list_available()` and
//!   `video_encoder_codecs(backend)` for each backend, through the `PeerConnectionFactory`
//!   that `livekit` itself uses (`livekit::rtc_engine::lk_runtime::LkRuntime`).
//! - `decode_probe`: the receiver's RTP capabilities for video, i.e. what a session would
//!   offer to decode.
//! - `publish_receive_matrix`: session A publishes a 1280×720/30 and a 1920×1080/30
//!   screencast source (`TrackSource::Screenshare`, `simulcast: false`) with each codec the
//!   software backend can encode, and with each codec of every hardware backend present;
//!   session B subscribes and counts the decoded frames for 5 s. The table gives frames,
//!   size, the encoder and decoder implementation names from the stats, encode and decode
//!   time per second and the process CPU time per second.
//!
//! The frames are built here (moving bars over a noise texture, I420) rather than with
//! `flaxative-video`, so the spike does not wait for Screen share 1.
//!
//! The tests are `#[ignore]`d and do nothing unless `FLUXER_LIVEKIT_TESTS=1`; `cargo xtask ci`
//! never runs this file. By hand, with a local server (`tools/livekit-test-server.sh`):
//!
//! ```text
//! FLUXER_LIVEKIT_TESTS=1 cargo test -p flaxative-voice --test livekit_video_spike \
//!     -- --ignored --nocapture --test-threads=1
//! ```
//!
//! `FLUXER_LIVEKIT_URL` points the sessions at another server (default `ws://127.0.0.1:7880`),
//! signed with `FLUXER_LIVEKIT_KEY`/`FLUXER_LIVEKIT_SECRET` (`support/livekit_server.rs`);
//! `cargo xtask livekit-server -- <command>` starts one for the run.
//! `FLUXER_SPIKE_NOISE_BITS` (0–8, default 2) sets how many bits of noise the texture carries:
//! 2 is roughly screen content, 6 is close to incompressible.

#[path = "support/livekit_server.rs"]
mod livekit_server;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use livekit::options::{TrackPublishOptions, VideoCodec, VideoEncoding};
use livekit::rtc_engine::lk_runtime::LkRuntime;
use livekit::track::{LocalTrack, LocalVideoTrack, RemoteTrack, TrackSource};
use livekit::webrtc::prelude::{
    I420Buffer, MediaType, VideoEncoderBackend, VideoFrame, VideoRotation,
};
use livekit::webrtc::stats::RtcStats;
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit::webrtc::video_stream::native::NativeVideoStream;
use livekit::{Room, RoomEvent, RoomOptions};
use livekit_api::access_token::VideoGrants;
use tokio::task::JoinHandle;

const ENABLE_ENV: &str = "FLUXER_LIVEKIT_TESTS";

const SHARER: &str = "user_1001_quiet-otter";
const VIEWER: &str = "user_1002_brave-finch";

const FPS: u32 = 30;
/// How long a case waits for its first decoded frame before measuring anyway.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a case is measured.
const WINDOW: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Clock ticks per second of `/proc/self/stat` (`sysconf(_SC_CLK_TCK)`, 100 on every
/// mainstream Linux).
const CLOCK_TICKS: f64 = 100.0;
const NOISE_ENV: &str = "FLUXER_SPIKE_NOISE_BITS";
const DEFAULT_NOISE_BITS: u32 = 2;

fn noise_bits() -> u32 {
    std::env::var(NOISE_ENV)
        .ok()
        .and_then(|bits| bits.parse().ok())
        .unwrap_or(DEFAULT_NOISE_BITS)
        .min(8)
}

fn enabled() -> bool {
    let enabled = std::env::var(ENABLE_ENV).is_ok_and(|value| value == "1");
    if !enabled {
        eprintln!("skipped: {ENABLE_ENV} is not 1");
    }
    enabled
}

fn server() -> String {
    livekit_server::server()
}

fn unique_room(case: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        "flaxative-video-spike-{case}-{}-{nanos}",
        std::process::id()
    )
}

fn token(room: &str, identity: &str) -> String {
    livekit_server::access_token()
        .with_identity(identity)
        .with_name(identity)
        .with_grants(VideoGrants {
            room_join: true,
            room: room.to_owned(),
            ..VideoGrants::default()
        })
        .to_jwt()
        .expect("a token signed with the dev key")
}

// ---------------------------------------------------------------------------
// Codecs and backends
// ---------------------------------------------------------------------------

const ALL_BACKENDS: [VideoEncoderBackend; 7] = [
    VideoEncoderBackend::Auto,
    VideoEncoderBackend::Software,
    VideoEncoderBackend::Hardware,
    VideoEncoderBackend::Nvenc,
    VideoEncoderBackend::Vaapi,
    VideoEncoderBackend::VideoToolbox,
    VideoEncoderBackend::PreEncoded,
];

/// The codecs the matrix publishes with, in the order the table lists them.
const CODECS: [VideoCodec; 5] = [
    VideoCodec::VP8,
    VideoCodec::VP9,
    VideoCodec::AV1,
    VideoCodec::H264,
    VideoCodec::H265,
];

fn codec_name(codec: VideoCodec) -> &'static str {
    codec.as_str()
}

/// What the factory says `backend` can encode, as `livekit`'s codec type.
fn encodable(backend: VideoEncoderBackend) -> Vec<VideoCodec> {
    let runtime = LkRuntime::instance();
    let listed = runtime.pc_factory().video_encoder_codecs(backend);
    CODECS
        .into_iter()
        .filter(|codec| {
            let codec: livekit::webrtc::video_codec::VideoCodec = (*codec).into();
            listed.contains(&codec)
        })
        .collect()
}

fn available_backends() -> Vec<VideoEncoderBackend> {
    VideoEncoderBackend::list_available().into_iter().collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1; never part of `cargo xtask ci`"]
async fn encoder_backends() {
    if !enabled() {
        return;
    }
    let available = available_backends();
    println!("VideoEncoderBackend::list_available() = {available:?}");
    let runtime = LkRuntime::instance();
    for backend in ALL_BACKENDS {
        let codecs = runtime.pc_factory().video_encoder_codecs(backend);
        println!(
            "video_encoder_codecs({backend:?}) = {codecs:?}{}",
            if available.contains(&backend) {
                ""
            } else {
                "   (backend not available)"
            }
        );
    }
    let sender = runtime
        .pc_factory()
        .get_rtp_sender_capabilities(MediaType::Video);
    println!("RTP sender capabilities (video):");
    for codec in &sender.codecs {
        println!(
            "  {} {}",
            codec.mime_type,
            codec.sdp_fmtp_line.as_deref().unwrap_or("")
        );
    }
    assert!(available.contains(&VideoEncoderBackend::Software));
    assert!(encodable(VideoEncoderBackend::Software).contains(&VideoCodec::VP8));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1; never part of `cargo xtask ci`"]
async fn decode_probe() {
    if !enabled() {
        return;
    }
    let runtime = LkRuntime::instance();
    let receiver = runtime
        .pc_factory()
        .get_rtp_receiver_capabilities(MediaType::Video);
    println!("RTP receiver capabilities (video):");
    let mut names = Vec::new();
    for codec in &receiver.codecs {
        println!(
            "  {} {}",
            codec.mime_type,
            codec.sdp_fmtp_line.as_deref().unwrap_or("")
        );
        let name = codec
            .mime_type
            .strip_prefix("video/")
            .unwrap_or(&codec.mime_type)
            .to_ascii_lowercase();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    println!("decodable (by receiver capabilities): {names:?}");
    assert!(names.iter().any(|name| name == "vp8"), "{names:?}");
}

// ---------------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------------

/// Moving bars over a noise texture: every row is a slice of one texture, shifted by the
/// frame number and the row, so a frame costs one copy per row and every frame differs.
struct Pattern {
    width: usize,
    height: usize,
    texture: Vec<u8>,
}

impl Pattern {
    fn new(width: u32, height: u32, noise_bits: u32) -> Self {
        let (width, height) = (width as usize, height as usize);
        let mask = (1_u32 << noise_bits) - 1;
        let texture = (0..2 * width + height)
            .map(|index| {
                let bar: u32 = if (index / 64) % 2 == 0 { 180 } else { 60 };
                // A cheap hash for detail the encoder has to spend bits on.
                let noise = ((index as u32).wrapping_mul(2_654_435_761) >> 24) & mask;
                u8::try_from((bar + noise).min(255)).unwrap_or(u8::MAX)
            })
            .collect();
        Self {
            width,
            height,
            texture,
        }
    }

    fn frame(&self, number: u64) -> I420Buffer {
        let mut buffer = I420Buffer::new(
            u32::try_from(self.width).expect("width"),
            u32::try_from(self.height).expect("height"),
        );
        let (stride_y, stride_u, stride_v) = buffer.strides();
        let (stride_y, stride_u, stride_v) =
            (stride_y as usize, stride_u as usize, stride_v as usize);
        let shift = usize::try_from(number * 8).unwrap_or(0) % self.width;
        let (plane_y, plane_u, plane_v) = buffer.data_mut();
        for row in 0..self.height {
            let start = (shift + row / 2) % self.width;
            plane_y[row * stride_y..row * stride_y + self.width]
                .copy_from_slice(&self.texture[start..start + self.width]);
        }
        let (chroma_width, chroma_height) = (self.width.div_ceil(2), self.height.div_ceil(2));
        for row in 0..chroma_height {
            let start = (shift / 2 + row) % self.width;
            plane_u[row * stride_u..row * stride_u + chroma_width]
                .copy_from_slice(&self.texture[start..start + chroma_width]);
            let start = (self.width - start) % self.width;
            plane_v[row * stride_v..row * stride_v + chroma_width]
                .copy_from_slice(&self.texture[start..start + chroma_width]);
        }
        buffer
    }
}

// ---------------------------------------------------------------------------
// Measurements
// ---------------------------------------------------------------------------

/// User plus system CPU time of this process (all threads), from `/proc/self/stat`.
fn process_cpu() -> Option<Duration> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // Fields after the command name, which is in parentheses and may contain spaces;
    // the first of them is field 3 (`state`), utime is field 14, stime field 15.
    let rest = &stat[stat.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let utime: f64 = fields.get(11)?.parse().ok()?;
    let stime: f64 = fields.get(12)?.parse().ok()?;
    Some(Duration::from_secs_f64((utime + stime) / CLOCK_TICKS))
}

#[derive(Debug, Default, Clone)]
struct Sent {
    frames_encoded: u32,
    encode_time: f64,
    bytes_sent: u64,
    implementation: String,
    power_efficient: bool,
    limitation: String,
    mime: String,
    width: u32,
    height: u32,
}

#[derive(Debug, Default, Clone)]
#[expect(dead_code, reason = "the receive counters are printed with `Debug`")]
struct Received {
    frames_decoded: u32,
    decode_time: f64,
    implementation: String,
    power_efficient: bool,
    mime: String,
    packets_received: u64,
    bytes_received: u64,
    frames_received: u64,
    key_frames_decoded: u32,
    pli_count: u32,
    nack_count: u32,
    frames_dropped: u32,
}

fn codec_mime(stats: &[RtcStats], codec_id: &str) -> String {
    stats
        .iter()
        .find_map(|stat| match stat {
            RtcStats::Codec(codec) if codec.rtc.id == codec_id => {
                Some(codec.codec.mime_type.clone())
            }
            _ => None,
        })
        .unwrap_or_default()
}

fn sent(stats: &[RtcStats]) -> Sent {
    stats
        .iter()
        .find_map(|stat| match stat {
            RtcStats::OutboundRtp(out) if out.stream.kind == "video" => Some(Sent {
                frames_encoded: out.outbound.frames_encoded,
                encode_time: out.outbound.total_encode_time,
                bytes_sent: out.sent.bytes_sent,
                implementation: out.outbound.encoder_implementation.clone(),
                power_efficient: out.outbound.power_efficient_encoder,
                limitation: format!("{:?}", out.outbound.quality_limitation_reason),
                mime: codec_mime(stats, &out.stream.codec_id),
                width: out.outbound.frame_width,
                height: out.outbound.frame_height,
            }),
            _ => None,
        })
        .unwrap_or_default()
}

fn received(stats: &[RtcStats]) -> Received {
    stats
        .iter()
        .find_map(|stat| match stat {
            RtcStats::InboundRtp(inbound) if inbound.stream.kind == "video" => Some(Received {
                frames_decoded: inbound.inbound.frames_decoded,
                decode_time: inbound.inbound.total_decode_time,
                implementation: inbound.inbound.decoder_implementation.clone(),
                power_efficient: inbound.inbound.power_efficient_decoder,
                mime: codec_mime(stats, &inbound.stream.codec_id),
                packets_received: inbound.received.packets_received,
                bytes_received: inbound.inbound.bytes_received,
                frames_received: inbound.inbound.frames_received,
                key_frames_decoded: inbound.inbound.key_frames_decoded,
                pli_count: inbound.inbound.pli_count,
                nack_count: inbound.inbound.nack_count,
                frames_dropped: inbound.inbound.frames_dropped,
            }),
            _ => None,
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// One case
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct Case {
    codec: VideoCodec,
    backend: VideoEncoderBackend,
    width: u32,
    height: u32,
    max_bitrate: u64,
    scalability_mode: Option<&'static str>,
}

#[derive(Debug, Default)]
struct Outcome {
    error: Option<String>,
    first_frame: Option<Duration>,
    frames: u64,
    pushed: u64,
    encoded: u32,
    decoded: u32,
    size: Option<(u32, u32)>,
    sent: Sent,
    received: Received,
    encode_ms_per_s: f64,
    decode_ms_per_s: f64,
    cpu_ms_per_s: Option<f64>,
    kbit_per_s: f64,
}

#[derive(Default)]
struct Counter {
    frames: AtomicU64,
    first: std::sync::Mutex<Option<Instant>>,
    size: std::sync::Mutex<Option<(u32, u32)>>,
}

async fn connect(room: &str, identity: &str, subscribe: bool) -> (Room, RoomEvents) {
    let mut options = RoomOptions::default();
    options.auto_subscribe = subscribe;
    options.dynacast = true;
    let (room, events) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        Room::connect(&server(), &token(room, identity), options),
    )
    .await
    .unwrap_or_else(|_| panic!("{identity}: connect timed out"))
    .unwrap_or_else(|error| panic!("{identity}: connect failed: {error}"));
    (room, events)
}

type RoomEvents = tokio::sync::mpsc::UnboundedReceiver<RoomEvent>;

/// Feeds the source at [`FPS`] until aborted.
fn pump_frames(
    source: NativeVideoSource,
    width: u32,
    height: u32,
    pushed: Arc<AtomicU64>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let pattern = Pattern::new(width, height, noise_bits());
        let started = Instant::now();
        let mut clock = tokio::time::interval(Duration::from_secs(1) / FPS);
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut number = 0;
        loop {
            clock.tick().await;
            let frame = VideoFrame {
                rotation: VideoRotation::VideoRotation0,
                timestamp_us: i64::try_from(started.elapsed().as_micros()).unwrap_or(i64::MAX),
                frame_metadata: None,
                buffer: pattern.frame(number),
            };
            source.capture_frame(&frame);
            pushed.fetch_add(1, Ordering::Relaxed);
            number += 1;
        }
    })
}

async fn run_case(case: Case) -> Outcome {
    let label = format!(
        "{}-{:?}-{}p",
        codec_name(case.codec),
        case.backend,
        case.height
    )
    .to_ascii_lowercase();
    let room_name = unique_room(&label);
    let (sharer, _sharer_events) = connect(&room_name, SHARER, false).await;
    let (viewer, mut viewer_events) = connect(&room_name, VIEWER, true).await;

    let source = NativeVideoSource::new(
        VideoResolution {
            width: case.width,
            height: case.height,
        },
        true,
    );
    let track =
        LocalVideoTrack::create_video_track("screen", RtcVideoSource::Native(source.clone()));
    let pushed = Arc::new(AtomicU64::new(0));
    let pump = pump_frames(source, case.width, case.height, Arc::clone(&pushed));
    let options = TrackPublishOptions {
        source: TrackSource::Screenshare,
        stream: "screen_share".to_owned(),
        simulcast: false,
        video_codec: case.codec,
        video_encoder: case.backend,
        video_encoding: Some(VideoEncoding {
            max_bitrate: case.max_bitrate,
            max_framerate: f64::from(FPS),
        }),
        scalability_mode: case.scalability_mode.map(str::to_owned),
        ..TrackPublishOptions::default()
    };
    let mut outcome = Outcome::default();
    if let Err(error) = sharer
        .local_participant()
        .publish_track(LocalTrack::Video(track.clone()), options)
        .await
    {
        outcome.error = Some(format!("publish: {error}"));
        pump.abort();
        let _ = sharer.close().await;
        let _ = viewer.close().await;
        return outcome;
    }
    let published_at = Instant::now();

    // The viewer subscribes automatically; wait for the video track.
    let remote = tokio::time::timeout(CONNECT_TIMEOUT, async {
        while let Some(event) = viewer_events.recv().await {
            if let RoomEvent::TrackSubscribed {
                track: RemoteTrack::Video(video),
                ..
            } = event
            {
                return Some(video);
            }
        }
        None
    })
    .await
    .ok()
    .flatten();
    let Some(remote) = remote else {
        outcome.error = Some("the viewer never subscribed".to_owned());
        pump.abort();
        let _ = sharer.close().await;
        let _ = viewer.close().await;
        return outcome;
    };

    let counter = Arc::new(Counter::default());
    let counting = Arc::clone(&counter);
    let mut stream = NativeVideoStream::new(remote.rtc_track());
    let reader = tokio::spawn(async move {
        while let Some(frame) = stream.next().await {
            let mut first = counting.first.lock().expect("counter");
            if first.is_none() {
                *first = Some(Instant::now());
            }
            drop(first);
            *counting.size.lock().expect("counter") =
                Some((frame.buffer.width(), frame.buffer.height()));
            counting.frames.fetch_add(1, Ordering::Relaxed);
        }
    });
    // Keep the rest of the viewer's events drained so the SDK never blocks on them.
    let drainer = tokio::spawn(async move { while viewer_events.recv().await.is_some() {} });

    let deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
    while counter.first.lock().expect("counter").is_none() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    outcome.first_frame = counter
        .first
        .lock()
        .expect("counter")
        .map(|first| first.duration_since(published_at));
    // Settle: let the encoder ramp up before measuring.
    tokio::time::sleep(Duration::from_secs(1)).await;

    let frames_before = counter.frames.load(Ordering::Relaxed);
    let pushed_before = pushed.load(Ordering::Relaxed);
    let cpu_before = process_cpu();
    let sent_before = sent(&track.get_stats().await.unwrap_or_default());
    let received_before = received(&remote.get_stats().await.unwrap_or_default());
    let measured_from = Instant::now();
    tokio::time::sleep(WINDOW).await;
    let elapsed = measured_from.elapsed().as_secs_f64();
    let frames_after = counter.frames.load(Ordering::Relaxed);
    let pushed_after = pushed.load(Ordering::Relaxed);
    let cpu_after = process_cpu();
    outcome.sent = sent(&track.get_stats().await.unwrap_or_default());
    outcome.received = received(&remote.get_stats().await.unwrap_or_default());

    outcome.frames = frames_after - frames_before;
    outcome.pushed = pushed_after - pushed_before;
    outcome.encoded = outcome
        .sent
        .frames_encoded
        .saturating_sub(sent_before.frames_encoded);
    outcome.decoded = outcome
        .received
        .frames_decoded
        .saturating_sub(received_before.frames_decoded);
    outcome.size = *counter.size.lock().expect("counter");
    outcome.encode_ms_per_s =
        (outcome.sent.encode_time - sent_before.encode_time) * 1000.0 / elapsed;
    outcome.decode_ms_per_s =
        (outcome.received.decode_time - received_before.decode_time) * 1000.0 / elapsed;
    outcome.kbit_per_s = (outcome
        .sent
        .bytes_sent
        .saturating_sub(sent_before.bytes_sent)) as f64
        * 8.0
        / 1000.0
        / elapsed;
    outcome.cpu_ms_per_s = cpu_before
        .zip(cpu_after)
        .map(|(before, after)| (after - before).as_secs_f64() * 1000.0 / elapsed);

    pump.abort();
    reader.abort();
    drainer.abort();
    let _ = sharer.close().await;
    let _ = viewer.close().await;
    outcome
}

fn print_header() {
    println!(
        "| codec | backend | size | frames pushed / encoded / received / decoded in 5 s | first frame | sent size → received size | sent codec | encoder | hw | limited by | encode ms/s | received codec | decoder | decode ms/s | process CPU ms/s | kbit/s | note |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
}

fn print_row(case: Case, outcome: &Outcome) {
    println!(
        "| {} | {:?} | {}×{} | {} / {} / {} / {} | {} | {}×{} → {} | {} | {} | {} | {} | {:.0} | {} | {} | {:.0} | {} | {:.0} | {} |",
        codec_name(case.codec),
        case.backend,
        case.width,
        case.height,
        outcome.pushed,
        outcome.encoded,
        outcome.frames,
        outcome.decoded,
        outcome.first_frame.map_or_else(
            || "none".to_owned(),
            |first| format!("{} ms", first.as_millis())
        ),
        outcome.sent.width,
        outcome.sent.height,
        outcome
            .size
            .map_or_else(|| "-".to_owned(), |(w, h)| format!("{w}×{h}")),
        outcome.sent.mime,
        outcome.sent.implementation,
        outcome.sent.power_efficient,
        outcome.sent.limitation,
        outcome.encode_ms_per_s,
        outcome.received.mime,
        if outcome.received.implementation.is_empty() {
            "-".to_owned()
        } else {
            format!(
                "{}{}",
                outcome.received.implementation,
                if outcome.received.power_efficient {
                    " (hw)"
                } else {
                    ""
                }
            )
        },
        outcome.decode_ms_per_s,
        outcome
            .cpu_ms_per_s
            .map_or_else(|| "-".to_owned(), |cpu| format!("{cpu:.0}")),
        outcome.kbit_per_s,
        outcome.error.as_deref().unwrap_or(""),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1; never part of `cargo xtask ci`"]
async fn publish_receive_matrix() {
    if !enabled() {
        return;
    }
    let sizes = [(1280, 720, 3_000_000), (1920, 1080, 6_000_000)];
    let mut cases = Vec::new();
    for (width, height, max_bitrate) in sizes {
        for codec in encodable(VideoEncoderBackend::Software) {
            cases.push(Case {
                codec,
                backend: VideoEncoderBackend::Software,
                width,
                height,
                max_bitrate,
                scalability_mode: None,
            });
        }
    }
    let hardware: Vec<_> = available_backends()
        .into_iter()
        .filter(|backend| {
            !matches!(
                backend,
                VideoEncoderBackend::Auto
                    | VideoEncoderBackend::Software
                    | VideoEncoderBackend::PreEncoded
            )
        })
        .collect();
    for backend in hardware.iter().copied().chain([VideoEncoderBackend::Auto]) {
        for codec in encodable(backend) {
            // Auto is listed for what it picks, once per codec, at 720p.
            let sizes: &[(u32, u32, u64)] = if backend == VideoEncoderBackend::Auto {
                &sizes[..1]
            } else {
                &sizes
            };
            for &(width, height, max_bitrate) in sizes {
                cases.push(Case {
                    codec,
                    backend,
                    width,
                    height,
                    max_bitrate,
                    scalability_mode: None,
                });
            }
        }
    }

    println!("server: {}", server());
    println!("available backends: {:?}", available_backends());
    println!("noise bits: {}", noise_bits());
    let mut rows = Vec::new();
    for case in cases {
        eprintln!("running {case:?}");
        let outcome = run_case(case).await;
        eprintln!("  -> {outcome:?}");
        rows.push((case, outcome));
    }
    print_header();
    for (case, outcome) in &rows {
        print_row(*case, outcome);
    }

    // The one thing every build must do: software VP8 at 720p arrives.
    let vp8 = rows.iter().find(|(case, _)| {
        case.codec == VideoCodec::VP8
            && case.backend == VideoEncoderBackend::Software
            && case.height == 720
    });
    let (_, vp8) = vp8.expect("a software VP8 case");
    assert!(
        vp8.frames > 0,
        "software VP8 at 720p delivered no frames: {vp8:?}"
    );
}

/// VP9 and AV1 with the scalability modes the original publishes screen shares with
/// (`L3T3_KEY` in its default "screenshare" streaming mode, `L1T3` in "gaming"): frames
/// decoded by a native viewer, with the viewer's receive statistics. Measured 2026-11-14 with
/// the software encoders: AV1 decodes in every mode; VP9 `L1T3` too, but with two or three
/// spatial layers (`L2T3_KEY`, `L3T3_KEY`, `L3T3`) the SDK's libvpx encodes no frame at all
/// (outbound 0x0, 0 frames encoded). A sender-side limit of the SDK: the client publishes VP9
/// as `L1T3` only, and Chromium's VP9 `L3T3_KEY` reaches a native viewer (`chromium_sender`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1; never part of `cargo xtask ci`"]
async fn svc_matrix() {
    if !enabled() {
        return;
    }
    for codec in [VideoCodec::VP9, VideoCodec::AV1] {
        for scalability_mode in [
            None,
            Some("L1T3"),
            Some("L2T3_KEY"),
            Some("L3T3_KEY"),
            Some("L3T3"),
        ] {
            let case = Case {
                codec,
                backend: VideoEncoderBackend::Software,
                width: 1280,
                height: 720,
                max_bitrate: 3_000_000,
                scalability_mode,
            };
            let outcome = run_case(case).await;
            println!(
                "SVC {} {:?}: first frame {:?}, frames {} (decoded {}), received {:?}, sent {}x{} {} enc {}",
                codec_name(codec),
                scalability_mode,
                outcome.first_frame,
                outcome.frames,
                outcome.decoded,
                outcome.received,
                outcome.sent.width,
                outcome.sent.height,
                outcome.sent.mime,
                outcome.encoded,
            );
        }
    }
}

/// The frame counter of `flaxative_video::pattern`, read from an I420 luma plane (the
/// Chromium sender page draws the same counter row).
fn read_counter_y(y: &[u8], stride: usize, w: u32, h: u32) -> Option<u32> {
    const CELLS: u32 = 18;
    if w < CELLS * 2 || h < 8 {
        return None;
    }
    let strip = (h / 4).max(1);
    let rows = (strip / 4)..(strip * 3 / 4).max(strip / 4 + 1);
    let mean = |i: u32| {
        let start = u64::from(i) * u64::from(w) / u64::from(CELLS);
        let end = u64::from(i + 1) * u64::from(w) / u64::from(CELLS);
        let quarter = (end - start) / 4;
        let (mut sum, mut n) = (0u64, 0u64);
        for row in rows.clone() {
            for col in (start + quarter)..(end - quarter).max(start + quarter + 1) {
                sum += u64::from(y[row as usize * stride + col as usize]);
                n += 1;
            }
        }
        sum / n.max(1)
    };
    let (mid, margin) = (16 + (235 - 16) / 2, (235 - 16) / 4);
    if mean(0) < mid + margin || mean(1) > mid - margin {
        return None;
    }
    let mut counter = 0;
    for i in 2..CELLS {
        counter = counter << 1 | u32::from(mean(i) > mid);
    }
    Some(counter)
}

/// A Chromium sender (headless `chromium` running `livekit-client` on
/// `tests/chromium_sender/index.html`, which draws the counter pattern on a canvas), watched
/// by a native viewer, per case `codec:scalability_mode:backup_codec[:simulcast]` from
/// `CHROMIUM_CASES`. Needs `chromium` on the `PATH` (or `CHROMIUM_BIN`) and
/// `livekit-client.umd.js` next to the page (its comment says where from);
/// `CHROMIUM_SENDER_PAGE` points at another page.
///
/// Measured 2026-11-14 (Chromium 157, livekit-client 2.17.2, RTX 5090 with NVDEC), 8 s at
/// 30 fps, frames decoded / distinct counters: VP8 220/220 (libvpx); VP9 `L3T3_KEY` with an
/// H.264 backup, as the original's "screenshare" mode publishes, 181/181 (libvpx); AV1
/// `L3T3_KEY` with an H.264 backup 195/195 (dav1d); H.264 193/193 (NVIDIA H264 Decoder).
/// The viewer always got the primary codec at 1280x720.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1 and a Chromium; never part of `cargo xtask ci`"]
async fn chromium_sender() {
    if !enabled() {
        return;
    }
    let page = std::env::var("CHROMIUM_SENDER_PAGE").unwrap_or_else(|_| {
        format!(
            "{}/tests/chromium_sender/index.html",
            env!("CARGO_MANIFEST_DIR")
        )
    });
    let chromium = std::env::var("CHROMIUM_BIN").unwrap_or_else(|_| "chromium".to_owned());
    let cases = std::env::var("CHROMIUM_CASES")
        .unwrap_or_else(|_| "vp9:L3T3_KEY:h264,av1:L3T3_KEY:h264,h264::,vp8::".to_owned());
    for case in cases.split(',') {
        let mut parts = case.split(':');
        let codec = parts.next().unwrap_or("vp8");
        let mode = parts.next().unwrap_or("");
        let backup = parts.next().unwrap_or("");
        let simulcast = parts.next().unwrap_or("0");
        let room_name = unique_room(&format!("chromium-{codec}"));
        let (viewer, mut viewer_events) = connect(&room_name, VIEWER, true).await;
        let url = format!(
            "file://{page}?url={}&token={}&codec={codec}&mode={mode}&backup={backup}&simulcast={simulcast}",
            server(),
            token(&room_name, SHARER)
        );
        let profile = std::env::temp_dir().join(format!("chromium-sender-{}", std::process::id()));
        let mut child = std::process::Command::new(&chromium)
            .args([
                "--headless=new",
                "--no-first-run",
                "--autoplay-policy=no-user-gesture-required",
                "--allow-file-access-from-files",
                "--enable-logging=stderr",
                "--v=0",
                // Host candidates as addresses, not mDNS names: the test server is on loopback.
                "--disable-features=WebRtcHideLocalIpsWithMdns",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(&url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("chromium");
        let stderr = child.stderr.take().expect("stderr");
        let sender_log = tokio::task::spawn_blocking(move || {
            use std::io::BufRead;
            std::io::BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
                .filter(|line| line.contains("SENDER"))
                // The page's URL carries the access token: not printed.
                .map(|line| line.split(", source: ").next().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        });

        let remote = tokio::time::timeout(Duration::from_secs(30), async {
            while let Some(event) = viewer_events.recv().await {
                if let RoomEvent::TrackSubscribed {
                    track: RemoteTrack::Video(video),
                    ..
                } = event
                {
                    return Some(video);
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        let drainer = tokio::spawn(async move { while viewer_events.recv().await.is_some() {} });
        let Some(remote) = remote else {
            println!("CHROMIUM {case}: never subscribed");
            let _ = child.kill();
            let _ = child.wait();
            drainer.abort();
            let _ = viewer.close().await;
            for line in sender_log.await.unwrap_or_default() {
                println!("  {line}");
            }
            continue;
        };
        let mut stream = NativeVideoStream::new(remote.rtc_track());
        let mut frames = 0u32;
        let mut readable = 0u32;
        let mut counters = std::collections::BTreeSet::new();
        let mut sizes = std::collections::BTreeSet::new();
        let started = Instant::now();
        let mut first: Option<Duration> = None;
        let window = Duration::from_secs(8);
        loop {
            let left =
                (started + Duration::from_secs(20)).saturating_duration_since(Instant::now());
            let left = first.map_or(left, |at| {
                (started + at + window).saturating_duration_since(Instant::now())
            });
            let Ok(Some(frame)) = tokio::time::timeout(left, stream.next()).await else {
                break;
            };
            first.get_or_insert_with(|| started.elapsed());
            frames += 1;
            let (w, h) = (frame.buffer.width(), frame.buffer.height());
            let i420 = frame.buffer.to_i420();
            sizes.insert((w, h));
            let (stride_y, _, _) = i420.strides();
            let (y, _, _) = i420.data();
            if let Some(counter) = read_counter_y(y, stride_y as usize, w, h) {
                readable += 1;
                counters.insert(counter);
            }
        }
        let stats = received(&remote.get_stats().await.unwrap_or_default());
        println!(
            "CHROMIUM {case}: first frame after {first:?}, {frames} frames in {window:?} ({readable} readable, {} distinct), sizes {sizes:?}, receiver {stats:?}",
            counters.len()
        );
        let _ = child.kill();
        let _ = child.wait();
        drainer.abort();
        let _ = viewer.close().await;
        let log = sender_log.await.unwrap_or_default();
        for line in log
            .iter()
            .filter(|l| !l.contains("stats"))
            .chain(log.iter().rfind(|l| l.contains("stats")))
        {
            println!("  {line}");
        }
        let _ = std::fs::remove_dir_all(&profile);
    }
}
