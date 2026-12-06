//! Spike: a camera track through the publish path (Camera plan, Task 3; spikes §3).
//!
//! This file answers questions, it does not test production code: the session has no camera
//! yet (Camera 9 adds it), so it drives `livekit` directly. Nothing here opens a camera: every
//! frame is a test pattern built in memory, and no frame is written anywhere. Its output is
//! the tables recorded in `docs/superpowers/research/2026-11-19-camera-spikes.md` §3.
//!
//! - `camera_encodings_as_the_js_sdk` (always runs, no server): what the pinned SDK computes
//!   for a camera with the options Camera 9 is to use, against `livekit-client` 2.22.3 as
//!   vendored in the fork (`fluxer_app/pkgs/livekit-client`).
//! - `camera_pattern_is_received_per_codec`: a second session receives decodable camera
//!   frames for VP9 (`L3T3_KEY`), VP8 (simulcast) and H264 (simulcast) when encodable.
//! - `layers_reported_per_codec`: the viewer asks for the low, medium and high layer in turn
//!   and the decoded size follows.
//! - `camera_beside_share_keeps_share_rate`: a 1080p30 software VP9 share keeps its frame
//!   rate with the camera on; the camera's encoder threads' CPU over 20 s
//!   (`/proc/self/task/*/stat`).
//! - `camera_frame_decrypts_with_e2ee`: a camera frame decrypts in an end-to-end encrypted
//!   room with the original's key parameters; a viewer with another key decodes nothing.
//!
//! The server tests are `#[ignore]`d and do nothing unless `FLUXER_LIVEKIT_TESTS=1`;
//! `cargo xtask ci` never runs them. By hand, with a local server
//! (`tools/livekit-test-server.sh`):
//!
//! ```text
//! FLUXER_CAMERA_FORBID=1 FLUXER_LIVEKIT_TESTS=1 cargo test -p flaxative-voice \
//!     --test livekit_camera_spike -- --ignored --nocapture --test-threads=1
//! ```
//!
//! `FLUXER_LIVEKIT_URL` points the sessions at another server (default `ws://127.0.0.1:7880`),
//! signed with `FLUXER_LIVEKIT_KEY`/`FLUXER_LIVEKIT_SECRET` (`support/livekit_server.rs`);
//! `cargo xtask livekit-server -- <command>` starts one for the run.

#[path = "support/livekit_server.rs"]
mod livekit_server;

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use livekit::e2ee::key_provider::{KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::{
    DegradationPreference, TrackPublishOptions, VideoCodec, VideoEncoderBackend, VideoEncoding,
    VideoPreset, compute_appropriate_encoding, compute_video_encodings,
    get_default_degradation_preference, video_layers_from_encodings,
};
use livekit::prelude::RemoteTrackPublication;
use livekit::rtc_engine::lk_runtime::LkRuntime;
use livekit::track::{
    LocalTrack, LocalVideoTrack, RemoteTrack, RemoteVideoTrack, TrackSource, VideoQuality,
};
use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
use livekit::webrtc::stats::RtcStats;
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit::webrtc::video_stream::native::NativeVideoStream;
use livekit::{Room, RoomEvent, RoomOptions};
use livekit_api::access_token::VideoGrants;
use tokio::task::JoinHandle;

const ENABLE_ENV: &str = "FLUXER_LIVEKIT_TESTS";

const SENDER: &str = "user_1001_quiet-otter";
const VIEWER: &str = "user_1002_brave-finch";

/// The camera of the decision rule: 1280×720 at 30 fps (the original's default, `h720`).
const CAMERA: (u32, u32, u32) = (1280, 720, 30);
/// The share beside it: 1080p30, software VP9.
const SHARE: (u32, u32, u32) = (1920, 1080, 30);
/// The share's bitrate: what the client gives a 1080p30 share by default, near enough.
const SHARE_BITRATE: u64 = 4_000_000;

/// `VideoPresets.h720` of `livekit-client` 2.22.3 (`src/room/track/options.ts:280`).
const H720_BITRATE: u64 = 1_700_000;
/// `determineAppropriateEncoding` takes 85 % for VP9 (`publishUtils.ts:250`).
const H720_VP9_BITRATE: u64 = 1_445_000;
/// `LocalParticipant.ts:1068`: a camera in VP9 or AV1 is sent as one encoding in this mode.
const CAMERA_SVC_MODE: &str = "L3T3_KEY";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(15);
const WINDOW: Duration = Duration::from_secs(5);
const CPU_WINDOW: Duration = Duration::from_secs(20);
/// Clock ticks per second of `/proc/*/stat` (`sysconf(_SC_CLK_TCK)`, 100 on every
/// mainstream Linux).
const CLOCK_TICKS: f64 = 100.0;

/// The original's shared end-to-end key parameters (`rtc.rs` `e2ee_options`).
const E2EE_SALT: &str = "LKFrameEncryptionKey";
const SHARED_KEY: &str = "camera-spike-shared-key";
const OTHER_KEY: &str = "camera-spike-other-key";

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
    format!("fluxer-camera-spike-{case}-{}-{nanos}", std::process::id())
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
// The options Camera 9 is to publish with (the JavaScript SDK's, spikes §3.2)
// ---------------------------------------------------------------------------

/// The lower simulcast layers of `livekit-client` 2.22.3 for a 16:9 camera
/// (`defaultSimulcastPresets169`, `publishUtils.ts:43`: `h180`, `h360`, both 20 fps there,
/// where the Rust SDK's defaults run `h180` at 15 fps).
fn js_simulcast_layers() -> Vec<VideoPreset> {
    vec![
        VideoPreset::new(320, 180, 160_000, 20.0),
        VideoPreset::new(640, 360, 450_000, 20.0),
    ]
}

/// The camera's options per codec, as the JavaScript SDK computes them for a 1280×720@30
/// camera: VP9 and AV1 one encoding in `L3T3_KEY`; VP8 and H264 simulcast with the two
/// lower layers. The encoding is given explicitly (see `camera_encodings_as_the_js_sdk`).
fn camera_options(codec: VideoCodec) -> TrackPublishOptions {
    let svc = matches!(codec, VideoCodec::VP9 | VideoCodec::AV1);
    let max_bitrate = match codec {
        VideoCodec::VP9 => H720_VP9_BITRATE,
        VideoCodec::AV1 => H720_BITRATE * 7 / 10,
        _ => H720_BITRATE,
    };
    TrackPublishOptions {
        source: TrackSource::Camera,
        video_codec: codec,
        video_encoding: Some(VideoEncoding {
            max_bitrate,
            max_framerate: f64::from(CAMERA.2),
        }),
        simulcast: !svc,
        simulcast_layers: (!svc).then(js_simulcast_layers),
        scalability_mode: svc.then(|| CAMERA_SVC_MODE.to_owned()),
        video_encoder: VideoEncoderBackend::Auto,
        ..TrackPublishOptions::default()
    }
}

/// The share as the client publishes VP9 (`rtc.rs` `screen_video_options`, `L1T3`).
fn share_options() -> TrackPublishOptions {
    TrackPublishOptions {
        source: TrackSource::Screenshare,
        stream: "screen_share".to_owned(),
        simulcast: false,
        video_codec: VideoCodec::VP9,
        video_encoding: Some(VideoEncoding {
            max_bitrate: SHARE_BITRATE,
            max_framerate: f64::from(SHARE.2),
        }),
        degradation_preference: Some(DegradationPreference::MaintainResolution),
        scalability_mode: Some("L1T3".to_owned()),
        video_encoder: VideoEncoderBackend::Software,
        ..TrackPublishOptions::default()
    }
}

/// An encoding's `rid`, scale-down factor, bitrate and frame rate.
type EncodingSummary = (String, Option<f64>, Option<u64>, Option<f64>);

/// What the SDK computes for a camera, checked without a server.
#[test]
fn camera_encodings_as_the_js_sdk() {
    let (width, height, _) = CAMERA;

    // The Rust SDK's own choice for 1280×720 is the 1080p preset's 3 Mbit/s: it stops at
    // the first preset *wider* than the source (`options.rs` `compute_appropriate_encoding`,
    // `preset.width > size`), where the JavaScript SDK stops at the first *as wide*
    // (`publishUtils.ts:236`, `preset.width >= size`) and gives `h720`'s 1.7 Mbit/s. So
    // Camera 9 sets the encoding itself.
    let rust_default = compute_appropriate_encoding(false, width, height, VideoCodec::VP8);
    assert_eq!(rust_default.max_bitrate, 3_000_000);

    // VP8 and H264: three encodings, `q` `h` `f`, at a quarter, a half and the full size.
    for codec in [VideoCodec::VP8, VideoCodec::H264] {
        let options = camera_options(codec);
        let encodings = compute_video_encodings(width, height, &options);
        let summary: Vec<EncodingSummary> = encodings
            .iter()
            .map(|encoding| {
                (
                    encoding.rid.clone(),
                    encoding.scale_resolution_down_by,
                    encoding.max_bitrate,
                    encoding.max_framerate,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("f".to_owned(), Some(1.0), Some(H720_BITRATE), Some(30.0)),
                ("h".to_owned(), Some(2.0), Some(450_000), Some(20.0)),
                ("q".to_owned(), Some(4.0), Some(160_000), Some(20.0)),
            ],
            "{codec:?}"
        );
        let layers = video_layers_from_encodings(width, height, &encodings);
        let sizes: Vec<(u32, u32)> = layers.iter().map(|l| (l.width, l.height)).collect();
        assert_eq!(
            sizes,
            vec![(1280, 720), (640, 360), (320, 180)],
            "{codec:?}"
        );
    }

    // VP9: one encoding carrying `L3T3_KEY`; the SDK announces three spatial layers.
    let options = camera_options(VideoCodec::VP9);
    let encodings = compute_video_encodings(width, height, &options);
    assert_eq!(encodings.len(), 1);
    assert_eq!(
        encodings[0].scalability_mode.as_deref(),
        Some(CAMERA_SVC_MODE)
    );
    assert_eq!(encodings[0].max_bitrate, Some(H720_VP9_BITRATE));
    let layers = video_layers_from_encodings(width, height, &encodings);
    let sizes: Vec<(u32, u32)> = layers.iter().map(|l| (l.width, l.height)).collect();
    assert_eq!(sizes, vec![(320, 180), (640, 360), (1280, 720)]);

    // The degradation preference the SDK sets for a camera when none is given: keep the
    // frame rate, as `livekit-client`'s `getDefaultDegradationPreference`
    // (`publishUtils.ts:390`). Not "balanced".
    assert_eq!(
        get_default_degradation_preference(&options, height),
        DegradationPreference::MaintainFramerate
    );
}

// ---------------------------------------------------------------------------
// Pattern
// ---------------------------------------------------------------------------

/// A moving camera-like picture: a soft diagonal gradient with some noise the encoder has to
/// spend bits on, shifted every frame. Rows are copied from one precomputed texture, so
/// even an unoptimised test build fills 1080p at 30 fps. Built in memory; never written
/// anywhere.
struct Pattern {
    width: usize,
    height: usize,
    texture: Vec<u8>,
}

impl Pattern {
    fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width as usize, height as usize);
        let texture = (0..2 * width + height)
            .map(|index| {
                let ramp = index % 512;
                let ramp = if ramp > 255 { 511 - ramp } else { ramp };
                // Four bits of noise: busier than a screen, as a camera's sensor noise is.
                let noise = ((index as u32).wrapping_mul(2_654_435_761) >> 28) as usize;
                u8::try_from((ramp / 2 + 48 + noise).min(255)).unwrap_or(u8::MAX)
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
        let shift = usize::try_from(number * 6).unwrap_or(0) % self.width;
        let (plane_y, plane_u, plane_v) = buffer.data_mut();
        for row in 0..self.height {
            let start = (shift + row) % (self.width + self.height);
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
// Sessions
// ---------------------------------------------------------------------------

type RoomEvents = tokio::sync::mpsc::UnboundedReceiver<RoomEvent>;

fn e2ee(key: &str) -> E2eeOptions {
    let options = KeyProviderOptions {
        ratchet_window_size: 0,
        ratchet_salt: E2EE_SALT.as_bytes().to_vec(),
        failure_tolerance: -1,
        key_derivation_algorithm: KeyDerivationAlgorithm::PBKDF2,
        ..KeyProviderOptions::default()
    };
    E2eeOptions {
        encryption_type: EncryptionType::Gcm,
        key_provider: KeyProvider::with_shared_key(options, key.as_bytes().to_vec()),
    }
}

async fn connect(room: &str, identity: &str, key: Option<&str>) -> (Room, RoomEvents) {
    let mut options = RoomOptions::default();
    options.auto_subscribe = true;
    options.adaptive_stream = false;
    options.dynacast = true;
    #[allow(deprecated)]
    {
        options.e2ee = key.map(e2ee);
    }
    tokio::time::timeout(
        CONNECT_TIMEOUT,
        Room::connect(&server(), &token(room, identity), options),
    )
    .await
    .unwrap_or_else(|_| panic!("{identity}: connect timed out"))
    .unwrap_or_else(|error| panic!("{identity}: connect failed: {error}"))
}

/// A video track this test publishes, fed with the pattern at its frame rate.
struct Published {
    track: LocalVideoTrack,
    pump: JoinHandle<()>,
}

impl Drop for Published {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

async fn publish(
    room: &Room,
    (width, height, fps): (u32, u32, u32),
    options: TrackPublishOptions,
) -> Result<Published, String> {
    let screencast = options.source == TrackSource::Screenshare;
    let name = if screencast { "screen" } else { "camera" };
    let source = NativeVideoSource::new(VideoResolution { width, height }, screencast);
    let track = LocalVideoTrack::create_video_track(name, RtcVideoSource::Native(source.clone()));
    let pump = tokio::spawn(async move {
        let pattern = Pattern::new(width, height);
        let started = Instant::now();
        let mut clock = tokio::time::interval(Duration::from_secs(1) / fps);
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
            number += 1;
        }
    });
    let published = Published {
        track: track.clone(),
        pump,
    };
    room.local_participant()
        .publish_track(LocalTrack::Video(track), options)
        .await
        .map_err(|error| format!("publish {name}: {error}"))?;
    Ok(published)
}

/// Decoded frames of one remote track.
#[derive(Default)]
struct Counter {
    frames: AtomicU64,
    size: Mutex<Option<(u32, u32)>>,
}

impl Counter {
    fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    fn size(&self) -> Option<(u32, u32)> {
        *self.size.lock().expect("counter")
    }
}

/// A subscribed remote video track, its publication and its frame counter.
struct Watched {
    publication: RemoteTrackPublication,
    counter: Arc<Counter>,
    reader: JoinHandle<()>,
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// The viewer's side: subscribed video tracks by source, and the sender's end-to-end states.
struct Viewer {
    room: Room,
    tracks: Arc<Mutex<Vec<(RemoteVideoTrack, RemoteTrackPublication)>>>,
    e2ee_states: Arc<Mutex<Vec<String>>>,
    drainer: JoinHandle<()>,
}

impl Viewer {
    async fn join(room: &str, key: Option<&str>) -> Self {
        let (room, mut events) = connect(room, VIEWER, key).await;
        let tracks = Arc::new(Mutex::new(Vec::new()));
        let e2ee_states = Arc::new(Mutex::new(Vec::new()));
        let (seen_tracks, seen_states) = (Arc::clone(&tracks), Arc::clone(&e2ee_states));
        let drainer = tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                match event {
                    RoomEvent::TrackSubscribed {
                        track: RemoteTrack::Video(video),
                        publication,
                        ..
                    } => {
                        seen_tracks
                            .lock()
                            .expect("tracks")
                            .push((video, publication));
                    }
                    RoomEvent::E2eeStateChanged { participant, state } => {
                        seen_states
                            .lock()
                            .expect("states")
                            .push(format!("{}: {state:?}", participant.identity()));
                    }
                    _ => {}
                }
            }
        });
        Self {
            room,
            tracks,
            e2ee_states,
            drainer,
        }
    }

    /// Waits for the track of `source` and counts its decoded frames from then on.
    async fn watch(&self, source: TrackSource) -> Option<Watched> {
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        let (track, publication) = loop {
            let found = self
                .tracks
                .lock()
                .expect("tracks")
                .iter()
                .find(|(_, publication)| publication.source() == source)
                .cloned();
            if let Some(found) = found {
                break found;
            }
            if Instant::now() > deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let counter = Arc::new(Counter::default());
        let counting = Arc::clone(&counter);
        let mut stream = NativeVideoStream::new(track.rtc_track());
        let reader = tokio::spawn(async move {
            while let Some(frame) = stream.next().await {
                *counting.size.lock().expect("counter") =
                    Some((frame.buffer.width(), frame.buffer.height()));
                counting.frames.fetch_add(1, Ordering::Relaxed);
            }
        });
        Some(Watched {
            publication,
            counter,
            reader,
        })
    }

    async fn close(self) {
        self.drainer.abort();
        let _ = self.room.close().await;
    }
}

async fn first_frame(watched: &Watched) -> Option<Duration> {
    let started = Instant::now();
    while watched.counter.frames() == 0 {
        if started.elapsed() > FIRST_FRAME_TIMEOUT {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Some(started.elapsed())
}

/// Decoded frames per second of `watched` over `window`.
async fn rate(watched: &Watched, window: Duration) -> f64 {
    let before = watched.counter.frames();
    let started = Instant::now();
    tokio::time::sleep(window).await;
    (watched.counter.frames() - before) as f64 / started.elapsed().as_secs_f64()
}

// ---------------------------------------------------------------------------
// Measurements
// ---------------------------------------------------------------------------

/// One outbound RTP stream of a sender (a simulcast layer, or the one SVC stream).
#[derive(Debug, Clone)]
#[expect(dead_code, reason = "printed with `Debug`")]
struct Outbound {
    rid: String,
    width: u32,
    height: u32,
    fps: f64,
    frames_encoded: u32,
    implementation: String,
    scalability: String,
    mime: String,
    active: bool,
    limitation: String,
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

fn outbound(stats: &[RtcStats]) -> Vec<Outbound> {
    let mut streams: Vec<Outbound> = stats
        .iter()
        .filter_map(|stat| match stat {
            RtcStats::OutboundRtp(out) if out.stream.kind == "video" => Some(Outbound {
                rid: out.outbound.rid.clone(),
                width: out.outbound.frame_width,
                height: out.outbound.frame_height,
                fps: out.outbound.frames_per_second,
                frames_encoded: out.outbound.frames_encoded,
                implementation: out.outbound.encoder_implementation.clone(),
                scalability: out.outbound.scalibility_mode.clone(),
                mime: codec_mime(stats, &out.stream.codec_id),
                active: out.outbound.active,
                limitation: format!("{:?}", out.outbound.quality_limitation_reason),
            }),
            _ => None,
        })
        .collect();
    streams.sort_by(|a, b| a.rid.cmp(&b.rid));
    streams
}

async fn sender_streams(published: &Published) -> Vec<Outbound> {
    outbound(&published.track.get_stats().await.unwrap_or_default())
}

/// CPU ticks (user + system) of every thread of this process, by thread id, with its name.
fn thread_ticks() -> BTreeMap<u32, (String, u64)> {
    let mut threads = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir("/proc/self/task") else {
        return threads;
    };
    for entry in entries.flatten() {
        let Some(tid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let name = stat[open + 1..close].to_owned();
        let fields: Vec<&str> = stat[close + 2..].split_whitespace().collect();
        let ticks = fields
            .get(11)
            .and_then(|utime| utime.parse::<u64>().ok())
            .zip(fields.get(12).and_then(|stime| stime.parse::<u64>().ok()))
            .map_or(0, |(utime, stime)| utime + stime);
        threads.insert(tid, (name, ticks));
    }
    threads
}

/// Per-thread CPU over a window, in percent of one core.
struct CpuWindow {
    /// `(tid, name, percent)` of every thread that used any CPU, busiest first.
    threads: Vec<(u32, String, f64)>,
}

impl CpuWindow {
    async fn measure(window: Duration) -> Self {
        let before = thread_ticks();
        let started = Instant::now();
        tokio::time::sleep(window).await;
        let after = thread_ticks();
        let seconds = started.elapsed().as_secs_f64();
        let mut threads: Vec<(u32, String, f64)> = after
            .iter()
            .filter_map(|(tid, (name, ticks))| {
                let start = before.get(tid).map_or(0, |(_, ticks)| *ticks);
                let used = ticks.saturating_sub(start);
                (used > 0).then(|| {
                    (
                        *tid,
                        name.clone(),
                        used as f64 / CLOCK_TICKS / seconds * 100.0,
                    )
                })
            })
            .collect();
        threads.sort_by(|a, b| b.2.total_cmp(&a.2));
        Self { threads }
    }

    /// Percent of one core used by the threads in `tids` that send: every one but the
    /// receive side's (`VideoDecoderQueue`, `IncomingVideoStream`), which the viewer in this
    /// same process starts for the new track. libwebrtc names the encoder's own thread
    /// `VideoEncoderQueue` (each simulcast layer's libvpx instance runs on one); libvpx's VP9
    /// threads are `vpx enc worker` (`/proc` keeps 15 bytes of a name).
    fn sending(&self, tids: &HashSet<u32>) -> f64 {
        self.threads
            .iter()
            .filter(|(tid, thread, _)| {
                tids.contains(tid) && !thread.contains("Decoder") && !thread.contains("Incoming")
            })
            .map(|(_, _, percent)| percent)
            .sum()
    }

    fn total(&self) -> f64 {
        self.threads.iter().map(|(_, _, percent)| percent).sum()
    }

    fn print(&self, label: &str) {
        let mut by_name: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
        for (_, name, percent) in &self.threads {
            let entry = by_name.entry(name).or_default();
            entry.0 += 1;
            entry.1 += percent;
        }
        println!("  CPU {label}: total {:.0} % of one core", self.total());
        let mut rows: Vec<_> = by_name.into_iter().collect();
        rows.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
        for (name, (count, percent)) in rows.into_iter().take(12) {
            println!("    {name:<20} ×{count:<3} {percent:6.1} %");
        }
    }
}

/// The codecs a camera is tried with: VP9 and VP8 always (libvpx), H264 when this build
/// encodes it (OpenH264 is not in the prebuilt libwebrtc; a GPU encoder may be).
fn camera_codecs() -> Vec<VideoCodec> {
    let listed = LkRuntime::instance()
        .pc_factory()
        .video_encoder_codecs(VideoEncoderBackend::Auto);
    let mut codecs = vec![VideoCodec::VP9, VideoCodec::VP8];
    if listed.contains(&livekit::webrtc::video_codec::VideoCodec::H264) {
        codecs.push(VideoCodec::H264);
    }
    codecs
}

// ---------------------------------------------------------------------------
// The cases
// ---------------------------------------------------------------------------

/// A second session receives decodable camera frames, per codec.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1; never part of `cargo xtask ci`"]
async fn camera_pattern_is_received_per_codec() {
    if !enabled() {
        return;
    }
    let mut failures = Vec::new();
    for codec in camera_codecs() {
        let room_name = unique_room(&format!("recv-{}", codec.as_str()));
        let (sender, _sender_events) = connect(&room_name, SENDER, None).await;
        let viewer = Viewer::join(&room_name, None).await;
        let camera = match publish(&sender, CAMERA, camera_options(codec)).await {
            Ok(camera) => camera,
            Err(error) => {
                failures.push(format!("{}: {error}", codec.as_str()));
                continue;
            }
        };
        let Some(watched) = viewer.watch(TrackSource::Camera).await else {
            failures.push(format!("{}: the viewer never subscribed", codec.as_str()));
            continue;
        };
        let first = first_frame(&watched).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let fps = rate(&watched, WINDOW).await;
        let size = watched.counter.size();
        println!(
            "RECV {}: first frame {first:?}, {fps:.1} fps decoded, size {size:?}, simulcasted {}, mime {}",
            codec.as_str(),
            watched.publication.simulcasted(),
            watched.publication.mime_type(),
        );
        for stream in sender_streams(&camera).await {
            println!("  sent {stream:?}");
        }
        if first.is_none() || fps < 1.0 {
            failures.push(format!("{}: no decoded frames", codec.as_str()));
        }
        drop(watched);
        drop(camera);
        viewer.close().await;
        let _ = sender.close().await;
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The viewer asks for each layer in turn and the decoded size follows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1; never part of `cargo xtask ci`"]
async fn layers_reported_per_codec() {
    if !enabled() {
        return;
    }
    let mut failures = Vec::new();
    for codec in camera_codecs() {
        let room_name = unique_room(&format!("layers-{}", codec.as_str()));
        let (sender, _sender_events) = connect(&room_name, SENDER, None).await;
        let viewer = Viewer::join(&room_name, None).await;
        let camera = match publish(&sender, CAMERA, camera_options(codec)).await {
            Ok(camera) => camera,
            Err(error) => {
                failures.push(format!("{}: {error}", codec.as_str()));
                continue;
            }
        };
        let Some(watched) = viewer.watch(TrackSource::Camera).await else {
            failures.push(format!("{}: the viewer never subscribed", codec.as_str()));
            continue;
        };
        let _ = first_frame(&watched).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut sizes = Vec::new();
        for quality in [VideoQuality::Low, VideoQuality::Medium, VideoQuality::High] {
            watched.publication.set_video_quality(quality);
            tokio::time::sleep(Duration::from_secs(4)).await;
            let fps = rate(&watched, Duration::from_secs(2)).await;
            let size = watched.counter.size();
            println!(
                "LAYER {} {quality:?}: decoded {size:?} at {fps:.1} fps",
                codec.as_str()
            );
            sizes.push(size);
        }
        println!(
            "  simulcasted {}, sender streams:",
            watched.publication.simulcasted()
        );
        for stream in sender_streams(&camera).await {
            println!("  sent {stream:?}");
        }
        let distinct: HashSet<_> = sizes.iter().flatten().collect();
        if distinct.len() < 2 {
            failures.push(format!(
                "{}: one size for every layer: {sizes:?}",
                codec.as_str()
            ));
        }
        drop(watched);
        drop(camera);
        viewer.close().await;
        let _ = sender.close().await;
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A 1080p30 software VP9 share keeps its frame rate with the camera on; the camera's
/// encoder threads use under half a core.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1; never part of `cargo xtask ci`"]
async fn camera_beside_share_keeps_share_rate() {
    if !enabled() {
        return;
    }
    let mut failures = Vec::new();
    for codec in [VideoCodec::VP9, VideoCodec::VP8] {
        let label = codec.as_str();
        let room_name = unique_room(&format!("beside-{label}"));
        let (sender, _sender_events) = connect(&room_name, SENDER, None).await;
        let viewer = Viewer::join(&room_name, None).await;
        let share = publish(&sender, SHARE, share_options())
            .await
            .expect("the share publishes");
        let share_watched = viewer
            .watch(TrackSource::Screenshare)
            .await
            .expect("the viewer subscribes to the share");
        assert!(
            first_frame(&share_watched).await.is_some(),
            "the share decodes"
        );
        tokio::time::sleep(Duration::from_secs(3)).await;

        let threads_before: HashSet<u32> = thread_ticks().keys().copied().collect();
        let share_alone_cpu = CpuWindow::measure(CPU_WINDOW).await;
        let share_alone = rate(&share_watched, WINDOW).await;
        let share_sent_alone = sender_streams(&share).await;

        let camera = publish(&sender, CAMERA, camera_options(codec))
            .await
            .expect("the camera publishes");
        let camera_watched = viewer
            .watch(TrackSource::Camera)
            .await
            .expect("the viewer subscribes to the camera");
        let _ = first_frame(&camera_watched).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let new_threads: HashSet<u32> = thread_ticks()
            .keys()
            .filter(|tid| !threads_before.contains(tid))
            .copied()
            .collect();
        let both_cpu = CpuWindow::measure(CPU_WINDOW).await;
        let (share_beside, camera_rate) =
            tokio::join!(rate(&share_watched, WINDOW), rate(&camera_watched, WINDOW));
        let camera_encoder = both_cpu.sending(&new_threads);
        let new_total: f64 = both_cpu
            .threads
            .iter()
            .filter(|(tid, _, _)| new_threads.contains(tid))
            .map(|(_, _, percent)| percent)
            .sum();

        println!(
            "BESIDE camera {label}: share {share_alone:.1} fps alone, {share_beside:.1} fps beside; camera {camera_rate:.1} fps at {:?}",
            camera_watched.counter.size()
        );
        println!(
            "  camera encoder threads (new, sending side): {camera_encoder:.1} % of one core; all new threads {new_total:.1} %; process {:.0} % → {:.0} %",
            share_alone_cpu.total(),
            both_cpu.total()
        );
        share_alone_cpu.print("share alone");
        both_cpu.print("share + camera");
        for (tid, name, percent) in both_cpu
            .threads
            .iter()
            .filter(|(tid, _, _)| new_threads.contains(tid))
        {
            println!("    new thread {tid} {name:<20} {percent:6.1} %");
        }
        for stream in &share_sent_alone {
            println!("  share sent alone {stream:?}");
        }
        for stream in sender_streams(&share).await {
            println!("  share sent beside {stream:?}");
        }
        for stream in sender_streams(&camera).await {
            println!("  camera sent {stream:?}");
        }

        if share_beside < share_alone * 0.9 {
            failures.push(format!(
                "{label}: the share fell from {share_alone:.1} to {share_beside:.1} fps"
            ));
        }
        if camera_encoder >= 50.0 {
            failures.push(format!(
                "{label}: the camera's encoder used {camera_encoder:.1} % of one core"
            ));
        }
        if camera_rate < 1.0 {
            failures.push(format!("{label}: the camera decoded nothing"));
        }
        drop(camera_watched);
        drop(share_watched);
        drop(camera);
        drop(share);
        viewer.close().await;
        let _ = sender.close().await;
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A camera frame decrypts in an end-to-end encrypted room; another key decodes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "spike: needs FLUXER_LIVEKIT_TESTS=1; never part of `cargo xtask ci`"]
async fn camera_frame_decrypts_with_e2ee() {
    if !enabled() {
        return;
    }
    let mut failures = Vec::new();
    for codec in [VideoCodec::VP9, VideoCodec::VP8] {
        for (case, viewer_key) in [("same key", SHARED_KEY), ("other key", OTHER_KEY)] {
            let label = format!("{} {case}", codec.as_str());
            let room_name = unique_room(&format!("e2ee-{}", codec.as_str()));
            let (sender, _sender_events) = connect(&room_name, SENDER, Some(SHARED_KEY)).await;
            let viewer = Viewer::join(&room_name, Some(viewer_key)).await;
            let camera = publish(&sender, CAMERA, camera_options(codec))
                .await
                .expect("the camera publishes");
            let Some(watched) = viewer.watch(TrackSource::Camera).await else {
                failures.push(format!("{label}: the viewer never subscribed"));
                continue;
            };
            let first = first_frame(&watched).await;
            let fps = rate(&watched, WINDOW).await;
            let states = viewer.e2ee_states.lock().expect("states").clone();
            println!(
                "E2EE {label}: first frame {first:?}, {fps:.1} fps, size {:?}, states {states:?}",
                watched.counter.size()
            );
            let decoded = first.is_some() && fps >= 1.0;
            match (viewer_key == SHARED_KEY, decoded) {
                (true, false) => failures.push(format!("{label}: nothing decrypted")),
                (false, true) => failures.push(format!("{label}: decoded with the wrong key")),
                _ => {}
            }
            if decoded {
                // The SFU picks a layer without reading the encrypted payload (VP9 SVC needs
                // the dependency descriptor for that): the low layer must still arrive.
                watched.publication.set_video_quality(VideoQuality::Low);
                tokio::time::sleep(Duration::from_secs(4)).await;
                let low_fps = rate(&watched, Duration::from_secs(2)).await;
                let low = watched.counter.size();
                println!("  {label}: low layer decoded {low:?} at {low_fps:.1} fps");
                if low != Some((320, 180)) || low_fps < 1.0 {
                    failures.push(format!("{label}: the low layer gave {low:?}"));
                }
            }
            drop(watched);
            drop(camera);
            viewer.close().await;
            let _ = sender.close().await;
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
