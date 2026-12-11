//! The LiveKit room: [`LiveKitRoom`] is the [`Room`] the application runs on, and [`apm`]
//! wraps WebRTC's audio processing for the runtime (Voice spec §7, plan Voice 13).
//!
//! This is the only file of the workspace that names a LiveKit or WebRTC type; nothing of
//! them is in a public signature.
//!
//! What the room does, each point checked by `tests/livekit_interop.rs` against a real
//! server or by the unit tests below:
//!
//! - It joins with automatic subscription **off**; tracks are received only after
//!   [`Room::set_subscribed`], and no longer after it is taken back.
//! - The signalling URL keeps the endpoint's path prefix (`https://host/livekit` is reached
//!   at `wss://host/livekit/rtc`), see [`signalling_base`].
//! - One microphone track is published at once, **muted**, from a native audio source at
//!   48 kHz, mono or, with `RoomOptions::stereo`, stereo (the original's `forceStereo`,
//!   #1562; [`Room::set_mic_stereo`] publishes it again in the other, keeping its mute and
//!   bitrate), with the original's options: RED on, DTX off, bitrate =
//!   `RoomOptions::max_bitrate` clamped to 8–510 kbit/s; [`Room::set_mic_bitrate`] changes
//!   it on the RTP sender in place (#1561, [`mic_sender_parameters`]). No echo cancellation, noise
//!   suppression or gain control is applied by the source: the frames pushed in have been
//!   through the application's own chain.
//! - Subscribed remote audio comes out as 10 ms frames at 48 kHz (mono; stereo for
//!   screen-share audio and a microphone published with `TF_STEREO`), read from native
//!   audio streams. Nothing is ever played here.
//! - Participants, publications, mutes, active speakers, data packets, reconnects and the
//!   end of the room are mapped to [`RoomEvent`]s, in the order the SDK reports them.
//! - A data packet that arrives before its sender is announced is kept for the announcement
//!   instead of being dropped, see [`EarlyData`]. Without this, what a participant sends the
//!   moment it is connected (its codec advertisement) never reaches those already there.
//! - The round-trip time is measured every [`RTT_PROBE_INTERVAL`] from the nominated ICE
//!   candidate pair. (The original reports the signalling connection's; the SDK measures
//!   that one but does not expose it. Both are the round trip to the same media server.)
//!
//! - With `RoomOptions::e2ee_key` the room is end-to-end encrypted as the original does it
//!   (Voice spec §8, facts §2): one shared key for everyone, derived with PBKDF2-SHA-256
//!   from the UTF-8 bytes of the key string with the salt `LKFrameEncryptionKey`, AES-GCM
//!   frames, ratchet window 0, no failure tolerance. Media frames are encrypted; data
//!   packets are not (the original uses `livekit-client`'s `e2ee` option, which leaves
//!   them in the clear), so codec advertisements stay readable. Whether a participant's
//!   frames decrypt is reported as [`RoomEvent::E2eeState`]: `ok` when the SDK says so,
//!   not `ok` when it says so or, since with no failure tolerance it never does, when an
//!   unmuted subscribed track has not decrypted within [`E2EE_DECRYPT_GRACE`] (see
//!   [`DecryptWatch`]). See [`e2ee_options`].
//!
//! Screen share (Screen share spec §7.3, §8.1):
//!
//! - [`Room::publish_screen`] publishes a screencast `NativeVideoSource` (one that is not a
//!   screencast for a `motion` share, a capture device: [`screen_source_is_screencast`],
//!   Capture card spec §4.4) as source `screen_share` in the stream `"screen_share"`, without simulcast, with the codec, bitrate,
//!   frame rate, degradation preference, scalability mode (AV1 and VP9 only) of the
//!   session's `EncodeParams` ([`screen_video_options`]) and the encoder backend its
//!   "Encoder path" asks for, among those the probe found for the codec
//!   ([`EncoderLists::choose`]; VAAPI H264 on Linux when the build found libva, NVENC when it
//!   found the CUDA headers, spikes §5); with audio, a
//!   48 kHz stereo `screen_share_audio` track at [`SCREEN_AUDIO_BITRATE`], RED on, DTX off
//!   ([`screen_audio_options`]). The room joins with `dynacast` on, as the original, so the
//!   server can pause a share nobody watches.
//! - Pushed frames go to the encoder as I420 at their own size, no faster than the encoding's
//!   frame rate ([`FramePace`]). [`Room::update_screen_encoding`] applies a new frame rate
//!   at once, and a new bitrate ceiling, degradation preference or scalability mode in place
//!   through the published track's RTP sender (#224: the vendored SDK's
//!   `LocalVideoTrack::update_sender_parameters`, [`screen_sender_parameters`]; one the
//!   sender refuses waits for the next publish); a new encoder backend or `motion` takes
//!   effect at the next publish ([`deferred_to_next_publish`]).
//! - Subscribed video is read through a native video stream (one frame queued, the oldest
//!   dropped) and handed on as I420 [`flaxative_video::VideoFrame`]s.
//! - [`RoomEvent::EncoderStats`] every [`ENCODER_STATS_INTERVAL`] from the sender's
//!   statistics: codec, `encoderImplementation`, `powerEfficientEncoder` as the hardware
//!   flag, frame rate and bitrate; [`RoomEvent::ScreenCodecRefused`] once when they name
//!   another codec than the one published (#842, [`refused_codec`]).
//! - [`Room::codec_capabilities`] probes the WebRTC factory once (spikes §1.6): encodable =
//!   what the software and automatic backends list, hardware = what the hardware backend
//!   lists; decodable = the codecs of the receiver's RTP capabilities, which the SDK only
//!   lists for H.264 when its FFmpeg decoder works ([`capabilities_from`]).
//! - With the `mf-encoder` feature on Windows, H.264 is encoded by the GPU's MediaFoundation
//!   encoder (`crate::mf_encoder`) and published through the SDK's pre-encoded path, unless
//!   "Encoder path" prefers software; `pre_encoded` follows WebRTC's keyframe and rate
//!   requests for it, and the codec probe reports that H.264 as hardware (spikes §6).
//!
//! Camera (Camera spec §8.1, *spikes §3*):
//!
//! - [`Room::publish_camera`] publishes a `NativeVideoSource` that is not a screencast
//!   ([`CAMERA_IS_SCREENCAST`]) as source `camera`, track name `camera`, no stream name, with
//!   the options of [`camera_video_options`]: the encoding given explicitly, VP9 and AV1 as
//!   one encoding in the `CameraEncode`'s scalability mode (`L3T3_KEY`), VP8 and H264
//!   simulcast with `livekit-client`'s lower layers, the SDK's own encoder (`Auto`) and its
//!   default degradation preference for a camera. None of the screen share's machinery
//!   (pre-encoded path, encoder self-test, GPU order, encoder statistics) touches it.
//! - Pushed camera frames go to its source as I420, no faster than the encoding's frame
//!   rate ([`FramePace`]); [`Room::update_camera_encoding`] applies a new rate at once, a
//!   new bitrate or layers at the next publish, as for the share.
//! - A camera publication the server removes, or a full reconnect republishes, is reported
//!   like the share's ([`RoomEvent::LocalTrackUnpublished`], [`RoomEvent::LocalTrackPublished`]).
//! - A remote participant is reported as joined once it is *active* (it can receive data),
//!   the point where the original's clients send it their codec advertisement (#125); what
//!   the room learns of it before that waits behind its arrival ([`Arrivals`]).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flaxative_core::voice::camera::{CameraEncode, CameraLayers};
use flaxative_core::voice::{
    CodecCap, Degradation, DisconnectReason, EncodeParams, EncoderBackend, TrackSource, VideoCodec,
    VoiceEvent,
};
use flaxative_video::check::{FrameCheck, StreamCheck, StreamReport};
use flaxative_video::{FrameData, VideoFrame};
use futures_util::StreamExt;
use livekit as lk;
use livekit::options::{AudioEncoding, TrackPublishOptions, VideoEncoding, VideoPreset};
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::prelude::{
    DegradationPreference, I420Buffer, MediaType, VideoBuffer, VideoEncoderBackend, VideoRotation,
};
use livekit::webrtc::stats::{QualityLimitationReason, RtcStats};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit::webrtc::video_stream::native::NativeVideoStream;
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, JoinHandle, JoinSet};
use tokio::time::MissedTickBehavior;
use url::Url;

use crate::room::{
    CameraPublish, CodecCapabilities, FRAME_LEN, Frame10ms, Room, RoomError, RoomEvent,
    RoomOptions, SAMPLE_RATE, ScreenPublish, ScreenSids,
};
use crate::session::{VoiceHandle, VoiceSession};

/// The bitrate of the stream audio track, in bit/s (the original's, facts §3).
pub const SCREEN_AUDIO_BITRATE: u32 = 128_000;

/// The media stream both screen-share tracks belong to (the original's).
pub const SCREEN_SHARE_STREAM: &str = "screen_share";

/// How often [`RoomEvent::EncoderStats`] is reported while a screen share is published.
pub const ENCODER_STATS_INTERVAL: Duration = Duration::from_secs(2);

/// How long a remote participant that never turns active is held back before it is
/// reported as joined anyway (a server or client that does not report the state).
pub const PARTICIPANT_ACTIVE_FALLBACK: Duration = Duration::from_secs(5);

/// Names of the published screen-share tracks. The original sets none and lets
/// `livekit-client` pick; nothing reads them.
const SCREEN_TRACK_NAME: &str = "screen_share";
const SCREEN_AUDIO_TRACK_NAME: &str = "screen_share_audio";

/// The name of the published camera track (Camera spec §8.1).
const CAMERA_TRACK_NAME: &str = "camera";

/// Whether the camera's video source is a screencast: never. libvpx encodes no SVC layer
/// for a screencast source (*spikes §3.4*), and a camera is not one.
const CAMERA_IS_SCREENCAST: bool = false;

/// Whether the screen share's video source is a screencast (Capture card spec §4.4): yes for
/// a screen or a window, as before; no for a `motion` share (a capture card's game feed), so
/// that libwebrtc tunes the encoder for camera-like content and not for screen content. The
/// track's source, name and stream stay the share's ([`screen_video_options`]). The Windows
/// pre-encoded path does not take the flag.
const fn screen_source_is_screencast(params: &EncodeParams) -> bool {
    !params.motion
}

/// Whether going from `old` to `new` changes what only a new publish applies: the encoder
/// backend is chosen when the track is published, and a published video source cannot stop
/// or start being a screencast (`motion`). The rest changes in place
/// ([`sender_update_needed`], #224).
fn deferred_to_next_publish(old: &EncodeParams, new: &EncodeParams) -> bool {
    new.backend != old.backend || new.motion != old.motion
}

/// Whether going from `old` to `new` changes what the published track's RTP sender takes in
/// place (#224: the vendored SDK's `LocalVideoTrack::update_sender_parameters`): the bitrate
/// ceiling, the degradation preference, the scalability mode.
fn sender_update_needed(old: &EncodeParams, new: &EncodeParams) -> bool {
    new.max_bitrate != old.max_bitrate
        || new.degradation != old.degradation
        || new.scalability_mode != old.scalability_mode
}

/// The screen share's RTP sender parameters for `params` (#224), as a publish would set them
/// ([`screen_video_options`]): every encoding's bitrate ceiling and frame rate, the
/// scalability mode for AV1 and VP9 only, and the degradation preference.
fn screen_sender_parameters(
    parameters: &mut lk::webrtc::rtp_parameters::RtpParameters,
    codec: VideoCodec,
    params: &EncodeParams,
) {
    let scalability = params
        .scalability_mode
        .clone()
        .filter(|_| matches!(codec, VideoCodec::Av1 | VideoCodec::Vp9));
    for encoding in &mut parameters.encodings {
        encoding.max_bitrate = Some(u64::from(params.max_bitrate.max(1)));
        encoding.max_framerate = Some(f64::from(params.fps.max(1)));
        if scalability.is_some() {
            encoding.scalability_mode.clone_from(&scalability);
        }
    }
    parameters.set_degradation_preference(match params.degradation {
        Degradation::MaintainResolution => DegradationPreference::MaintainResolution,
        Degradation::MaintainFramerate => DegradationPreference::MaintainFramerate,
        Degradation::Balanced => DegradationPreference::Balanced,
    });
}

/// The lower simulcast layers of a 16:9 camera, low then mid: `livekit-client` 2.22.3's
/// `defaultSimulcastPresets169` (`publishUtils.ts:43`, `VideoPresets.h180`, `.h360`,
/// `options.ts:274-284`), as `(width, height, bit/s, fps)`.
const CAMERA_LAYERS_16_9: [(u32, u32, u64, f64); 2] =
    [(320, 180, 160_000, 20.0), (640, 360, 450_000, 20.0)];

/// The same for a 4:3 camera: `defaultSimulcastPresets43` (`VideoPresets43.h180`, `.h360`,
/// `options.ts:286-296`).
const CAMERA_LAYERS_4_3: [(u32, u32, u64, f64); 2] =
    [(240, 180, 125_000, 20.0), (480, 360, 330_000, 20.0)];

/// Most events kept for a participant that is not active yet; later ones are dropped.
const ARRIVAL_MAX_HELD: usize = 256;

/// The lowest microphone bitrate a room is asked for, in bit/s (as the original).
pub const MIN_MIC_BITRATE: u32 = 8_000;

/// The highest microphone bitrate a room is asked for, in bit/s (Opus's limit, as the
/// original).
pub const MAX_MIC_BITRATE: u32 = 510_000;

/// How often the room measures the round-trip time. The session reports the last
/// measurement every 2 s; measuring twice as often keeps what it reports fresh.
pub const RTT_PROBE_INTERVAL: Duration = Duration::from_secs(1);

/// Name of the published microphone track.
const MIC_TRACK_NAME: &str = "microphone";

/// Events waiting for the session. Control events wait for room in the queue; audio frames
/// beyond it are dropped (it holds several hundred milliseconds of every subscribed track).
const EVENT_QUEUE: usize = 1024;

/// How long leaving a room may take before the room is abandoned as it is.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Closes a room's peer connections when dropped: at the end of a leave, which closes them
/// itself unless it timed out or was cancelled before it got to them (it unpublishes the
/// tracks and ends the SDK's tasks first, and either can hang). A connection given up on
/// unclosed would be freed with libwebrtc still running it, whose signalling thread then
/// calls into the freed observer (SIGSEGV, #1572). Closing closed connections does nothing.
struct ClosePeerConnections(Arc<lk::Room>);

impl Drop for ClosePeerConnections {
    fn drop(&mut self) {
        self.0.close_peer_connections();
    }
}

/// How long one round-trip measurement may take.
const STATS_TIMEOUT: Duration = Duration::from_secs(1);

impl VoiceSession {
    /// Starts a session on a [`LiveKitRoom::warmed_up`] room, as the application runs one.
    /// Must be called inside a tokio runtime; see [`VoiceSession::spawn`].
    pub fn livekit(events: mpsc::Sender<VoiceEvent>) -> VoiceHandle {
        Self::spawn(LiveKitRoom::warmed_up(), events)
    }
}

/// How long an unmuted, subscribed track of an encrypted room may go without decrypting
/// before its participant is reported as not decrypting. Frames flow every 20 ms and the
/// first one decrypts at once with the right key; the margin covers the subscription
/// being set up.
pub const E2EE_DECRYPT_GRACE: Duration = Duration::from_secs(3);

/// How long a data packet whose sender is not announced yet waits for the announcement.
const EARLY_DATA_HOLD: Duration = Duration::from_secs(2);

/// How long after a participant's announcement the packets kept for it wait for a second
/// announcement, which would make their sender uncertain.
const EARLY_DATA_SETTLE: Duration = Duration::from_millis(150);

/// Most packets kept for an announcement; the oldest go first.
const EARLY_DATA_MAX_PACKETS: usize = 32;

/// Most payload bytes kept for an announcement; the oldest packets go first.
const EARLY_DATA_MAX_BYTES: usize = 256 * 1024;

/// A [`Room`] on a LiveKit media server.
///
/// Joined, left and joined again any number of times; see the module documentation for how
/// it joins and what it publishes.
///
/// The room keeps the SDK's WebRTC runtime (its peer connection factory) alive for as long
/// as it lives, and [`LiveKitRoom::warmed_up`] starts it in the background when the room is
/// made. The SDK makes that runtime
/// on the first connect and drops it with the last room, so without this every join paid
/// for building it — the audio processing module, the codec factories and their hardware
/// probes — before the first signalling byte: about 800 ms on the developer machine the
/// end-to-end test runs on (`apps/flaxative/tests/voice_livekit.rs`), and it blocked one of
/// tokio's worker threads meanwhile.
pub struct LiveKitRoom {
    joined: Option<Joined>,
    runtime: Arc<WebRtcRuntime>,
}

impl Default for LiveKitRoom {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether a [`LiveKitRoom`] has made the SDK's WebRTC runtime yet (in this process, at
/// some point). For tests and diagnostics; a join does not need to wait for it.
#[must_use]
pub fn webrtc_runtime_ready() -> bool {
    WEBRTC_READY.load(std::sync::atomic::Ordering::Acquire)
}

static WEBRTC_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set when WebRTC handed a subscribed audio track no audio at all (#931), even after its
/// audio device was started again in the call ([`restart_webrtc_audio_device`]): the next
/// join makes the runtime again instead of reusing it ([`WebRtcRuntime::remake`]).
static WEBRTC_AUDIO_STALLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// How many times the runtime was made again (#931).
static RUNTIME_REMADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Says that WebRTC handed a subscribed audio track no audio at all, even after its audio
/// device was started again, so the next join makes the WebRTC runtime again (#931). The
/// rooms call it themselves; public for the tests that stand in for that failure.
#[doc(hidden)]
pub fn webrtc_audio_stalled() {
    WEBRTC_AUDIO_STALLED.store(true, std::sync::atomic::Ordering::Release);
}

/// How many times a join made the WebRTC runtime again after [`webrtc_audio_stalled`]
/// (#931). For tests and diagnostics.
#[must_use]
pub fn webrtc_runtime_remade() -> usize {
    RUNTIME_REMADE.load(std::sync::atomic::Ordering::Acquire)
}

/// How many times WebRTC's audio device was started again in a call (#931).
static AUDIO_DEVICE_RESTARTED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// How many times WebRTC's audio device was started again in a call because the subscribed
/// audio tracks received no audio (#931, [`restart_webrtc_audio_device`]). For tests and
/// diagnostics.
#[must_use]
pub fn webrtc_audio_device_restarted() -> usize {
    AUDIO_DEVICE_RESTARTED.load(std::sync::atomic::Ordering::Acquire)
}

/// Starts the audio device of the process's WebRTC runtime again, in the call (#931).
///
/// Remote tracks receive audio only while that device (the SDK's synthetic one: the
/// application plays the audio itself) pulls it from them, every 10 ms. libwebrtc
/// terminates the device when the factory's last peer connection goes; the vendored SDK now
/// initialises it again for the next one (`third_party/webrtc-sys/PATCHES.md`), and this is
/// the recovery for a device found stopped anyway: `start_playout` initialises a terminated
/// device again and starts its playout, which does nothing to one that runs. Logged at
/// `warn`; returns whether the device accepted it.
async fn restart_webrtc_audio_device(why: &'static str) -> bool {
    tracing::warn!(
        since_join_ms = crate::trace::ms(),
        why,
        "voice: starting WebRTC's audio device again, in the call (#931)"
    );
    AUDIO_DEVICE_RESTARTED.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    // Counted for `main` (#1389): `shut_down_runtime` may abandon the blocking pool while
    // this is in libwebrtc's audio device.
    let running = WarmUpRunning::start();
    let started = tokio::task::spawn_blocking(move || {
        let _running = running;
        use lk::webrtc::peer_connection_factory::native::PeerConnectionFactoryExt as _;
        lk::rtc_engine::lk_runtime::LkRuntime::instance()
            .pc_factory()
            .start_playout()
    })
    .await
    .unwrap_or(false);
    if !started {
        tracing::warn!("voice: WebRTC's audio device could not be started again (#931)");
    }
    started
}

/// How long the end of a [`LiveKitRoom::warmed_up`] room, or [`wait_for_webrtc_warm_up`],
/// waits for its warm-up thread. Loading the GPU drivers takes about a second, and up to half
/// a minute with several processes loading them at once on a loaded machine (#1367); a driver
/// that never returns is not waited for forever.
pub const WEBRTC_WARM_UP_WAIT: Duration = Duration::from_secs(60);

/// What of the warm-ups is not over yet, process-wide: each warm-up thread until it ends, each
/// room that started one, from the start of its end until its `WebRtcRuntime` has dropped
/// everything it kept, each blocking task that makes the runtime again or starts its audio
/// device again (#931), and each screen share's encoder thread (these two counted since
/// #1389). See [`wait_for_webrtc_warm_up`].
static WARM_UPS_RUNNING: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
static WARM_UP_ENDED: std::sync::Condvar = std::sync::Condvar::new();

/// Counts a warm-up thread, or the room that started it, in [`WARM_UPS_RUNNING`] for as long
/// as it is held, also through a panic.
struct WarmUpRunning;

impl WarmUpRunning {
    fn start() -> Self {
        *WARM_UPS_RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        Self
    }
}

impl Drop for WarmUpRunning {
    fn drop(&mut self) {
        let mut running = WARM_UPS_RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *running = running.saturating_sub(1);
        WARM_UP_ENDED.notify_all();
    }
}

/// Waits, at most `limit`, until no [`LiveKitRoom::warmed_up`] warm-up thread runs in the
/// process, every such room that started going has finished (its WebRTC runtime dropped), and
/// no #931 remake of the runtime or restart of its audio device runs on the blocking pool, and
/// no screen share's encoder thread runs;
/// returns whether that is so. A room still held, its warm-up done, does not count.
///
/// The process must not exit while one runs (#1367): it loads the GPU drivers (libwebrtc's
/// factory, VAAPI, NVENC/CUDA, Vulkan for the codec probe), and `exit` running those
/// drivers' destructors on the main thread while that thread is still loading or initialising
/// them crashes the process (a SIGSEGV in the VAAPI driver, `pure virtual method called` in
/// LLVM's static constructors). A room waits for its own thread when it goes; this is for
/// `main`, whose runtime may have been abandoned while its room was still going, and whose
/// `exit` must not overlap the end of the factory the room kept either.
pub fn wait_for_webrtc_warm_up(limit: Duration) -> bool {
    let running = WARM_UPS_RUNNING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (running, _) = WARM_UP_ENDED
        .wait_timeout_while(running, limit, |running| *running > 0)
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *running == 0
}

/// A warm-up thread, finished once its `done` channel is closed.
struct WarmUpThread {
    done: std::sync::mpsc::Receiver<()>,
    thread: std::thread::JoinHandle<()>,
}

impl WarmUpThread {
    /// Waits, at most `limit`, for the thread to end.
    fn finish(self, limit: Duration) {
        match self.done.recv_timeout(limit) {
            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                // Its work is done; what is left is the thread's own end.
                let _ = self.thread.join();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    waited_ms = limit.as_millis(),
                    "voice: the WebRTC warm-up is still running; left behind"
                );
            }
        }
    }
}

/// Where a room keeps the SDK's WebRTC runtime.
type RuntimeSlot = std::sync::Mutex<Option<Arc<lk::rtc_engine::lk_runtime::LkRuntime>>>;

/// The SDK's WebRTC runtime, once the warm-up made it.
///
/// Fields drop in this order, after `Drop::drop` waited for the warm-up thread: `slot` (the
/// runtime the room kept, and with it, when it is the last holder, libwebrtc's factory) comes
/// before `ending`, so [`wait_for_webrtc_warm_up`] returns only once that is gone.
#[derive(Default)]
struct WebRtcRuntime {
    /// Shared with the warm-up thread, which holds it weakly: this, and so the wait for that
    /// thread when it goes, is never dropped on that thread.
    slot: Arc<RuntimeSlot>,
    /// The warm-up thread, waited for when this goes ([`wait_for_webrtc_warm_up`] says why).
    warm_up: std::sync::Mutex<Option<WarmUpThread>>,
    /// Set as the room starts going: the warm-up thread then keeps nothing and skips the
    /// codec probe.
    gone: Arc<std::sync::atomic::AtomicBool>,
    /// Counts this room in [`WARM_UPS_RUNNING`] from the start of its `Drop` (when it started
    /// a warm-up) until everything above has dropped: the warm-up thread's own count may
    /// reach zero while this is still joining it and dropping the kept runtime.
    ending: Option<WarmUpRunning>,
}

impl WebRtcRuntime {
    /// Starts making the runtime on a thread of its own. A connect that comes first waits
    /// for it inside the SDK (which holds its lock while making it) instead of making a
    /// second one. Dropping the runtime waits for the thread, which skips the codec probe once
    /// the room is going.
    fn warm_up() -> Arc<Self> {
        let runtime = Arc::new(Self {
            slot: Arc::default(),
            warm_up: std::sync::Mutex::default(),
            gone: Arc::default(),
            ending: None,
        });
        let slot = Arc::downgrade(&runtime.slot);
        let gone = Arc::clone(&runtime.gone);
        let (done, ended) = std::sync::mpsc::channel::<()>();
        let running = WarmUpRunning::start();
        let spawned = std::thread::Builder::new()
            .name("fluxer-webrtc-init".to_owned())
            .spawn(move || {
                // Dropped last, once everything below (and what it dropped) is done.
                let _ending = (done, running);
                let started = Instant::now();
                let made = lk::rtc_engine::lk_runtime::LkRuntime::instance();
                tracing::info!(
                    took_ms = started.elapsed().as_millis(),
                    "voice: WebRTC runtime ready"
                );
                let is_gone = || gone.load(std::sync::atomic::Ordering::Acquire);
                // A room that is going waits for this thread: nobody asks for the codecs.
                if is_gone() {
                    return;
                }
                match slot.upgrade() {
                    Some(kept) => keep(&kept, made),
                    None => return,
                }
                // The session asks for the codecs right after its first join; without
                // this, it would wait for the probe there.
                if !is_gone() {
                    probed_codecs();
                }
            });
        match spawned {
            Ok(thread) => {
                *runtime
                    .warm_up
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(WarmUpThread {
                    done: ended,
                    thread,
                });
            }
            Err(error) => {
                // The first connect makes it instead, as the SDK would. (The closure, and
                // the count of running warm-ups with it, is dropped.)
                tracing::warn!(%error, "voice: the WebRTC runtime is not made in advance");
            }
        }
        runtime
    }

    /// Keeps `runtime` for the life of the room.
    fn keep(&self, runtime: Arc<lk::rtc_engine::lk_runtime::LkRuntime>) {
        keep(&self.slot, runtime);
    }

    /// Makes a new runtime and keeps it instead of the current one (#931), once WebRTC handed
    /// a subscribed track no audio at all, even after the in-call restart of its audio device
    /// ([`webrtc_audio_stalled`]); a last resort. Called between rooms
    /// only. The SDK hands out its current runtime for as long as anything holds it, so it is
    /// told to forget it (a patch of the vendored SDK, `LkRuntime::forget_instance`); the old
    /// one goes once its last holder lets go.
    async fn remake(&self) {
        let old = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .map(|old| Arc::downgrade(&old));
        let started = Instant::now();
        // Counted for `main` like a warm-up (#1389): `shut_down_runtime` may abandon the
        // blocking pool while this loads the GPU drivers.
        let running = WarmUpRunning::start();
        let made = tokio::task::spawn_blocking(move || {
            let _running = running;
            lk::rtc_engine::lk_runtime::LkRuntime::forget_instance();
            lk::rtc_engine::lk_runtime::LkRuntime::instance()
        })
        .await;
        match made {
            Ok(runtime) => {
                self.keep(runtime);
                RUNTIME_REMADE.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                tracing::info!(
                    took_ms = started.elapsed().as_millis(),
                    old_still_held = old.is_some_and(|old| old.strong_count() > 0),
                    "voice: WebRTC runtime made again: its audio device had stopped handing \
                     out remote audio (#931)"
                );
            }
            Err(error) => {
                tracing::warn!(%error, "voice: the WebRTC runtime could not be made again");
            }
        }
    }

    /// Whether the runtime has been made.
    fn is_ready(&self) -> bool {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }
}

impl Drop for WebRtcRuntime {
    /// The room is gone: its warm-up thread must not outlive it, or the process could exit
    /// while that thread loads the GPU drivers (#1367).
    fn drop(&mut self) {
        self.gone.store(true, std::sync::atomic::Ordering::Release);
        let warm_up = self
            .warm_up
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(warm_up) = warm_up {
            // Counted before the thread's own count can go.
            self.ending = Some(WarmUpRunning::start());
            warm_up.finish(WEBRTC_WARM_UP_WAIT);
        }
        // Then the fields, in their order: the kept runtime before `ending`.
    }
}

/// Keeps `runtime` in a room's `slot`.
fn keep(slot: &RuntimeSlot, runtime: Arc<lk::rtc_engine::lk_runtime::LkRuntime>) {
    WEBRTC_READY.store(true, std::sync::atomic::Ordering::Release);
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(runtime);
}

impl std::fmt::Debug for LiveKitRoom {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LiveKitRoom")
            .field("joined", &self.joined.is_some())
            .field("webrtc_ready", &self.runtime.is_ready())
            .finish()
    }
}

impl LiveKitRoom {
    /// A room that is not joined to anything. The WebRTC runtime is made by the first
    /// connect and kept from then on; [`LiveKitRoom::warmed_up`] makes it in advance.
    #[must_use]
    pub fn new() -> Self {
        Self {
            joined: None,
            runtime: Arc::new(WebRtcRuntime::default()),
        }
    }

    /// A room that starts making the WebRTC runtime at once, on a thread of its own, so that
    /// the first join does not wait for it (see [`LiveKitRoom`]), then probes the video
    /// codecs on that thread, so that the session does not wait for
    /// [`Room::codec_capabilities`] after its first join either. What the application uses.
    #[must_use]
    pub fn warmed_up() -> Self {
        Self {
            joined: None,
            runtime: WebRtcRuntime::warm_up(),
        }
    }

    /// Bytes the connection has received from the media server so far, everything counted
    /// (media, data, connectivity checks); `None` when no room is joined or the question got
    /// no answer.
    ///
    /// A diagnostic. The interop test uses it to tell a track the server stopped sending
    /// from one that still arrives and is not read.
    pub async fn bytes_received(&self) -> Option<u64> {
        let room = &self.joined.as_ref()?.room;
        let stats = tokio::time::timeout(STATS_TIMEOUT, room.get_stats())
            .await
            .ok()?
            .ok()?;
        Some(
            transport_bytes_received(&stats.publisher_stats)
                + transport_bytes_received(&stats.subscriber_stats),
        )
    }
}

/// A connection: kept from the moment the server accepted it, so that an attempt abandoned
/// half-way (before the microphone is published) is still cleaned up by `disconnect`.
struct Joined {
    room: Arc<lk::Room>,
    mic: Option<Microphone>,
    /// Forwards the SDK's events; owns the tasks reading the subscribed tracks.
    pump: Option<JoinHandle<()>>,
    /// The session's event stream, for what the room reports itself (encoder statistics).
    events: Option<mpsc::Sender<RoomEvent>>,
    /// The published screen share.
    screen: Option<ScreenShare>,
    /// The published camera.
    camera: Option<CameraTrack>,
    /// Sids of screen-share and camera tracks this room is unpublishing itself: the SDK reports them
    /// like a removal by the server, and the pump does not pass those on.
    unpublishing: Arc<Mutex<HashSet<String>>>,
}

/// The published screen share. Its publications are looked up by source when needed: a
/// full reconnect republishes them under new sids.
struct ScreenShare {
    codec: VideoCodec,
    params: EncodeParams,
    /// The published video track: its RTP sender takes encoding changes in place (#224).
    track: lk::track::LocalVideoTrack,
    source: NativeVideoSource,
    audio: Option<NativeAudioSource>,
    /// A stream audio frame with sound went into `audio` (logged once).
    audio_heard: bool,
    pace: FramePace,
    /// `FLUXER_FRAME_CHECK=1` (#589): the frames handed to the encoder, checked.
    check: Option<StreamCheck>,
    /// Reports the encoder's statistics.
    stats: Option<JoinHandle<()>>,
    /// The share's own H.264 encoder, when it goes through the pre-encoded path.
    #[cfg(all(windows, feature = "mf-encoder"))]
    encoder: Option<pre_encoded::EncoderThread>,
    /// The name the statistics give that encoder.
    #[cfg(all(windows, feature = "mf-encoder"))]
    upstream: Option<Arc<Mutex<String>>>,
}

impl Drop for ScreenShare {
    fn drop(&mut self) {
        if let Some(stats) = &self.stats {
            stats.abort();
        }
    }
}

/// The published camera (Camera spec §8.1). Its publication is looked up by source when
/// needed: a full reconnect republishes it under a new sid.
struct CameraTrack {
    codec: VideoCodec,
    encode: CameraEncode,
    source: NativeVideoSource,
    pace: FramePace,
    /// A frame the encoder could not take was logged at `warn` (once a publication).
    warned_malformed: bool,
}

/// The published microphone track.
struct Microphone {
    source: NativeAudioSource,
    publication: lk::publication::LocalTrackPublication,
    /// The published track, whose RTP sender takes a new bitrate ceiling in place (#1561).
    track: lk::track::LocalAudioTrack,
    /// Published in two channels (#1562): its source takes two and the track is marked
    /// stereo, so the encoder sends both.
    stereo: bool,
    /// The bitrate ceiling its sender holds, in bit/s: what it is published with again.
    bitrate: u32,
}

impl Microphone {
    /// Publishes a microphone track, in two channels or one, at `max_bitrate`, muted or not.
    async fn publish(
        participant: &lk::participant::LocalParticipant,
        stereo: bool,
        max_bitrate: u32,
        muted: bool,
    ) -> Result<Self, lk::RoomError> {
        let source = NativeAudioSource::new(
            // The frames come out of the application's own chain; WebRTC adds nothing.
            AudioSourceOptions {
                echo_cancellation: false,
                noise_suppression: false,
                auto_gain_control: false,
            },
            SAMPLE_RATE,
            if stereo { 2 } else { 1 },
            // No queue: every frame pushed is 10 ms and goes straight to the encoder, so
            // the session's task never waits on it and no latency is added.
            0,
        );
        let track = lk::track::LocalAudioTrack::create_audio_track(
            MIC_TRACK_NAME,
            RtcAudioSource::Native(source.clone()),
        );
        if muted {
            track.mute();
        }
        let publication = participant
            .publish_track(
                lk::track::LocalTrack::Audio(track.clone()),
                microphone_options(max_bitrate, stereo),
            )
            .await?;
        Ok(Self {
            source,
            publication,
            track,
            stereo,
            bitrate: clamp_mic_bitrate(max_bitrate),
        })
    }
}

impl Room for LiveKitRoom {
    async fn connect(
        &mut self,
        url: &Url,
        token: &SecretString,
        options: RoomOptions,
    ) -> Result<mpsc::Receiver<RoomEvent>, RoomError> {
        // The session leaves before it joins again; this covers a caller that does not.
        self.disconnect().await;
        if WEBRTC_AUDIO_STALLED.swap(false, std::sync::atomic::Ordering::AcqRel) {
            // A last resort (#931): the in-call restart of the audio device did not help.
            self.runtime.remake().await;
        }

        let base = signalling_base(url)?;

        let mut room_options = lk::RoomOptions::default();
        room_options.auto_subscribe = false;
        room_options.adaptive_stream = false;
        // As the original: the server may pause a screen share nobody watches.
        room_options.dynacast = true;
        // The deprecated `e2ee` and not `encryption`: the latter encrypts data packets too,
        // which the original's clients would not read (see `e2ee_options`).
        #[allow(deprecated)]
        {
            room_options.e2ee = options.e2ee_key.as_ref().map(e2ee_options);
        }

        let host = crate::trace::host_of(url);
        tracing::info!(
            since_join_ms = crate::trace::ms(),
            %host,
            encrypted = options.e2ee_key.is_some(),
            webrtc_ready = self.runtime.is_ready(),
            "voice: room connecting"
        );
        let started = std::time::Instant::now();
        let (room, sdk_events) = lk::Room::connect(&base, token.expose_secret(), room_options)
            .await
            .map_err(|error| {
                let error = describe(&error, token);
                tracing::warn!(
                    since_join_ms = crate::trace::ms(),
                    took_ms = started.elapsed().as_millis(),
                    %host,
                    %error,
                    "voice: room connection failed"
                );
                error
            })?;
        tracing::info!(
            since_join_ms = crate::trace::ms(),
            took_ms = started.elapsed().as_millis(),
            %host,
            single_pc = room.is_single_peer_connection_active(),
            participants = room.remote_participants().len(),
            "voice: room joined (signalling and media transport connected)"
        );
        if !self.runtime.is_ready() {
            self.runtime
                .keep(lk::rtc_engine::lk_runtime::LkRuntime::instance());
        }
        let joined = self.joined.insert(Joined {
            room: Arc::new(room),
            mic: None,
            pump: None,
            events: None,
            screen: None,
            camera: None,
            unpublishing: Arc::default(),
        });

        // The microphone: published at once and muted, so that unmuting is instant.
        let publishing = std::time::Instant::now();
        let published = Microphone::publish(
            &joined.room.local_participant(),
            options.stereo,
            options.max_bitrate,
            true,
        )
        .await;
        let mic = match published {
            Ok(mic) => mic,
            Err(error) => {
                let error = describe(&error, token);
                tracing::warn!(
                    since_join_ms = crate::trace::ms(),
                    %error,
                    "voice: the microphone track could not be published"
                );
                // A room without a microphone track is not what was asked for: leave it.
                self.disconnect().await;
                return Err(error);
            }
        };
        tracing::info!(
            since_join_ms = crate::trace::ms(),
            took_ms = publishing.elapsed().as_millis(),
            channels = if options.stereo { 2 } else { 1 },
            "voice: microphone published (muted)"
        );
        // Borrowed again (the error path above needed `self`); it is the same connection.
        let Some(joined) = self.joined.as_mut() else {
            return Err(RoomError::new("the room was left while joining"));
        };
        tracing::info!(
            "voice: microphone bitrate {} kbit/s",
            clamp_mic_bitrate(options.max_bitrate) / 1000
        );
        joined.mic = Some(mic);

        let encrypted = options.e2ee_key.is_some();
        let (events, receiver) = mpsc::channel(EVENT_QUEUE);
        joined.events = Some(events.clone());
        let pump = Pump {
            decrypt: DecryptWatch::new(encrypted),
            room: Arc::clone(&joined.room),
            sdk_events,
            events,
            streams: JoinSet::new(),
            stream_handles: HashMap::new(),
            early: EarlyData::default(),
            arrivals: Arrivals::default(),
            unpublishing: Arc::clone(&joined.unpublishing),
        };
        joined.pump = Some(tokio::spawn(pump.run()));
        Ok(receiver)
    }

    async fn disconnect(&mut self) {
        let Some(mut joined) = self.joined.take() else {
            return;
        };
        // First the pump, so that the room's own "disconnected" is not reported for a
        // leave the session asked for.
        if let Some(pump) = joined.pump.take() {
            pump.abort();
        }
        // The share's and the camera's tracks go with the room; the statistics stop now.
        drop(joined.screen.take());
        drop(joined.camera.take());
        // Whatever becomes of the leave (done, timed out, or this future dropped halfway by
        // a quit), the peer connections are closed when it is over (#1572).
        let _closing = ClosePeerConnections(Arc::clone(&joined.room));
        match tokio::time::timeout(CLOSE_TIMEOUT, joined.room.close()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::debug!(%error, "leaving the room reported an error"),
            Err(_) => tracing::warn!("leaving the room timed out"),
        }
    }

    async fn set_mic_muted(&mut self, muted: bool) -> Result<(), RoomError> {
        let mic = self
            .joined
            .as_ref()
            .and_then(|joined| joined.mic.as_ref())
            .ok_or_else(|| RoomError::new("no microphone track is published"))?;
        if muted {
            mic.publication.mute();
        } else {
            mic.publication.unmute();
        }
        Ok(())
    }

    async fn set_mic_bitrate(&mut self, max_bitrate: u32) -> Result<(), RoomError> {
        let mic = self
            .joined
            .as_mut()
            .and_then(|joined| joined.mic.as_mut())
            .ok_or_else(|| RoomError::new("no microphone track is published"))?;
        let bitrate = clamp_mic_bitrate(max_bitrate);
        mic.track
            .update_sender_parameters(|parameters| mic_sender_parameters(parameters, bitrate))
            .map_err(|error| {
                RoomError::new(format!(
                    "the microphone's sender refused the bitrate: {}",
                    error.message
                ))
            })?;
        // What the sender holds now, read back: what the encoder is held to.
        let applied = mic
            .track
            .sender_parameters()
            .and_then(|parameters| parameters.encodings.first()?.max_bitrate)
            .unwrap_or(u64::from(bitrate));
        mic.bitrate = bitrate;
        tracing::info!("voice: microphone bitrate {} kbit/s", applied / 1000);
        Ok(())
    }

    async fn set_mic_stereo(&mut self, stereo: bool) -> Result<(), RoomError> {
        let joined = self
            .joined
            .as_mut()
            .ok_or_else(|| RoomError::new("no microphone track is published"))?;
        let (muted, bitrate, sid) = match &joined.mic {
            Some(mic) if mic.stereo == stereo => return Ok(()),
            Some(mic) => (
                mic.publication.is_muted(),
                mic.bitrate,
                mic.publication.sid(),
            ),
            None => return Err(RoomError::new("no microphone track is published")),
        };
        // Break before make, as the original's republish: listeners never get two
        // microphones of one participant. They see the old track go and the new one come.
        let participant = joined.room.local_participant();
        joined.mic = None;
        match tokio::time::timeout(CLOSE_TIMEOUT, participant.unpublish_track(&sid)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::debug!(%error, "unpublishing the microphone failed"),
            Err(_) => tracing::warn!("unpublishing the microphone timed out"),
        }
        let error = match Microphone::publish(&participant, stereo, bitrate, muted).await {
            Ok(mic) => {
                tracing::info!(
                    channels = if stereo { 2 } else { 1 },
                    muted,
                    "voice: microphone published again"
                );
                joined.mic = Some(mic);
                return Ok(());
            }
            Err(error) => error.to_string(),
        };
        tracing::warn!(%error, stereo, "voice: the microphone could not be published again");
        // Not without a microphone: the one it was.
        match Microphone::publish(&participant, !stereo, bitrate, muted).await {
            Ok(mic) => joined.mic = Some(mic),
            Err(again) => {
                tracing::warn!(error = %again, "voice: the microphone is not published");
            }
        }
        Err(RoomError::new(format!(
            "the microphone could not be published again: {error}"
        )))
    }

    async fn set_subscribed(
        &mut self,
        identity: &str,
        sid: &str,
        subscribed: bool,
    ) -> Result<(), RoomError> {
        let joined = self
            .joined
            .as_ref()
            .ok_or_else(|| RoomError::new("no room is joined"))?;
        let track_sid = lk::id::TrackSid::try_from(sid.to_owned())
            .map_err(|_| RoomError::new("not a track id"))?;
        let participants = joined.room.remote_participants();
        let publication = participants
            .get(&lk::id::ParticipantIdentity::from(identity.to_owned()))
            .and_then(|participant| participant.get_track_publication(&track_sid))
            .ok_or_else(|| RoomError::new("the track is not published any more"))?;
        publication.set_subscribed(subscribed);
        Ok(())
    }

    async fn publish_data(
        &mut self,
        topic: &str,
        payload: Vec<u8>,
        reliable: bool,
    ) -> Result<(), RoomError> {
        let joined = self
            .joined
            .as_ref()
            .ok_or_else(|| RoomError::new("no room is joined"))?;
        joined
            .room
            .local_participant()
            .publish_data(lk::DataPacket {
                payload,
                topic: Some(topic.to_owned()),
                reliable,
                destination_identities: Vec::new(),
            })
            .await
            // The error names the failure, never the payload.
            .map_err(|error| RoomError::new(error.to_string()))
    }

    async fn restart_audio_device(&mut self) {
        if self.joined.is_some() {
            restart_webrtc_audio_device("no subscribed audio track delivers audio").await;
        }
    }

    async fn push_mic(&mut self, frame: Frame10ms) {
        let Some(mic) = self.joined.as_ref().and_then(|joined| joined.mic.as_ref()) else {
            return;
        };
        let channels = if mic.stereo { 2 } else { 1 };
        let Some(samples) = mic_samples(&frame, channels) else {
            return;
        };
        let frame = AudioFrame {
            data: samples,
            sample_rate: SAMPLE_RATE,
            num_channels: u32::from(channels),
            samples_per_channel: FRAME_LEN as u32,
        };
        // A frame the encoder did not take is a dropout, not something to stop for.
        let _ = mic.source.capture_frame(&frame).await;
    }

    async fn codec_capabilities(&mut self) -> CodecCapabilities {
        // Making the runtime (if no room did yet) takes a while and blocks.
        #[cfg_attr(not(all(windows, feature = "mf-encoder")), allow(unused_mut))]
        let mut capabilities = if let Some(probe) = CODEC_PROBE.get() {
            probe.capabilities.clone()
        } else {
            match tokio::task::spawn_blocking(probed_codecs).await {
                Ok(capabilities) => capabilities,
                Err(error) => {
                    tracing::warn!(%error, "voice: the codec probe failed; no video codecs");
                    CodecCapabilities::default()
                }
            }
        };
        #[cfg(all(windows, feature = "mf-encoder"))]
        windows_encoder::adjust(&mut capabilities);
        capabilities
    }

    async fn publish_screen(&mut self, publish: ScreenPublish) -> Result<ScreenSids, RoomError> {
        if self
            .joined
            .as_ref()
            .is_some_and(|joined| joined.screen.is_some())
        {
            // Not what the session does; one share at a time all the same.
            self.unpublish_screen().await;
        }
        let joined = self
            .joined
            .as_mut()
            .ok_or_else(|| RoomError::new("no room is joined"))?;
        let ScreenPublish {
            codec,
            params,
            with_audio,
        } = publish;
        let participant = joined.room.local_participant();
        let lists = encoder_lists().await;
        let layers = params.scalability_mode.as_deref();
        let encoder = lists.choose(params.backend, codec, layers);
        if let Some(reason) = lists.software_reason(params.backend, codec, layers) {
            // #1163: why this share is not encoded in hardware, before it is published.
            tracing::info!(
                ?codec,
                encoder_path = ?params.backend,
                scalability_mode = layers.unwrap_or("none"),
                hardware_codecs = ?lists.hardware,
                nvenc = ?lists.nvenc,
                vaapi = ?lists.vaapi,
                reason,
                "voice: the screen share is encoded in software"
            );
        }
        // Which GPU's encoder is tried first, then which (#857): logged once per share.
        let ordered_gpus = crate::gpu::install_order(params.encoder_gpu.as_deref(), params.backend);

        // Hardware H.264 on Windows (#229, #888): only when the "Encoder path" allows it
        // (`hwenc::allowed`: "Prefer hardware" for now), and only encoders whose self-test
        // passed, in the GPU order. Never waits more than `hwenc::PUBLISH_WAIT`: what is not
        // found or tested yet is, in the background, for the next share; this one is software.
        #[cfg(all(windows, feature = "mf-encoder"))]
        let plan = {
            drop(ordered_gpus);
            let allowed = crate::hwenc::allowed(params.backend);
            if let Some(events) = &joined.events {
                windows_encoder::listen(events.clone(), allowed);
            }
            let config = pre_encoded::EncoderConfig {
                width: params.width.max(2) & !1,
                height: params.height.max(2) & !1,
                fps: params.fps.max(1),
                bitrate_bps: params.max_bitrate.max(1),
            };
            if allowed && codec != VideoCodec::H264 {
                // Chosen before hardware H.264 was known (the codecs said software): found
                // and tested in the background, so that the next share can be H.264.
                crate::hwenc::manager().prepare(config);
            }
            if allowed && codec == VideoCodec::H264 {
                let picked = params.encoder_gpu.clone();
                let plan = tokio::task::spawn_blocking(move || {
                    crate::hwenc::manager().plan(
                        config,
                        picked.as_deref(),
                        crate::hwenc::PUBLISH_WAIT,
                    )
                })
                .await
                .unwrap_or_default();
                if let Some(reason) = &plan.reason {
                    tracing::info!(%reason, "voice: the screen share uses the software encoder");
                }
                plan
            } else {
                crate::hwenc::manager::Plan::default()
            }
        };
        #[cfg(all(windows, feature = "mf-encoder"))]
        let pre_encoded = !plan.steps.is_empty();
        #[cfg(not(all(windows, feature = "mf-encoder")))]
        let pre_encoded = {
            drop(ordered_gpus);
            false
        };
        let resolution = VideoResolution {
            width: params.width.max(2),
            height: params.height.max(2),
        };
        let source = if pre_encoded {
            NativeVideoSource::new_encoded(resolution)
        } else {
            NativeVideoSource::new(resolution, screen_source_is_screencast(&params))
        };
        #[cfg_attr(not(all(windows, feature = "mf-encoder")), allow(unused_mut))]
        let mut options = screen_video_options(codec, &params, encoder.backend);
        #[cfg(all(windows, feature = "mf-encoder"))]
        if pre_encoded {
            options = pre_encoded::pre_encoded_options(options);
        }
        let track = lk::track::LocalVideoTrack::create_video_track(
            SCREEN_TRACK_NAME,
            RtcVideoSource::Native(source.clone()),
        );
        let publishing = Instant::now();
        let video = participant
            .publish_track(lk::track::LocalTrack::Video(track.clone()), options)
            .await
            .map_err(|error| RoomError::new(error.to_string()))?;
        let video_sid = video.sid().as_str().to_owned();
        tracing::info!(
            took_ms = publishing.elapsed().as_millis(),
            ?codec,
            encoder_path = ?params.backend,
            // Not whether the encoder is hardware: that is known only once it runs ("voice:
            // screen share encoder", from the statistics), #764.
            encoder_backend = ?encoder.backend,
            width = params.width,
            height = params.height,
            fps = params.fps,
            max_bitrate = params.max_bitrate,
            pre_encoded,
            // A capture device's share: not a screencast source (Capture card spec §4.4).
            motion = params.motion,
            "voice: screen share published"
        );

        // What the statistics should name instead of WebRTC's pass-through: the encoder the
        // thread runs (it changes when one is given up).
        let upstream: Option<Arc<Mutex<String>>> = None;
        #[cfg(all(windows, feature = "mf-encoder"))]
        let upstream = upstream
            .or_else(|| pre_encoded.then(|| Arc::new(Mutex::new(plan.steps[0].label.clone()))));
        #[cfg(all(windows, feature = "mf-encoder"))]
        if let Some(events) = &joined.events {
            // Self-tests failed before the publish: said now (logged by the self-test).
            for fallback in &plan.skipped {
                let _ = events.send(windows_encoder::event(codec, fallback)).await;
            }
        }
        #[cfg(all(windows, feature = "mf-encoder"))]
        let encoder_thread = if pre_encoded {
            let pump = pre_encoded::Pump::new(plan.steps, params.max_bitrate, params.fps)
                .with_verifier(crate::hwenc::manager().verifier());
            match pre_encoded::EncoderThread::spawn(pump, source.clone()) {
                Ok(thread) => Some(thread),
                Err(error) => {
                    unpublish(&participant, &joined.unpublishing, [video.sid()]).await;
                    return Err(RoomError::new(error.to_string()));
                }
            }
        } else {
            None
        };

        let mut audio = None;
        let mut audio_sid = None;
        if with_audio {
            let audio_source = NativeAudioSource::new(
                // What is captured is what the user hears; WebRTC adds nothing.
                AudioSourceOptions {
                    echo_cancellation: false,
                    noise_suppression: false,
                    auto_gain_control: false,
                },
                SAMPLE_RATE,
                2,
                0,
            );
            let audio_track = lk::track::LocalAudioTrack::create_audio_track(
                SCREEN_AUDIO_TRACK_NAME,
                RtcAudioSource::Native(audio_source.clone()),
            );
            match participant
                .publish_track(
                    lk::track::LocalTrack::Audio(audio_track),
                    screen_audio_options(),
                )
                .await
            {
                Ok(publication) => {
                    tracing::info!(
                        sid = publication.sid().as_str(),
                        "voice: screen share audio published"
                    );
                    audio_sid = Some(publication.sid().as_str().to_owned());
                    audio = Some(audio_source);
                }
                Err(error) => {
                    // Half a share is not what was asked for.
                    unpublish(&participant, &joined.unpublishing, [video.sid()]).await;
                    return Err(RoomError::new(error.to_string()));
                }
            }
        }

        #[cfg(all(windows, feature = "mf-encoder"))]
        let upstream_for_screen = upstream.clone();
        let screen_track = track.clone();
        let stats = joined.events.clone().map(|events| {
            tokio::spawn(report_encoder(
                lk::track::LocalTrack::Video(track),
                codec,
                encoder.hardware,
                upstream,
                events,
            ))
        });
        joined.screen = Some(ScreenShare {
            codec,
            track: screen_track,
            pace: FramePace::new(params.fps),
            check: FrameCheck::enabled().then(StreamCheck::default),
            params,
            source,
            audio,
            audio_heard: false,
            stats,
            #[cfg(all(windows, feature = "mf-encoder"))]
            encoder: encoder_thread,
            #[cfg(all(windows, feature = "mf-encoder"))]
            upstream: upstream_for_screen,
        });
        Ok(ScreenSids {
            video: video_sid,
            audio: audio_sid,
        })
    }

    async fn update_screen_encoding(&mut self, params: EncodeParams) -> Result<(), RoomError> {
        let screen = self
            .joined
            .as_mut()
            .and_then(|joined| joined.screen.as_mut())
            .ok_or_else(|| RoomError::new("no screen share is published"))?;
        if sender_update_needed(&screen.params, &params) {
            // In place, through the RTP sender (#224): no new publish, no gap for viewers.
            let codec = screen.codec;
            match screen.track.update_sender_parameters(|parameters| {
                screen_sender_parameters(parameters, codec, &params);
            }) {
                Ok(()) => tracing::info!(
                    ?codec,
                    max_bitrate = params.max_bitrate,
                    degradation = ?params.degradation,
                    scalability_mode = params.scalability_mode.as_deref().unwrap_or("none"),
                    "voice: the screen encoding changed in place"
                ),
                Err(error) => tracing::warn!(
                    %error,
                    ?codec,
                    max_bitrate = params.max_bitrate,
                    "voice: the screen encoding could not change in place; it applies from the next publish"
                ),
            }
        }
        if deferred_to_next_publish(&screen.params, &params) {
            // Chosen when the track is published: these need a publish.
            tracing::info!(
                codec = ?screen.codec,
                encoder_path = ?params.backend,
                motion = params.motion,
                "voice: the new screen encoder applies from the next publish"
            );
        }
        #[cfg(all(windows, feature = "mf-encoder"))]
        if let Some(encoder) = &screen.encoder {
            // The share's own encoder takes a new ceiling at once.
            encoder.set_limits(params.max_bitrate, params.fps);
        }
        screen.pace = FramePace::new(params.fps);
        screen.params = params;
        Ok(())
    }

    async fn unpublish_screen(&mut self) {
        let Some(joined) = self.joined.as_mut() else {
            return;
        };
        let Some(screen) = joined.screen.take() else {
            return;
        };
        drop(screen);
        let participant = joined.room.local_participant();
        let sids: Vec<_> = participant
            .track_publications()
            .into_values()
            .filter(|publication| {
                matches!(
                    publication.source(),
                    lk::track::TrackSource::Screenshare | lk::track::TrackSource::ScreenshareAudio
                )
            })
            .map(|publication| publication.sid())
            .collect();
        unpublish(&participant, &joined.unpublishing, sids).await;
    }

    async fn set_screen_audio_muted(&mut self, muted: bool) -> Result<(), RoomError> {
        let joined = self
            .joined
            .as_ref()
            .filter(|joined| joined.screen.as_ref().is_some_and(|s| s.audio.is_some()))
            .ok_or_else(|| RoomError::new("no screen audio track is published"))?;
        let publication = joined
            .room
            .local_participant()
            .track_publications()
            .into_values()
            .find(|publication| publication.source() == lk::track::TrackSource::ScreenshareAudio)
            .ok_or_else(|| RoomError::new("no screen audio track is published"))?;
        if muted {
            publication.mute();
        } else {
            publication.unmute();
        }
        Ok(())
    }

    async fn push_video(&mut self, frame: VideoFrame) {
        let Some(screen) = self
            .joined
            .as_mut()
            .and_then(|joined| joined.screen.as_mut())
        else {
            return;
        };
        if !screen.pace.admit(Instant::now()) {
            return;
        }
        if let Some(check) = screen.check.as_mut() {
            log_frame_check(check, &frame, "encoder-input", "");
        }
        #[cfg(all(windows, feature = "mf-encoder"))]
        if let Some(encoder) = &screen.encoder {
            let (current, exhausted, fallbacks) = encoder.status();
            if let (Some(current), Some(upstream)) = (current, &screen.upstream) {
                *upstream
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = current;
            }
            if !exhausted {
                encoder.offer(frame.clone());
            }
            let codec = screen.codec;
            let events = self
                .joined
                .as_ref()
                .and_then(|joined| joined.events.clone());
            for fallback in &fallbacks {
                // Given up mid-share: not used again in this run.
                crate::hwenc::manager().mark_broken(&fallback.key, &fallback.reason);
                if let Some(events) = &events {
                    let _ = events.send(windows_encoder::event(codec, fallback)).await;
                }
            }
            if !exhausted {
                return;
            }
            // No hardware encoder left: the rest of the share is software (#229).
            self.screen_to_software().await;
        }
        #[cfg(all(windows, feature = "mf-encoder"))]
        let Some(screen) = self
            .joined
            .as_mut()
            .and_then(|joined| joined.screen.as_mut())
        else {
            return;
        };
        let Some(buffer) = to_rtc_buffer(&frame) else {
            tracing::debug!(
                width = frame.width,
                height = frame.height,
                "dropped a malformed video frame"
            );
            return;
        };
        screen
            .source
            .capture_frame(&lk::webrtc::prelude::VideoFrame {
                rotation: VideoRotation::VideoRotation0,
                timestamp_us: frame.timestamp_us,
                frame_metadata: None,
                buffer,
            });
    }

    async fn push_screen_audio(&mut self, frame: Frame10ms) {
        let Some(screen) = self
            .joined
            .as_mut()
            .and_then(|joined| joined.screen.as_mut())
        else {
            return;
        };
        let Some(source) = screen.audio.as_ref() else {
            return;
        };
        if frame.channels != 2 || frame.samples.len() != FRAME_LEN * 2 {
            return;
        }
        if !screen.audio_heard && frame.samples.iter().any(|&s| s != 0) {
            screen.audio_heard = true;
            tracing::info!("voice: first non-silent screen share audio frame sent");
        }
        let frame = AudioFrame {
            data: Cow::Borrowed(&frame.samples),
            sample_rate: SAMPLE_RATE,
            num_channels: 2,
            samples_per_channel: FRAME_LEN as u32,
        };
        let _ = source.capture_frame(&frame).await;
    }

    async fn publish_camera(&mut self, publish: CameraPublish) -> Result<String, RoomError> {
        if self
            .joined
            .as_ref()
            .is_some_and(|joined| joined.camera.is_some())
        {
            // Not what the session does; one camera at a time all the same.
            self.unpublish_camera().await;
        }
        let joined = self
            .joined
            .as_mut()
            .ok_or_else(|| RoomError::new("no room is joined"))?;
        let CameraPublish { codec, encode } = publish;
        let participant = joined.room.local_participant();
        let resolution = VideoResolution {
            width: encode.width.max(2),
            height: encode.height.max(2),
        };
        // Its own source, the SDK's own encoder: none of the screen share's machinery.
        let source = NativeVideoSource::new(resolution, CAMERA_IS_SCREENCAST);
        let options = camera_video_options(codec, &encode);
        let track = lk::track::LocalVideoTrack::create_video_track(
            CAMERA_TRACK_NAME,
            RtcVideoSource::Native(source.clone()),
        );
        let publishing = Instant::now();
        let publication = participant
            .publish_track(lk::track::LocalTrack::Video(track), options)
            .await
            .map_err(|error| RoomError::new(error.to_string()))?;
        let sid = publication.sid().as_str().to_owned();
        tracing::info!(
            took_ms = publishing.elapsed().as_millis(),
            ?codec,
            width = encode.width,
            height = encode.height,
            fps = encode.fps,
            max_bitrate = encode.max_bitrate,
            layers = ?encode.layers,
            "voice: camera published"
        );
        joined.camera = Some(CameraTrack {
            codec,
            pace: FramePace::new(encode.fps),
            encode,
            source,
            warned_malformed: false,
        });
        Ok(sid)
    }

    async fn update_camera_encoding(&mut self, encode: CameraEncode) -> Result<(), RoomError> {
        let camera = self
            .joined
            .as_mut()
            .and_then(|joined| joined.camera.as_mut())
            .ok_or_else(|| RoomError::new("no camera is published"))?;
        let deferred = encode.max_bitrate != camera.encode.max_bitrate
            || encode.layers != camera.encode.layers
            || (encode.width, encode.height) != (camera.encode.width, camera.encode.height);
        if deferred {
            // As for the share: the SDK keeps the RTP sender to itself. Frames of the new
            // size go through at once; the bitrate and the layers follow at the next publish.
            tracing::info!(
                codec = ?camera.codec,
                width = encode.width,
                height = encode.height,
                max_bitrate = encode.max_bitrate,
                "voice: the new camera encoding applies from the next publish"
            );
        }
        camera.pace = FramePace::new(encode.fps);
        camera.encode = encode;
        Ok(())
    }

    async fn unpublish_camera(&mut self) {
        let Some(joined) = self.joined.as_mut() else {
            return;
        };
        let Some(camera) = joined.camera.take() else {
            return;
        };
        drop(camera);
        let participant = joined.room.local_participant();
        let sids: Vec<_> = participant
            .track_publications()
            .into_values()
            .filter(|publication| publication.source() == lk::track::TrackSource::Camera)
            .map(|publication| publication.sid())
            .collect();
        unpublish(&participant, &joined.unpublishing, sids).await;
    }

    async fn push_camera(&mut self, frame: VideoFrame) {
        let Some(camera) = self
            .joined
            .as_mut()
            .and_then(|joined| joined.camera.as_mut())
        else {
            return;
        };
        if !camera.pace.admit(Instant::now()) {
            return;
        }
        let Some(buffer) = to_rtc_buffer(&frame) else {
            // Once at `warn` (a normal log then shows why the room gets nothing, #1262), then
            // at `debug`.
            if std::mem::replace(&mut camera.warned_malformed, true) {
                tracing::debug!(
                    width = frame.width,
                    height = frame.height,
                    "dropped a malformed camera frame"
                );
            } else {
                tracing::warn!(
                    width = frame.width,
                    height = frame.height,
                    "voice: dropped a malformed camera frame; the room does not get it"
                );
            }
            return;
        };
        camera
            .source
            .capture_frame(&lk::webrtc::prelude::VideoFrame {
                rotation: VideoRotation::VideoRotation0,
                timestamp_us: frame.timestamp_us,
                frame_metadata: None,
                buffer,
            });
    }

    /// The stream details panel's reading (#1166), in [`crate::stats`].
    fn stats_reader(
        &mut self,
        target: &flaxative_core::voice::details::DetailsTarget,
    ) -> Option<crate::room::StatsRead> {
        crate::stats::reader(&self.joined.as_ref()?.room, target)
    }
}

impl LiveKitRoom {
    /// Every hardware encoder of the share failed mid-share (#229): its pre-encoded video
    /// track is replaced by one WebRTC's software encoder feeds, for the rest of the share.
    /// The session hears of the new track as a [`RoomEvent::LocalTrackPublished`].
    #[cfg(all(windows, feature = "mf-encoder"))]
    async fn screen_to_software(&mut self) {
        let Some(joined) = self.joined.as_mut() else {
            return;
        };
        let Some(screen) = joined.screen.as_mut() else {
            return;
        };
        screen.encoder = None;
        screen.upstream = None;
        if let Some(stats) = screen.stats.take() {
            stats.abort();
        }
        let participant = joined.room.local_participant();
        let old: Vec<_> = participant
            .track_publications()
            .into_values()
            .filter(|publication| publication.source() == lk::track::TrackSource::Screenshare)
            .map(|publication| publication.sid())
            .collect();
        unpublish(&participant, &joined.unpublishing, old).await;
        let resolution = VideoResolution {
            width: screen.params.width.max(2),
            height: screen.params.height.max(2),
        };
        let source =
            NativeVideoSource::new(resolution, screen_source_is_screencast(&screen.params));
        let options =
            screen_video_options(screen.codec, &screen.params, VideoEncoderBackend::Software);
        let track = lk::track::LocalVideoTrack::create_video_track(
            SCREEN_TRACK_NAME,
            RtcVideoSource::Native(source.clone()),
        );
        screen.source = source;
        match participant
            .publish_track(lk::track::LocalTrack::Video(track.clone()), options)
            .await
        {
            Ok(publication) => {
                let sid = publication.sid().as_str().to_owned();
                tracing::warn!(
                    codec = ?screen.codec,
                    %sid,
                    "voice: no hardware encoder left; the screen share is republished on the \
                     software encoder"
                );
                if let Some(events) = joined.events.clone() {
                    screen.stats = Some(tokio::spawn(report_encoder(
                        lk::track::LocalTrack::Video(track),
                        screen.codec,
                        false,
                        None,
                        events.clone(),
                    )));
                    let _ = events
                        .send(RoomEvent::LocalTrackPublished {
                            sid,
                            source: TrackSource::ScreenShare,
                        })
                        .await;
                }
            }
            Err(error) => tracing::warn!(
                %error,
                "voice: the screen share could not be republished on the software encoder"
            ),
        }
    }
}

/// Unpublishes the tracks `sids`, telling the pump not to report them; failures are logged.
async fn unpublish(
    participant: &lk::participant::LocalParticipant,
    unpublishing: &Mutex<HashSet<String>>,
    sids: impl IntoIterator<Item = lk::id::TrackSid>,
) {
    for sid in sids {
        unpublishing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(sid.as_str().to_owned());
        match tokio::time::timeout(CLOSE_TIMEOUT, participant.unpublish_track(&sid)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::debug!(%error, "unpublishing a track failed"),
            Err(_) => tracing::warn!("unpublishing a track timed out"),
        }
    }
}

/// How the screen share's video track is published (Screen share spec §3.3, §7.3), with the
/// encoder `backend` [`EncoderLists::choose`] picked for the codec and "Encoder path".
fn screen_video_options(
    codec: VideoCodec,
    params: &EncodeParams,
    backend: VideoEncoderBackend,
) -> TrackPublishOptions {
    TrackPublishOptions {
        source: lk::track::TrackSource::Screenshare,
        stream: SCREEN_SHARE_STREAM.to_owned(),
        simulcast: false,
        video_codec: sdk_codec(codec),
        video_encoding: Some(VideoEncoding {
            max_bitrate: u64::from(params.max_bitrate),
            max_framerate: f64::from(params.fps.max(1)),
        }),
        degradation_preference: Some(match params.degradation {
            Degradation::MaintainResolution => DegradationPreference::MaintainResolution,
            Degradation::MaintainFramerate => DegradationPreference::MaintainFramerate,
            // A device share (Capture card spec §4.4): the SDK's own balanced preference.
            Degradation::Balanced => DegradationPreference::Balanced,
        }),
        scalability_mode: params
            .scalability_mode
            .clone()
            .filter(|_| matches!(codec, VideoCodec::Av1 | VideoCodec::Vp9)),
        video_encoder: backend,
        ..TrackPublishOptions::default()
    }
}

/// The SDK's name of a codec.
const fn sdk_codec(codec: VideoCodec) -> lk::options::VideoCodec {
    match codec {
        VideoCodec::Av1 => lk::options::VideoCodec::AV1,
        VideoCodec::H265 => lk::options::VideoCodec::H265,
        VideoCodec::H264 => lk::options::VideoCodec::H264,
        VideoCodec::Vp9 => lk::options::VideoCodec::VP9,
        VideoCodec::Vp8 => lk::options::VideoCodec::VP8,
    }
}

/// How the camera's track is published (Camera spec §8.1, *spikes §3.2*, §3.4): source
/// `camera`, no stream name, the encoding given explicitly (the Rust SDK would pick the next
/// preset up), the SDK's own encoder (`Auto`, never the pre-encoded path) and its default
/// degradation preference for a camera (keep the frame rate, as `livekit-client`).
/// [`CameraLayers::Svc`] is one encoding in that scalability mode for VP9 and AV1 and one
/// plain layer for a codec without one; [`CameraLayers::Simulcast`] the original's lower
/// layers ([`camera_simulcast_layers`]). An SVC camera is encoded in software (libvpx,
/// libaom) by name: no hardware encoder here makes spatial layers (the NVENC AV1 encoder
/// refuses any mode but `L1T1`, #1163), and naming the backend spares a hardware encoder
/// that would refuse to start.
fn camera_video_options(codec: VideoCodec, encode: &CameraEncode) -> TrackPublishOptions {
    let (simulcast, scalability_mode) = match &encode.layers {
        CameraLayers::Single => (false, None),
        CameraLayers::Simulcast => (true, None),
        CameraLayers::Svc(mode) if matches!(codec, VideoCodec::Av1 | VideoCodec::Vp9) => {
            (false, Some(mode.clone()))
        }
        CameraLayers::Svc(_) => (false, None),
    };
    let video_encoder = if scalability_mode.is_some() {
        VideoEncoderBackend::Software
    } else {
        VideoEncoderBackend::Auto
    };
    TrackPublishOptions {
        source: lk::track::TrackSource::Camera,
        video_codec: sdk_codec(codec),
        video_encoding: Some(VideoEncoding {
            max_bitrate: u64::from(encode.max_bitrate),
            max_framerate: f64::from(encode.fps.max(1)),
        }),
        simulcast,
        simulcast_layers: simulcast.then(|| camera_simulcast_layers(encode)),
        scalability_mode,
        video_encoder,
        ..TrackPublishOptions::default()
    }
}

/// The lower simulcast layers of a camera, as `livekit-client` 2.22.3 sends them
/// (`publishUtils.ts:150-180`, `:271-281`): the 16:9 or the 4:3 presets, whichever aspect
/// is nearer; both under a source of 960 px or more on its long side, the lowest alone
/// under that (the SDK then sends it beside the source from 480 px, and the source alone
/// below); no layer faster than the source (`encodingsFromPresets`).
fn camera_simulcast_layers(encode: &CameraEncode) -> Vec<VideoPreset> {
    let long = encode.width.max(encode.height);
    let short = encode.width.min(encode.height).max(1);
    let aspect = f64::from(long) / f64::from(short);
    let presets = if (aspect - 16.0 / 9.0).abs() < (aspect - 4.0 / 3.0).abs() {
        CAMERA_LAYERS_16_9
    } else {
        CAMERA_LAYERS_4_3
    };
    let fps = f64::from(encode.fps.max(1));
    let layer = |(width, height, bitrate, preset_fps): (u32, u32, u64, f64)| {
        VideoPreset::new(width, height, bitrate, preset_fps.min(fps))
    };
    let [low, mid] = presets;
    if long >= 960 {
        vec![layer(low), layer(mid)]
    } else {
        // The SDK takes the last layer given as the one beside the source.
        vec![layer(low)]
    }
}

/// How the screen share's audio track is published: the original's options.
fn screen_audio_options() -> TrackPublishOptions {
    TrackPublishOptions {
        source: lk::track::TrackSource::ScreenshareAudio,
        stream: SCREEN_SHARE_STREAM.to_owned(),
        red: true,
        dtx: false,
        audio_encoding: Some(AudioEncoding {
            max_bitrate: u64::from(SCREEN_AUDIO_BITRATE),
        }),
        // Both channels of the 48 kHz stereo source reach the viewer (Text chat 54): the
        // patched `livekit` (third_party/livekit) marks the track stereo and asks the
        // encoder for two channels.
        stereo: true,
        ..TrackPublishOptions::default()
    }
}

/// Lets frames through no faster than a frame rate: one that comes less than three quarters
/// of a frame interval after the last one let through is dropped, so a capture at the same
/// rate passes whole and one at twice the rate passes every other frame.
#[derive(Debug)]
struct FramePace {
    min_gap: Duration,
    last: Option<Instant>,
}

impl FramePace {
    fn new(fps: u32) -> Self {
        Self {
            min_gap: Duration::from_secs(1) * 3 / (fps.max(1) * 4),
            last: None,
        }
    }

    /// Whether a frame arriving at `now` goes to the encoder.
    fn admit(&mut self, now: Instant) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < self.min_gap)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// A frame as the encoder takes it: I420, copied into a WebRTC buffer. `None` for a
/// malformed frame.
fn to_rtc_buffer(frame: &VideoFrame) -> Option<I420Buffer> {
    let i420 = flaxative_video::convert::to_i420(frame).ok()?;
    let FrameData::I420 { y, u, v, strides } = &i420.data else {
        return None;
    };
    let (width, height) = (i420.width, i420.height);
    let (chroma_width, chroma_height) = (width.div_ceil(2), height.div_ceil(2));
    let mut buffer = I420Buffer::new(width, height);
    let (stride_y, stride_u, stride_v) = buffer.strides();
    let (plane_y, plane_u, plane_v) = buffer.data_mut();
    copy_plane(y, strides[0], plane_y, stride_y, width, height)?;
    copy_plane(
        u,
        strides[1],
        plane_u,
        stride_u,
        chroma_width,
        chroma_height,
    )?;
    copy_plane(
        v,
        strides[2],
        plane_v,
        stride_v,
        chroma_width,
        chroma_height,
    )?;
    Some(buffer)
}

/// Copies `rows` rows of `width` bytes between planes of different strides; `None` if
/// either is too small.
fn copy_plane(
    from: &[u8],
    from_stride: u32,
    to: &mut [u8],
    to_stride: u32,
    width: u32,
    rows: u32,
) -> Option<()> {
    let (from_stride, to_stride, width) =
        (from_stride as usize, to_stride as usize, width as usize);
    for row in 0..rows as usize {
        let source = from.get(row * from_stride..row * from_stride + width)?;
        to.get_mut(row * to_stride..row * to_stride + width)?
            .copy_from_slice(source);
    }
    Some(())
}

/// A decoded frame as I420, whatever buffer the decoder produced; `None` for a buffer type
/// this client does not read.
fn rtc_to_i420(buffer: &dyn VideoBuffer) -> Option<I420Buffer> {
    use lk::webrtc::video_frame::native::VideoFrameBufferExt;
    if let Some(native) = buffer.as_native() {
        Some(native.to_i420())
    } else if let Some(i420) = buffer.as_i420() {
        Some(i420.to_i420())
    } else if let Some(nv12) = buffer.as_nv12() {
        Some(nv12.to_i420())
    } else if let Some(i420a) = buffer.as_i420a() {
        Some(i420a.to_i420())
    } else if let Some(i422) = buffer.as_i422() {
        Some(i422.to_i420())
    } else if let Some(i444) = buffer.as_i444() {
        Some(i444.to_i420())
    } else {
        buffer.as_i010().map(|i010| i010.to_i420())
    }
}

/// A WebRTC I420 buffer as this workspace's frame, timestamped `timestamp_us`.
fn from_rtc_i420(buffer: &I420Buffer, timestamp_us: i64) -> VideoFrame {
    let (y, u, v) = buffer.data();
    let (stride_y, stride_u, stride_v) = buffer.strides();
    VideoFrame {
        width: buffer.width(),
        height: buffer.height(),
        timestamp_us,
        data: FrameData::I420 {
            y: Arc::from(y),
            u: Arc::from(u),
            v: Arc::from(v),
            strides: [stride_y, stride_u, stride_v],
        },
    }
}

/// The video codec of a WebRTC codec.
fn from_rtc_codec(codec: lk::webrtc::video_codec::VideoCodec) -> Option<VideoCodec> {
    use lk::webrtc::video_codec::VideoCodec as Rtc;
    match codec {
        Rtc::VP8 => Some(VideoCodec::Vp8),
        Rtc::VP9 => Some(VideoCodec::Vp9),
        Rtc::AV1 => Some(VideoCodec::Av1),
        Rtc::H264 => Some(VideoCodec::H264),
        Rtc::H265 => Some(VideoCodec::H265),
        _ => None,
    }
}

/// The codec name in a video MIME type (`video/VP9` → VP9), whatever its case.
fn codec_of_mime(mime: &str) -> Option<VideoCodec> {
    let (kind, name) = mime.split_once('/')?;
    if !kind.eq_ignore_ascii_case("video") {
        return None;
    }
    VideoCodec::ALL
        .into_iter()
        .find(|codec| name.eq_ignore_ascii_case(rtp_name(*codec)))
}

/// The codec's name in SDP and MIME types.
const fn rtp_name(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::Av1 => "av1",
        VideoCodec::H265 => "h265",
        VideoCodec::H264 => "h264",
        VideoCodec::Vp9 => "vp9",
        VideoCodec::Vp8 => "vp8",
    }
}

/// What this build can encode and decode, from what the WebRTC factory says (spikes §1.6):
/// `software` and `hardware` are the codecs of the software (and automatic) and of the
/// hardware encoder backends, `receiver_mime_types` the video codecs of the receiver's RTP
/// capabilities. A codec is decodable only if the receiver lists it: the SDK lists H.264
/// only once its FFmpeg decoder has been seen to work. Both lists are in the original's
/// ranking order.
fn capabilities_from(
    software: &[VideoCodec],
    hardware: &[VideoCodec],
    receiver_mime_types: &[&str],
) -> CodecCapabilities {
    let decodable: Vec<VideoCodec> = receiver_mime_types
        .iter()
        .filter_map(|mime| codec_of_mime(mime))
        .collect();
    CodecCapabilities {
        encode: VideoCodec::ALL
            .into_iter()
            .filter_map(|codec| {
                if hardware.contains(&codec) {
                    Some(CodecCap {
                        codec,
                        hardware: true,
                    })
                } else {
                    software.contains(&codec).then_some(CodecCap {
                        codec,
                        hardware: false,
                    })
                }
            })
            .collect(),
        decode: VideoCodec::ALL
            .into_iter()
            .filter(|codec| decodable.contains(codec))
            .collect(),
        gpus: Vec::new(),
    }
}

/// The codecs each encoder backend of this process can encode, as the probe found them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct EncoderLists {
    /// The software backend's (libvpx, libaom, OpenH264).
    software: Vec<VideoCodec>,
    /// The hardware backend's: VAAPI's (H264) when a VAAPI device can encode, NVENC's
    /// (H264, H265, AV1) when the build has it and an NVIDIA GPU is there; empty otherwise.
    hardware: Vec<VideoCodec>,
    /// NVENC's alone (AV1 only where the GPU encodes it: RTX 40 and later), for the log.
    nvenc: Vec<VideoCodec>,
    /// VAAPI's alone, for the log.
    vaapi: Vec<VideoCodec>,
}

/// Whether this build's hardware encoders can make the layers `scalability_mode` asks of
/// `codec`: one layer only (#1163). The vendored WebRTC's NVENC AV1 encoder advertises
/// `L1T1` alone and refuses any other mode and simulcast in `InitEncode`
/// (`webrtc-sys/src/nvidia/{nvidia_encoder_factory,av1_encoder_impl}.cpp`), and WebRTC then
/// encodes in software (libaom); no other hardware encoder here makes AV1 or VP9.
fn hardware_makes_layers(codec: VideoCodec, scalability_mode: Option<&str>) -> bool {
    !matches!(codec, VideoCodec::Av1 | VideoCodec::Vp9)
        || scalability_mode.is_none_or(|mode| mode == "L1T1")
}

/// The encoder backend a screen share is published with, and whether that means a hardware
/// encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EncoderChoice {
    backend: VideoEncoderBackend,
    hardware: bool,
}

impl EncoderLists {
    /// The backend for `codec` under the "Encoder path" setting `mode` (Screen share spec
    /// §7.2):
    ///
    /// - `Auto`: the hardware encoders that encode the codec, in the order of [`crate::gpu`]
    ///   (the display GPU's first, #857), then software; software when none does.
    /// - `PreferHardware`: the hardware backend when it encodes the codec, else software.
    /// - `PreferSoftware`: the software backend when it encodes the codec, else hardware
    ///   (H265 has no software encoder).
    ///
    /// A codec no backend encodes is left to the SDK (`Auto`), which publishes VP8 instead.
    /// Naming a backend that has the codec spares the SDK's fallback and its warning, and
    /// says beforehand whether the encoder is hardware.
    ///
    /// A hardware encoder that cannot make the layers of `scalability_mode`
    /// ([`hardware_makes_layers`]) does not count: such a share goes to software at once,
    /// rather than through a hardware encoder that refuses to start (#1163).
    fn choose(
        &self,
        mode: EncoderBackend,
        codec: VideoCodec,
        scalability_mode: Option<&str>,
    ) -> EncoderChoice {
        let listed_in_hardware = self.hardware.contains(&codec);
        let in_hardware = listed_in_hardware && hardware_makes_layers(codec, scalability_mode);
        let in_software = self.software.contains(&codec);
        let hardware = EncoderChoice {
            backend: VideoEncoderBackend::Hardware,
            hardware: true,
        };
        let software = EncoderChoice {
            backend: VideoEncoderBackend::Software,
            hardware: false,
        };
        let auto = EncoderChoice {
            backend: VideoEncoderBackend::Auto,
            hardware: in_hardware,
        };
        match mode {
            EncoderBackend::Auto if listed_in_hardware && !in_hardware && in_software => software,
            EncoderBackend::Auto => auto,
            EncoderBackend::PreferHardware if in_hardware => hardware,
            EncoderBackend::PreferHardware if in_software => software,
            EncoderBackend::PreferSoftware if in_software => software,
            EncoderBackend::PreferSoftware if in_hardware => hardware,
            EncoderBackend::PreferHardware | EncoderBackend::PreferSoftware => auto,
        }
    }
}

impl EncoderLists {
    /// Why a share in `codec` is not encoded in hardware under `mode` (#1163), in plain words
    /// for the log; `None` when it is.
    fn software_reason(
        &self,
        mode: EncoderBackend,
        codec: VideoCodec,
        scalability_mode: Option<&str>,
    ) -> Option<&'static str> {
        if self.choose(mode, codec, scalability_mode).hardware {
            return None;
        }
        Some(if self.hardware.is_empty() {
            "no hardware encoder on this machine or in this build"
        } else if !self.hardware.contains(&codec) {
            "no hardware encoder here encodes this codec (NVENC encodes AV1 on RTX 40 and \
             later only, VAAPI H.264 only)"
        } else if !hardware_makes_layers(codec, scalability_mode) {
            "the hardware encoder makes one layer only and the SVC mode asks for temporal layers"
        } else {
            "the encoder path is Prefer software"
        })
    }
}

/// What [`probe_codecs`] found, once per process: the answer does not change while it runs.
struct Probe {
    capabilities: CodecCapabilities,
    encoders: EncoderLists,
}

static CODEC_PROBE: std::sync::OnceLock<Probe> = std::sync::OnceLock::new();

/// The codec probe, made on the first call (blocking: 0.3–1.2 s on the developer machine,
/// mostly the hardware encoders' checks); a concurrent caller waits for that one.
fn probed() -> &'static Probe {
    CODEC_PROBE.get_or_init(probe_codecs)
}

/// Whether the codec probe has run in this process. For tests.
#[doc(hidden)]
#[must_use]
pub fn webrtc_codecs_probed() -> bool {
    CODEC_PROBE.get().is_some()
}

/// The codec probe's answer, see [`probed`].
fn probed_codecs() -> CodecCapabilities {
    probed().capabilities.clone()
}

/// The encoder lists of the probe, without blocking the runtime's thread when it has not
/// run yet. Empty (every backend left to the SDK) if it fails.
async fn encoder_lists() -> EncoderLists {
    if let Some(probe) = CODEC_PROBE.get() {
        return probe.encoders.clone();
    }
    match tokio::task::spawn_blocking(|| probed().encoders.clone()).await {
        Ok(encoders) => encoders,
        Err(error) => {
            tracing::warn!(%error, "voice: the codec probe failed; encoder left to the SDK");
            EncoderLists::default()
        }
    }
}

/// Asks the WebRTC factory what it can encode and decode. Blocks while the runtime is made.
fn probe_codecs() -> Probe {
    let started = Instant::now();
    let runtime = lk::rtc_engine::lk_runtime::LkRuntime::instance();
    let factory = runtime.pc_factory();
    let available: Vec<VideoEncoderBackend> =
        VideoEncoderBackend::list_available().into_iter().collect();
    let listed = |backend| -> Vec<VideoCodec> {
        if available.contains(&backend) {
            factory
                .video_encoder_codecs(backend)
                .into_iter()
                .filter_map(from_rtc_codec)
                .collect()
        } else {
            Vec::new()
        }
    };
    // `Auto` lists the union of these two (spikes §1.2); each list costs a factory.
    let software = listed(VideoEncoderBackend::Software);
    let hardware = listed(VideoEncoderBackend::Hardware);
    // Each hardware back end on its own (#1163): which one encodes what.
    let nvenc = listed(VideoEncoderBackend::Nvenc);
    let vaapi = listed(VideoEncoderBackend::Vaapi);
    // Windows: the SDK has no hardware encoder; this crate's (Screen share 19) is added by
    // `codec_capabilities` once it passed its self-test, never probed here (#888).
    let receiver = factory.get_rtp_receiver_capabilities(MediaType::Video);
    let mime_types: Vec<&str> = receiver
        .codecs
        .iter()
        .map(|codec| codec.mime_type.as_str())
        .collect();
    let mut capabilities = capabilities_from(&software, &hardware, &mime_types);
    // The GPUs and their encoders, for the hardware encoder order and its setting (#857).
    capabilities.gpus = crate::gpu::encoder_gpus();
    // The hardware encoders actually usable here (spikes §1.2: libva at build time, a render
    // node whose driver encodes H264, `LIBVA_DRIVER_NAME`; CUDA headers at build time and an
    // NVIDIA GPU for NVENC), as the SDK lists them.
    let hardware_encoders: Vec<&str> = available
        .iter()
        .filter_map(|backend| match backend {
            VideoEncoderBackend::Vaapi => Some("vaapi"),
            VideoEncoderBackend::Nvenc => Some("nvenc"),
            _ => None,
        })
        .collect();
    tracing::info!(
        took_ms = started.elapsed().as_millis(),
        backends = ?available,
        ?hardware_encoders,
        encode = ?capabilities.encode,
        decode = ?capabilities.decode,
        software = ?software,
        ?nvenc,
        ?vaapi,
        "voice: video codecs probed"
    );
    if nvenc.contains(&VideoCodec::Av1) {
        tracing::info!(
            "voice: NVENC encodes AV1 with one layer (L1T1) only: an AV1 share in hardware has \
             no temporal layers, one with temporal layers is encoded in software"
        );
    }
    Probe {
        capabilities,
        encoders: EncoderLists {
            software,
            hardware,
            nvenc,
            vaapi,
        },
    }
}

/// What one look at the sender's statistics says about the screen share's encoder.
#[derive(Clone, Debug, Default, PartialEq)]
struct EncoderSample {
    bytes_sent: u64,
    frames_encoded: u32,
    /// The SDK's own measurement; 0 when it has none.
    fps: f64,
    implementation: String,
    hardware: bool,
    /// From the codec entry the stream points to.
    codec: Option<VideoCodec>,
    /// What holds the encoder back, if anything (`qualityLimitationReason`): logged when it
    /// changes, so that a share that cannot keep its rate says why (Capture card spec §4.4).
    limitation: QualityLimitationReason,
}

/// The screen share's encoder in a statistics report.
fn encoder_sample(stats: &[RtcStats]) -> Option<EncoderSample> {
    stats.iter().find_map(|entry| match entry {
        RtcStats::OutboundRtp(out) if out.stream.kind == "video" => Some(EncoderSample {
            bytes_sent: out.sent.bytes_sent,
            frames_encoded: out.outbound.frames_encoded,
            fps: out.outbound.frames_per_second,
            implementation: out.outbound.encoder_implementation.clone(),
            hardware: out.outbound.power_efficient_encoder,
            limitation: out.outbound.quality_limitation_reason,
            codec: stats.iter().find_map(|codec| match codec {
                RtcStats::Codec(codec) if codec.rtc.id == out.stream.codec_id => {
                    codec_of_mime(&codec.codec.mime_type)
                }
                _ => None,
            }),
        }),
        _ => None,
    })
}

/// The report for `now`, `elapsed` after `before` (none for the first look). The codec
/// published is used when the statistics do not name one.
fn encoder_stats(
    before: Option<&EncoderSample>,
    now: &EncoderSample,
    elapsed: Duration,
    published: VideoCodec,
) -> RoomEvent {
    let seconds = elapsed.as_secs_f64();
    let (bitrate, frame_rate) = match before {
        Some(before) if seconds > 0.0 => (
            now.bytes_sent.saturating_sub(before.bytes_sent) as f64 * 8.0 / seconds,
            f64::from(now.frames_encoded.saturating_sub(before.frames_encoded)) / seconds,
        ),
        _ => (0.0, 0.0),
    };
    let fps = if now.fps > 0.0 { now.fps } else { frame_rate };
    RoomEvent::EncoderStats {
        codec: now.codec.unwrap_or(published),
        implementation: now.implementation.clone(),
        hardware: now.hardware,
        // Rates of a real stream fit; the casts saturate otherwise.
        fps: fps as f32,
        bitrate: bitrate.round() as u32,
    }
}

/// The codec a screen share published in `asked` is really sent in, when its statistics name
/// another (#842): the SDK keeps a codec some encoder of the host makes and offers it alone,
/// but the server's answer can still name others (`livekit-server` 1.12 answers an H.265
/// offer with VP8, VP9, H.264 and AV1), and WebRTC then sends the first of those. `None`
/// while the statistics name no codec, or the one asked for.
fn refused_codec(asked: VideoCodec, sample: &EncoderSample) -> Option<VideoCodec> {
    sample.codec.filter(|sent| *sent != asked)
}

/// Reports the encoder of `track` every [`ENCODER_STATS_INTERVAL`], until aborted or nobody
/// listens. `upstream` names the share's own hardware encoder when WebRTC only forwards
/// what it encoded (the pre-encoded path, whose statistics name the pass-through).
/// `hardware_expected`: a hardware encoder was listed for the codec and chosen or left to the
/// SDK, so a software one running means the hardware one could not start.
async fn report_encoder(
    track: lk::track::LocalTrack,
    codec: VideoCodec,
    hardware_expected: bool,
    upstream: Option<Arc<Mutex<String>>>,
    events: mpsc::Sender<RoomEvent>,
) {
    let mut clock = tokio::time::interval(ENCODER_STATS_INTERVAL);
    clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut before: Option<(EncoderSample, Instant)> = None;
    let mut first = true;
    let mut refusal_told = false;
    loop {
        clock.tick().await;
        let Ok(Ok(stats)) = tokio::time::timeout(STATS_TIMEOUT, track.get_stats()).await else {
            continue;
        };
        let Some(mut sample) = encoder_sample(&stats) else {
            continue;
        };
        if !refusal_told && let Some(sent) = refused_codec(codec, &sample) {
            // #842: asked for H.265 on an NVENC host, the share went out in VP8 (libvpx).
            refusal_told = true;
            tracing::warn!(
                asked = ?codec,
                ?sent,
                implementation = %sample.implementation,
                "voice: the screen share is not sent in the codec it was published in; the \
                 negotiation with the server ended on another"
            );
            if events
                .send(RoomEvent::ScreenCodecRefused { asked: codec, sent })
                .await
                .is_err()
            {
                return;
            }
        }
        if let Some(name) = &upstream {
            sample.implementation.clone_from(
                &name
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            sample.hardware = true;
        }
        if before
            .as_ref()
            .is_none_or(|(last, _)| last.implementation != sample.implementation)
        {
            // Which encoder really runs (#589): "Auto" with a hardware encoder listed can still
            // end up in software when the hardware one fails to start (#764: NVENC refused
            // H.264 above 720p30 until its level was chosen from the stream).
            tracing::info!(
                ?codec,
                implementation = %sample.implementation,
                hardware = sample.hardware,
                hardware_expected,
                "voice: screen share encoder"
            );
            if hardware_expected && !sample.hardware && !sample.implementation.is_empty() {
                tracing::warn!(
                    ?codec,
                    implementation = %sample.implementation,
                    "voice: the hardware encoder did not start; the screen share is encoded in \
                     software"
                );
            }
        }
        let limited_before = before
            .as_ref()
            .map_or(QualityLimitationReason::None, |(last, _)| last.limitation);
        if sample.limitation != limited_before {
            tracing::info!(
                ?codec,
                from = ?limited_before,
                to = ?sample.limitation,
                "voice: screen share quality limitation"
            );
        }
        let now = Instant::now();
        if std::mem::take(&mut first) {
            // The first tick is immediate: a baseline for the rates, nothing to report.
            before = Some((sample, now));
            continue;
        }
        let event = encoder_stats(
            before.as_ref().map(|(sample, _)| sample),
            &sample,
            before
                .as_ref()
                .map_or(Duration::ZERO, |(_, at)| now.duration_since(*at)),
            codec,
        );
        before = Some((sample, now));
        if events.send(event).await.is_err() {
            return;
        }
    }
}

/// The base URL handed to the SDK, which appends `rtc` (or `rtc/v1`) to its path: the
/// endpoint with its path prefix, without a trailing slash, query or fragment.
///
/// `https://fluxer.example/livekit` stays as it is and is reached at
/// `wss://fluxer.example/livekit/rtc`; `https://fluxer.example/livekit/` is the same
/// endpoint, not `/livekit//rtc`.
pub fn signalling_base(endpoint: &Url) -> Result<String, RoomError> {
    if !matches!(endpoint.scheme(), "ws" | "wss" | "http" | "https") || !endpoint.has_host() {
        return Err(RoomError::new("the voice endpoint is not a web address"));
    }
    let mut base = endpoint.clone();
    base.set_query(None);
    base.set_fragment(None);
    if let Ok(mut segments) = base.path_segments_mut() {
        segments.pop_if_empty();
    }
    Ok(base.as_str().trim_end_matches('/').to_owned())
}

/// The bitrate asked of the microphone track for a channel bitrate of `max_bitrate` bit/s.
#[must_use]
pub fn clamp_mic_bitrate(max_bitrate: u32) -> u32 {
    max_bitrate.clamp(MIN_MIC_BITRATE, MAX_MIC_BITRATE)
}

/// The microphone's RTP sender parameters for a ceiling of `bitrate` bit/s (#1561), as the
/// original's `refreshMicrophonePublishSettings` sets them: every encoding's `max_bitrate`.
fn mic_sender_parameters(parameters: &mut lk::webrtc::rtp_parameters::RtpParameters, bitrate: u32) {
    for encoding in &mut parameters.encodings {
        encoding.max_bitrate = Some(u64::from(bitrate));
    }
}

/// How the microphone track is published: the original's options
/// (`buildMicrophonePublishOptions`), `forceStereo` included (#1562).
fn microphone_options(max_bitrate: u32, stereo: bool) -> TrackPublishOptions {
    TrackPublishOptions {
        source: lk::track::TrackSource::Microphone,
        red: true,
        dtx: false,
        audio_encoding: Some(AudioEncoding {
            max_bitrate: u64::from(clamp_mic_bitrate(max_bitrate)),
        }),
        // The patched `livekit` (third_party/livekit) marks the track stereo and asks the
        // encoder for two channels, as for the screen share's sound.
        stereo,
        ..TrackPublishOptions::default()
    }
}

/// The samples of a well-formed frame in `channels` channels, as the microphone track is
/// published: two are mixed down to one, one is doubled into two (a frame captured just
/// before or after the track changed); `None` for another shape.
fn mic_samples(frame: &Frame10ms, channels: u8) -> Option<Cow<'_, [i16]>> {
    match (frame.channels, channels) {
        (1, 2) if frame.samples.len() == FRAME_LEN => Some(Cow::Owned(
            frame
                .samples
                .iter()
                .flat_map(|&sample| [sample, sample])
                .collect(),
        )),
        (2, 2) if frame.samples.len() == FRAME_LEN * 2 => Some(Cow::Borrowed(&frame.samples)),
        (_, 1) => to_mono(frame),
        _ => None,
    }
}

/// The samples of a well-formed frame as one channel; `None` for another shape.
fn to_mono(frame: &Frame10ms) -> Option<Cow<'_, [i16]>> {
    match frame.channels {
        1 if frame.samples.len() == FRAME_LEN => Some(Cow::Borrowed(&frame.samples)),
        2 if frame.samples.len() == FRAME_LEN * 2 => Some(Cow::Owned(
            frame
                .samples
                .as_chunks::<2>()
                .0
                .iter()
                // The mean of two `i16` is an `i16`.
                .map(|[left, right]| ((i32::from(*left) + i32::from(*right)) / 2) as i16)
                .collect(),
        )),
        _ => None,
    }
}

/// An SDK error in words, with the access token struck out should a URL or header ever be
/// part of it.
fn describe(error: &dyn std::fmt::Display, token: &SecretString) -> RoomError {
    let message = error.to_string();
    let secret = token.expose_secret();
    if secret.is_empty() {
        RoomError::new(message)
    } else {
        RoomError::new(message.replace(secret, "<token>"))
    }
}

fn map_source(source: lk::track::TrackSource) -> TrackSource {
    match source {
        lk::track::TrackSource::Microphone => TrackSource::Microphone,
        lk::track::TrackSource::Camera => TrackSource::Camera,
        lk::track::TrackSource::Screenshare => TrackSource::ScreenShare,
        lk::track::TrackSource::ScreenshareAudio => TrackSource::ScreenShareAudio,
        lk::track::TrackSource::Unknown => TrackSource::Unknown,
    }
}

fn map_reason(reason: lk::DisconnectReason) -> DisconnectReason {
    use lk::DisconnectReason as Lk;
    match reason {
        Lk::ClientInitiated => DisconnectReason::ClientInitiated,
        Lk::DuplicateIdentity => DisconnectReason::DuplicateIdentity,
        Lk::ParticipantRemoved => DisconnectReason::ParticipantRemoved,
        Lk::RoomDeleted | Lk::RoomClosed => DisconnectReason::RoomDeleted,
        Lk::ServerShutdown => DisconnectReason::ServerShutdown,
        // What the SDK says when it gave up restoring the connection.
        Lk::UnknownReason
        | Lk::SignalClose
        | Lk::ConnectionTimeout
        | Lk::MediaFailure
        | Lk::StateMismatch => DisconnectReason::ConnectionLost,
        other => DisconnectReason::Other(format!("{other:?}")),
    }
}

/// The salt of the key derivation (`livekit-client`'s `SALT`, the SDK's default).
pub const E2EE_RATCHET_SALT: &str = "LKFrameEncryptionKey";

/// How the original's `ExternalE2EEKeyProvider` encrypts: a shared key, no ratcheting, no
/// tolerance for frames that fail to decrypt. The key is the string's UTF-8 bytes, not its
/// base64 decoding; the SDK derives the AES key from them with PBKDF2-SHA-256.
fn e2ee_options(key: &SecretString) -> lk::e2ee::E2eeOptions {
    use lk::e2ee::key_provider::{KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions};
    let options = KeyProviderOptions {
        ratchet_window_size: 0,
        ratchet_salt: E2EE_RATCHET_SALT.as_bytes().to_vec(),
        failure_tolerance: -1,
        key_derivation_algorithm: KeyDerivationAlgorithm::PBKDF2,
        ..KeyProviderOptions::default()
    };
    lk::e2ee::E2eeOptions {
        encryption_type: lk::e2ee::EncryptionType::Gcm,
        key_provider: KeyProvider::with_shared_key(
            options,
            key.expose_secret().as_bytes().to_vec(),
        ),
    }
}

/// Which participants of an encrypted room have tracks that should decrypt and have not.
///
/// The SDK reports a participant's frames as decrypting when the first one does, and, with
/// the original's failure tolerance (none, `-1`), never reports that they do not. So a
/// subscribed track that is not muted (its frames are flowing) is watched from the moment
/// it is subscribed or unmuted, and its participant is reported as not decrypting once,
/// [`E2EE_DECRYPT_GRACE`] later, unless the SDK said its frames decrypt in the meantime.
///
/// Plain state, no I/O: the [`Pump`] feeds it and reports what [`DecryptWatch::expired`]
/// hands out. Does nothing in a room without encryption.
#[derive(Debug, Default)]
struct DecryptWatch {
    encrypted: bool,
    /// Watched tracks, by (identity, sid), and when they are due.
    pending: HashMap<(String, String), Instant>,
    /// Participants whose frames the SDK said decrypt.
    decrypting: HashSet<String>,
    /// Participants reported as not decrypting, until they do.
    failing: HashSet<String>,
}

impl DecryptWatch {
    fn new(encrypted: bool) -> Self {
        Self {
            encrypted,
            ..Self::default()
        }
    }

    /// A track whose frames are flowing to this client.
    fn watch(&mut self, key: (String, String), now: Instant) {
        if self.encrypted && !self.decrypting.contains(&key.0) {
            self.pending.insert(key, now + E2EE_DECRYPT_GRACE);
        }
    }

    /// The track is muted, unsubscribed or gone: nothing to judge it by.
    fn forget(&mut self, key: &(String, String)) {
        self.pending.remove(key);
    }

    fn left(&mut self, identity: &str) {
        self.pending.retain(|(owner, _), _| owner != identity);
        self.decrypting.remove(identity);
        self.failing.remove(identity);
    }

    /// The SDK's word on a participant's frames.
    fn reported(&mut self, identity: &str, ok: bool) {
        if ok {
            self.decrypting.insert(identity.to_owned());
            self.failing.remove(identity);
            self.pending.retain(|(owner, _), _| owner != identity);
        } else {
            self.decrypting.remove(identity);
            self.failing.insert(identity.to_owned());
        }
    }

    fn due(&self) -> Option<Instant> {
        self.pending.values().min().copied()
    }

    /// The participants that newly count as not decrypting at `now`.
    fn expired(&mut self, now: Instant) -> Vec<String> {
        let mut identities = Vec::new();
        self.pending.retain(|(identity, _), due| {
            if *due > now {
                return true;
            }
            if !identities.contains(identity) {
                identities.push(identity.clone());
            }
            false
        });
        identities.retain(|identity| {
            !self.decrypting.contains(identity) && self.failing.insert(identity.clone())
        });
        identities.sort();
        identities
    }
}

/// Whether frames of a participant in this encryption state decrypt.
fn decrypts(state: lk::webrtc::native::frame_cryptor::EncryptionState) -> bool {
    use lk::webrtc::native::frame_cryptor::EncryptionState as State;
    matches!(state, State::New | State::Ok | State::KeyRatcheted)
}

/// Round-trip time of the connection in use, from a statistics report.
fn rtt_in(stats: &[RtcStats]) -> Option<Duration> {
    stats.iter().find_map(|entry| match entry {
        RtcStats::CandidatePair(pair)
            if pair.candidate_pair.nominated
                && pair.candidate_pair.current_round_trip_time.is_finite()
                && pair.candidate_pair.current_round_trip_time > 0.0 =>
        {
            Duration::try_from_secs_f64(pair.candidate_pair.current_round_trip_time).ok()
        }
        _ => None,
    })
}

/// Bytes received by the transports of a statistics report.
fn transport_bytes_received(stats: &[RtcStats]) -> u64 {
    stats
        .iter()
        .map(|entry| match entry {
            RtcStats::Transport(transport) => transport.transport.bytes_received,
            _ => 0,
        })
        .sum()
}

/// Data packets that arrived before the room knew who sent them.
///
/// A participant's packets travel on the data channel and its announcement on the signalling
/// connection, and nothing orders the two: what a newcomer sends as soon as it is connected
/// is regularly there first. The SDK then reports the packet without a sender (it resolves
/// the sender against the participants it knows and keeps no name otherwise), and the
/// original client drops it. Here it is kept, and goes to the participant announced next:
///
/// - only if the announcement comes within [`EARLY_DATA_HOLD`] of the packet;
/// - only if no second participant is announced within [`EARLY_DATA_SETTLE`] of the first.
///   Two arrivals at once (a whole channel being moved) leave the sender uncertain, and
///   every kept packet is dropped, as the original would have;
/// - in order: what the participant sends while its kept packets wait is queued behind them.
///   Those packets have a sender the SDK named, so they are never dropped: when the kept
///   ones are, or when the participant leaves, they are handed out at once.
///
/// What remains a guess: a packet from someone announced more than [`EARLY_DATA_SETTLE`]
/// after another newcomer, or from nobody (the server's API, a participant that left), is
/// taken for that newcomer's. The protocol on the data channel has every client answer the
/// first advertisement of an identity with its own, which puts such a mistake right.
///
/// Plain state, no I/O: the [`Pump`] feeds it and delivers what [`EarlyData::settle`] hands
/// out.
#[derive(Debug, Default)]
struct EarlyData {
    /// Packets without a sender, oldest first.
    unnamed: VecDeque<UnnamedPacket>,
    /// Sum of the payload sizes in `unnamed`.
    bytes: usize,
    /// Packets taken for a participant that was just announced.
    claim: Option<Claim>,
}

/// A data packet without its sender.
#[derive(Debug, PartialEq, Eq)]
struct Packet {
    topic: String,
    payload: Vec<u8>,
}

#[derive(Debug)]
struct UnnamedPacket {
    packet: Packet,
    arrived: Instant,
}

#[derive(Debug)]
struct Claim {
    identity: String,
    /// The packets without a sender that are taken for `identity`'s, in the order of
    /// arrival.
    kept: Vec<Packet>,
    /// What `identity` sent since, by the SDK's word, waiting behind `kept`.
    sent: Vec<Packet>,
    /// When the packets are the participant's for good.
    due: Instant,
}

impl EarlyData {
    /// A packet arrived whose sender the SDK could not name.
    fn unnamed(&mut self, topic: String, payload: Vec<u8>, now: Instant) {
        self.expire(now);
        if payload.len() > EARLY_DATA_MAX_BYTES {
            return;
        }
        self.bytes += payload.len();
        self.unnamed.push_back(UnnamedPacket {
            packet: Packet { topic, payload },
            arrived: now,
        });
        while self.unnamed.len() > EARLY_DATA_MAX_PACKETS || self.bytes > EARLY_DATA_MAX_BYTES {
            self.drop_oldest();
        }
    }

    /// A packet arrived from `identity`. Returns it if it is to be delivered now; `None`
    /// if it was queued behind the packets kept for that participant.
    fn named(&mut self, identity: &str, topic: String, payload: Vec<u8>) -> Option<Packet> {
        let packet = Packet { topic, payload };
        match &mut self.claim {
            Some(claim) if claim.identity == identity => {
                claim.sent.push(packet);
                None
            }
            _ => Some(packet),
        }
    }

    /// `identity` was announced. Call [`EarlyData::settle`] first: a claim that is due is
    /// not put in doubt by a later arrival.
    ///
    /// Returns what is to be delivered now: when this arrival puts an earlier newcomer's
    /// claim in doubt, that newcomer and the packets it sent under its own name, which
    /// waited behind the kept ones.
    fn announced(&mut self, identity: &str, now: Instant) -> Option<(String, Vec<Packet>)> {
        self.expire(now);
        if let Some(claim) = self.claim.take() {
            // Two arrivals at once: the packets without a sender are one's or the other's.
            self.unnamed.clear();
            self.bytes = 0;
            return claim.released();
        }
        if self.unnamed.is_empty() {
            return None;
        }
        self.bytes = 0;
        self.claim = Some(Claim {
            identity: identity.to_owned(),
            kept: self.unnamed.drain(..).map(|held| held.packet).collect(),
            sent: Vec::new(),
            due: now + EARLY_DATA_SETTLE,
        });
        None
    }

    /// `identity` left; what was kept for it has nobody to come from.
    ///
    /// Returns what is to be delivered before the departure is reported: the packets it
    /// sent under its own name while the kept ones waited.
    fn left(&mut self, identity: &str) -> Option<(String, Vec<Packet>)> {
        self.claim
            .take_if(|claim| claim.identity == identity)?
            .released()
    }

    /// When [`EarlyData::settle`] has something to hand out.
    fn due(&self) -> Option<Instant> {
        self.claim.as_ref().map(|claim| claim.due)
    }

    /// The sender and the packets that are its for good at `now`.
    fn settle(&mut self, now: Instant) -> Option<(String, Vec<Packet>)> {
        let mut claim = self.claim.take_if(|claim| claim.due <= now)?;
        claim.kept.append(&mut claim.sent);
        Some((claim.identity, claim.kept))
    }

    /// Drops the packets no announcement came for in time.
    fn expire(&mut self, now: Instant) {
        while self
            .unnamed
            .front()
            .is_some_and(|packet| now.duration_since(packet.arrived) > EARLY_DATA_HOLD)
        {
            self.drop_oldest();
        }
    }

    fn drop_oldest(&mut self) {
        if let Some(held) = self.unnamed.pop_front() {
            self.bytes -= held.packet.payload.len();
        }
    }
}

impl Claim {
    /// Gives up the packets without a sender; what the participant sent under its own name
    /// stays its, if there is any.
    fn released(self) -> Option<(String, Vec<Packet>)> {
        (!self.sent.is_empty()).then_some((self.identity, self.sent))
    }
}

/// Completes at `due`; never, without one.
async fn wait_until(due: Option<Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(tokio::time::Instant::from_std(due)).await,
        None => std::future::pending().await,
    }
}

/// Reports the round-trip time of `room`'s connection every [`RTT_PROBE_INTERVAL`], until
/// nobody listens. A task of its own: the statistics can take [`STATS_TIMEOUT`] to come (or
/// not to), and the room's events must not wait behind them.
async fn probe_rtt(room: Arc<lk::Room>, events: mpsc::Sender<RoomEvent>) {
    let mut probe = tokio::time::interval(RTT_PROBE_INTERVAL);
    probe.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        probe.tick().await;
        if let Some(rtt) = measure_rtt(&room).await
            && events.send(RoomEvent::Rtt(rtt)).await.is_err()
        {
            return;
        }
    }
}

/// Measures the round-trip time of `room`'s connection; `None` when there is no answer.
async fn measure_rtt(room: &lk::Room) -> Option<Duration> {
    let stats = tokio::time::timeout(STATS_TIMEOUT, room.get_stats())
        .await
        .ok()?
        .ok()?;
    rtt_in(&stats.publisher_stats).or_else(|| rtt_in(&stats.subscriber_stats))
}

/// Forwards what the SDK reports, as [`RoomEvent`]s, until the room ends or nobody listens.
struct Pump {
    /// For the round-trip time only.
    room: Arc<lk::Room>,
    sdk_events: mpsc::UnboundedReceiver<lk::RoomEvent>,
    events: mpsc::Sender<RoomEvent>,
    /// One task per subscribed audio track, reading its frames, and the one measuring the
    /// round-trip time. Aborted with the pump.
    streams: JoinSet<()>,
    stream_handles: HashMap<(String, String), AbortHandle>,
    /// Data packets waiting for their sender to be announced.
    early: EarlyData,
    /// Subscribed tracks of an encrypted room that have not decrypted yet.
    decrypt: DecryptWatch,
    /// Participants that are not active yet, and what waits behind their arrival.
    arrivals: Arrivals,
    /// Screen-share tracks the room is unpublishing itself (see [`Joined::unpublishing`]).
    unpublishing: Arc<Mutex<HashSet<String>>>,
}

/// Remote participants that are in the room but cannot receive data yet (#125).
///
/// The original's clients send a newcomer their codec advertisement when the participant is
/// announced to them, and with native sharers that advertisement decides other clients'
/// codecs; sent before the newcomer's data channel is up, it may never arrive. So a
/// participant is reported as joined only once the SDK says it is *active*, or after
/// [`PARTICIPANT_ACTIVE_FALLBACK`] if it never says so. What the room learns of it before
/// (its tracks, mutes, data) waits behind the arrival, so the session still sees
/// `ParticipantJoined` before `TrackPublished`. A participant that leaves before it was
/// reported was never there.
///
/// Plain state, no I/O: the [`Pump`] feeds it and sends what it hands out.
#[derive(Debug, Default)]
struct Arrivals {
    pending: HashMap<String, PendingArrival>,
}

#[derive(Debug)]
struct PendingArrival {
    due: Instant,
    held: Vec<RoomEvent>,
}

impl Arrivals {
    /// `identity` is in the room; `true` if it is to be reported as joined now.
    fn connected(&mut self, identity: &str, active: bool, now: Instant) -> bool {
        if active {
            self.pending.remove(identity);
            return true;
        }
        self.pending.insert(
            identity.to_owned(),
            PendingArrival {
                due: now + PARTICIPANT_ACTIVE_FALLBACK,
                held: Vec::new(),
            },
        );
        false
    }

    /// `event` concerns `identity`: handed back if it is to be sent now, kept if it waits
    /// behind the participant's arrival.
    fn hold(&mut self, identity: &str, event: RoomEvent) -> Option<RoomEvent> {
        match self.pending.get_mut(identity) {
            Some(pending) => {
                if pending.held.len() < ARRIVAL_MAX_HELD {
                    pending.held.push(event);
                }
                None
            }
            None => Some(event),
        }
    }

    /// `identity` turned active: its arrival and what waited behind it, in order; nothing
    /// if it was reported already.
    fn active(&mut self, identity: &str) -> Vec<RoomEvent> {
        self.pending
            .remove(identity)
            .map(|pending| Self::release(identity.to_owned(), pending))
            .unwrap_or_default()
    }

    /// `identity` left; `true` if it had been reported as joined (and its departure is to
    /// be reported too).
    fn left(&mut self, identity: &str) -> bool {
        self.pending.remove(identity).is_none()
    }

    fn due(&self) -> Option<Instant> {
        self.pending.values().map(|pending| pending.due).min()
    }

    /// The arrivals that waited long enough at `now`, as [`Arrivals::active`] would give
    /// them.
    fn expired(&mut self, now: Instant) -> Vec<RoomEvent> {
        let mut identities: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, pending)| pending.due <= now)
            .map(|(identity, _)| identity.clone())
            .collect();
        identities.sort();
        identities
            .into_iter()
            .flat_map(|identity| self.active(&identity))
            .collect()
    }

    fn release(identity: String, pending: PendingArrival) -> Vec<RoomEvent> {
        std::iter::once(RoomEvent::ParticipantJoined { identity })
            .chain(pending.held)
            .collect()
    }
}

/// The session stopped listening.
struct Gone;

impl Pump {
    async fn run(mut self) {
        self.streams
            .spawn(probe_rtt(Arc::clone(&self.room), self.events.clone()));
        loop {
            let step = tokio::select! {
                () = self.events.closed() => break,
                event = self.sdk_events.recv() => match event {
                    Some(event) => self.on_event(event).await,
                    // The SDK is gone without a word; the session reads the end of the
                    // stream as a lost connection.
                    None => break,
                },
                // The packets kept for a newcomer are its for good.
                () = wait_until(self.early.due()) => self.deliver_early_data().await,
                // A track that should have decrypted by now.
                () = wait_until(self.decrypt.due()) => self.report_undecryptable().await,
                // A participant that never said it is active.
                () = wait_until(self.arrivals.due()) => {
                    let released = self.arrivals.expired(Instant::now());
                    self.send_all(released).await
                }
                // Reap the readers of tracks that ended.
                Some(_) = self.streams.join_next() => Ok(false),
            };
            match step {
                Ok(false) => {}
                // The room ended, or nobody listens.
                Ok(true) | Err(Gone) => break,
            }
        }
    }

    async fn send(&self, event: RoomEvent) -> Result<bool, Gone> {
        self.events
            .send(event)
            .await
            .map(|()| false)
            .map_err(|_| Gone)
    }

    async fn send_all(&self, events: Vec<RoomEvent>) -> Result<bool, Gone> {
        for event in events {
            self.send(event).await?;
        }
        Ok(false)
    }

    /// Sends `event`, which concerns `identity`, unless it waits behind the participant's
    /// arrival.
    async fn report(&mut self, identity: &str, event: RoomEvent) -> Result<bool, Gone> {
        match self.arrivals.hold(identity, event) {
            Some(event) => self.send(event).await,
            None => Ok(false),
        }
    }

    /// Reports the participants whose tracks did not decrypt in time.
    async fn report_undecryptable(&mut self) -> Result<bool, Gone> {
        for identity in self.decrypt.expired(Instant::now()) {
            self.report(
                &identity.clone(),
                RoomEvent::E2eeState {
                    identity,
                    ok: false,
                },
            )
            .await?;
        }
        Ok(false)
    }

    /// Passes on the early packets whose sender is settled.
    async fn deliver_early_data(&mut self) -> Result<bool, Gone> {
        let settled = self.early.settle(Instant::now());
        self.deliver(settled).await
    }

    /// Passes on the packets [`EarlyData`] handed out, in order.
    async fn deliver(&mut self, released: Option<(String, Vec<Packet>)>) -> Result<bool, Gone> {
        if let Some((identity, packets)) = released {
            for Packet { topic, payload } in packets {
                self.report(
                    &identity,
                    RoomEvent::Data {
                        identity: identity.clone(),
                        topic,
                        payload,
                    },
                )
                .await?;
            }
        }
        Ok(false)
    }

    /// Forwards one SDK event; `Ok(true)` when it was the room's last.
    async fn on_event(&mut self, event: lk::RoomEvent) -> Result<bool, Gone> {
        match event {
            lk::RoomEvent::Connected {
                participants_with_tracks,
            } => {
                for (participant, publications) in participants_with_tracks {
                    let identity = participant.identity().as_str().to_owned();
                    let active = participant.state() == lk::participant::ParticipantState::Active;
                    if self.arrivals.connected(&identity, active, Instant::now()) {
                        self.send(RoomEvent::ParticipantJoined {
                            identity: identity.clone(),
                        })
                        .await?;
                    }
                    for publication in publications {
                        self.report_publication(
                            &identity,
                            publication.sid().as_str(),
                            publication.source(),
                            publication.is_muted(),
                        )
                        .await?;
                    }
                }
                Ok(false)
            }
            lk::RoomEvent::ParticipantConnected(participant) => {
                let identity = participant.identity().as_str().to_owned();
                // What an earlier newcomer was due is not put in doubt by this one.
                self.deliver_early_data().await?;
                // What an earlier newcomer sent under its own name is delivered even when
                // this arrival leaves the sender of the packets kept for it uncertain.
                let released = self.early.announced(&identity, Instant::now());
                self.deliver(released).await?;
                let active = participant.state() == lk::participant::ParticipantState::Active;
                if self.arrivals.connected(&identity, active, Instant::now()) {
                    self.send(RoomEvent::ParticipantJoined { identity }).await
                } else {
                    Ok(false)
                }
            }
            lk::RoomEvent::ParticipantActive(participant) => {
                let released = self.arrivals.active(participant.identity().as_str());
                self.send_all(released).await
            }
            lk::RoomEvent::ParticipantDisconnected(participant) => {
                let identity = participant.identity().as_str().to_owned();
                let released = self.early.left(&identity);
                self.deliver(released).await?;
                self.stop_streams(|(owner, _)| *owner == identity);
                self.decrypt.left(&identity);
                if self.arrivals.left(&identity) {
                    self.send(RoomEvent::ParticipantLeft { identity }).await
                } else {
                    Ok(false)
                }
            }
            lk::RoomEvent::TrackPublished {
                publication,
                participant,
            } => {
                self.report_publication(
                    participant.identity().as_str(),
                    publication.sid().as_str(),
                    publication.source(),
                    publication.is_muted(),
                )
                .await
            }
            lk::RoomEvent::TrackUnpublished {
                publication,
                participant,
            } => {
                let key = (
                    participant.identity().as_str().to_owned(),
                    publication.sid().as_str().to_owned(),
                );
                self.stop_streams(|other| *other == key);
                self.decrypt.forget(&key);
                let identity = key.0.clone();
                self.report(
                    &identity,
                    RoomEvent::TrackUnpublished {
                        identity: key.0,
                        sid: key.1,
                    },
                )
                .await
            }
            lk::RoomEvent::TrackMuted {
                participant: lk::participant::Participant::Remote(participant),
                publication,
            } => {
                let identity = participant.identity().as_str().to_owned();
                self.decrypt
                    .forget(&(identity.clone(), publication.sid().as_str().to_owned()));
                self.report(
                    &identity,
                    RoomEvent::TrackMuted {
                        identity: identity.clone(),
                        sid: publication.sid().as_str().to_owned(),
                        muted: true,
                    },
                )
                .await
            }
            lk::RoomEvent::TrackUnmuted {
                participant: lk::participant::Participant::Remote(participant),
                publication,
            } => {
                let key = (
                    participant.identity().as_str().to_owned(),
                    publication.sid().as_str().to_owned(),
                );
                if self.stream_handles.contains_key(&key) {
                    self.decrypt.watch(key.clone(), Instant::now());
                }
                let identity = key.0.clone();
                self.report(
                    &identity,
                    RoomEvent::TrackMuted {
                        identity: key.0,
                        sid: key.1,
                        muted: false,
                    },
                )
                .await
            }
            lk::RoomEvent::ConnectionStateChanged(state) => {
                tracing::debug!(
                    since_join_ms = crate::trace::ms(),
                    ?state,
                    "voice: room connection state"
                );
                Ok(false)
            }
            lk::RoomEvent::TrackSubscribed {
                track: lk::track::RemoteTrack::Audio(track),
                publication,
                participant,
            } => {
                // At `info`: a log of "nobody can be heard" must say whether the SDK
                // handed the track over at all (#931).
                tracing::info!(
                    since_join_ms = crate::trace::ms(),
                    sid = %publication.sid().as_str(),
                    source = ?publication.source(),
                    "voice: subscribed to an audio track"
                );
                let key = (
                    participant.identity().as_str().to_owned(),
                    publication.sid().as_str().to_owned(),
                );
                self.stop_streams(|other| *other == key);
                // Screen-share audio is stereo, and a microphone published as stereo
                // (#1562, `TF_STEREO`); voice is otherwise mono.
                let channels: u8 = if publication.source()
                    == lk::track::TrackSource::ScreenshareAudio
                    || publication
                        .audio_features()
                        .contains(&lk::prelude::AudioTrackFeature::TfStereo)
                {
                    2
                } else {
                    1
                };
                let stream = NativeAudioStream::new(
                    track.rtc_track(),
                    SAMPLE_RATE as i32,
                    i32::from(channels),
                );
                let handle = self.streams.spawn(read_track(
                    stream,
                    key.clone(),
                    channels,
                    self.events.clone(),
                ));
                if !publication.is_muted() {
                    self.decrypt.watch(key.clone(), Instant::now());
                }
                self.stream_handles.insert(key, handle);
                Ok(false)
            }
            lk::RoomEvent::TrackSubscribed {
                track: lk::track::RemoteTrack::Video(track),
                publication,
                participant,
            } => {
                tracing::debug!(
                    since_join_ms = crate::trace::ms(),
                    identity = %participant.identity().as_str(),
                    sid = %publication.sid().as_str(),
                    "voice: subscribed to video"
                );
                let key = (
                    participant.identity().as_str().to_owned(),
                    publication.sid().as_str().to_owned(),
                );
                self.stop_streams(|other| *other == key);
                // One frame queued, the oldest dropped: late video is worth nothing either.
                let stream = NativeVideoStream::new(track.rtc_track());
                let handle =
                    self.streams
                        .spawn(read_video(stream, key.clone(), self.events.clone()));
                if !publication.is_muted() {
                    self.decrypt.watch(key.clone(), Instant::now());
                }
                self.stream_handles.insert(key, handle);
                Ok(false)
            }
            lk::RoomEvent::TrackUnsubscribed {
                publication,
                participant,
                ..
            } => {
                tracing::debug!(
                    since_join_ms = crate::trace::ms(),
                    identity = %participant.identity().as_str(),
                    sid = %publication.sid().as_str(),
                    "voice: unsubscribed"
                );
                let key = (
                    participant.identity().as_str().to_owned(),
                    publication.sid().as_str().to_owned(),
                );
                self.stop_streams(|other| *other == key);
                self.decrypt.forget(&key);
                Ok(false)
            }
            lk::RoomEvent::ActiveSpeakersChanged { speakers } => {
                let identities = speakers
                    .iter()
                    .map(|speaker| speaker.identity().as_str().to_owned())
                    .collect();
                self.send(RoomEvent::ActiveSpeakers(identities)).await
            }
            lk::RoomEvent::DataReceived {
                payload,
                topic,
                participant: Some(participant),
                ..
            } => {
                let identity = participant.identity().as_str().to_owned();
                match self
                    .early
                    .named(&identity, topic.unwrap_or_default(), payload.to_vec())
                {
                    Some(Packet { topic, payload }) => {
                        self.report(
                            &identity.clone(),
                            RoomEvent::Data {
                                identity,
                                topic,
                                payload,
                            },
                        )
                        .await
                    }
                    // Queued behind the packets kept for this participant.
                    None => Ok(false),
                }
            }
            // The sender is not announced yet (or never will be): kept for the announcement.
            lk::RoomEvent::DataReceived {
                payload,
                topic,
                participant: None,
                ..
            } => {
                self.early
                    .unnamed(topic.unwrap_or_default(), payload.to_vec(), Instant::now());
                Ok(false)
            }
            lk::RoomEvent::E2eeStateChanged {
                participant: lk::participant::Participant::Remote(participant),
                state,
            } => {
                let identity = participant.identity().as_str().to_owned();
                let ok = decrypts(state);
                self.decrypt.reported(&identity, ok);
                self.report(&identity.clone(), RoomEvent::E2eeState { identity, ok })
                    .await
            }
            // The server removed one of the screen share's tracks or the camera's (those the
            // room takes down itself are not reported).
            lk::RoomEvent::LocalTrackUnpublished { publication, .. }
                if is_reported_local(publication.source()) =>
            {
                let sid = publication.sid().as_str().to_owned();
                let own = self
                    .unpublishing
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&sid);
                if own {
                    Ok(false)
                } else {
                    self.send(RoomEvent::LocalTrackUnpublished { sid }).await
                }
            }
            // A full reconnect published the screen share or the camera again under new sids.
            lk::RoomEvent::LocalTrackRepublished {
                previous_sid,
                publication,
                ..
            } if is_reported_local(publication.source()) => {
                self.send(RoomEvent::LocalTrackUnpublished {
                    sid: previous_sid.as_str().to_owned(),
                })
                .await?;
                self.send(RoomEvent::LocalTrackPublished {
                    sid: publication.sid().as_str().to_owned(),
                    source: map_source(publication.source()),
                })
                .await
            }
            lk::RoomEvent::Reconnecting => self.send(RoomEvent::Reconnecting).await,
            lk::RoomEvent::Reconnected => self.send(RoomEvent::Reconnected).await,
            lk::RoomEvent::Disconnected { reason } => {
                self.send(RoomEvent::Disconnected {
                    reason: map_reason(reason),
                })
                .await?;
                Ok(true)
            }
            lk::RoomEvent::TrackSubscriptionFailed {
                track_sid, error, ..
            } => {
                // The track stays unheard; the session's watch reports it (#931).
                tracing::warn!(
                    since_join_ms = crate::trace::ms(),
                    sid = %track_sid.as_str(),
                    %error,
                    "voice: the room could not subscribe to a track"
                );
                Ok(false)
            }
            // The local participant's own tracks and state, video, and what this client
            // has no use for.
            _ => Ok(false),
        }
    }

    /// Reports a remote track, and that it is muted if it is.
    async fn report_publication(
        &mut self,
        identity: &str,
        sid: &str,
        source: lk::track::TrackSource,
        muted: bool,
    ) -> Result<bool, Gone> {
        self.report(
            identity,
            RoomEvent::TrackPublished {
                identity: identity.to_owned(),
                sid: sid.to_owned(),
                source: map_source(source),
            },
        )
        .await?;
        if muted {
            self.report(
                identity,
                RoomEvent::TrackMuted {
                    identity: identity.to_owned(),
                    sid: sid.to_owned(),
                    muted: true,
                },
            )
            .await?;
        }
        Ok(false)
    }

    /// Stops reading the tracks `matching` selects.
    fn stop_streams(&mut self, matching: impl Fn(&(String, String)) -> bool) {
        self.stream_handles.retain(|key, handle| {
            if matching(key) {
                handle.abort();
                false
            } else {
                true
            }
        });
    }
}

/// Reads one subscribed track and passes its audio on, 10 ms at a time, until the track
/// ends or nobody listens. Frames the session has no room for are dropped: late audio is
/// worth nothing.
async fn read_track(
    mut stream: NativeAudioStream,
    (identity, sid): (String, String),
    channels: u8,
    events: mpsc::Sender<RoomEvent>,
) {
    let frame_len = FRAME_LEN * usize::from(channels);
    let mut other_format_logged = false;
    // A receiving track hands out 10 ms every 10 ms from the moment it exists, silence
    // included, but only while WebRTC's process-wide audio device pulls audio from the
    // receivers. Nothing at all from a track the SDK handed over means that pull stopped
    // (#931): said here, so that a log tells it from a subscription that never completed,
    // and the device is started again in the call. Should that not help either, the next
    // join makes the WebRTC runtime again.
    let mut first_wait = Some(FIRST_FRAME_WAIT);
    loop {
        let next = match first_wait.take() {
            Some(wait) => match tokio::time::timeout(wait, stream.next()).await {
                Ok(next) => next,
                Err(_) => {
                    tracing::warn!(
                        since_join_ms = crate::trace::ms(),
                        %sid,
                        waited_ms = wait.as_millis(),
                        "voice: WebRTC hands a subscribed audio track no audio at all: its \
                         audio device does not pull audio from the receivers (#931)"
                    );
                    restart_webrtc_audio_device("a subscribed track received no audio at all")
                        .await;
                    match tokio::time::timeout(wait, stream.next()).await {
                        Ok(next) => {
                            tracing::info!(
                                since_join_ms = crate::trace::ms(),
                                %sid,
                                "voice: the subscribed audio track receives audio since \
                                 WebRTC's audio device was started again (#931)"
                            );
                            next
                        }
                        Err(_) => {
                            tracing::warn!(
                                since_join_ms = crate::trace::ms(),
                                %sid,
                                "voice: starting WebRTC's audio device again did not help; \
                                 the WebRTC runtime is made again at the next join (#931)"
                            );
                            webrtc_audio_stalled();
                            stream.next().await
                        }
                    }
                }
            },
            None => stream.next().await,
        };
        let Some(frame) = next else { break };
        if frame.sample_rate != SAMPLE_RATE || frame.num_channels != u32::from(channels) {
            // The stream converts to what it was asked for; anything else is dropped, and
            // said once (#931).
            if !std::mem::replace(&mut other_format_logged, true) {
                tracing::warn!(
                    %sid,
                    sample_rate = frame.sample_rate,
                    channels = frame.num_channels,
                    "voice: a subscribed audio track delivers frames of another format; \
                     they are dropped"
                );
            }
            continue;
        }
        // WebRTC delivers 10 ms at a time; anything else is cut to that, never trusted.
        for samples in frame.data.chunks_exact(frame_len) {
            let event = RoomEvent::Audio {
                identity: identity.clone(),
                sid: sid.clone(),
                samples: Frame10ms {
                    samples: samples.to_vec(),
                    channels,
                },
            };
            if let Err(mpsc::error::TrySendError::Closed(_)) = events.try_send(event) {
                return;
            }
        }
    }
    // Only an unsubscribe or the end of the room stops a reader (by aborting it); a stream
    // that ends by itself leaves its participant unheard (#931).
    tracing::warn!(
        %sid,
        "voice: a subscribed audio track's stream ended; its participant is not heard until \
         it is subscribed again (#931)"
    );
}

/// How long a subscribed audio track may hand out nothing at all before that is logged: it
/// hands out its first 10 ms within one pull of the audio device, 10 ms.
const FIRST_FRAME_WAIT: Duration = Duration::from_secs(3);

/// Whether a track of this client's is one whose removal or republication the session
/// hears of: the screen share's and the camera's.
fn is_reported_local(source: lk::track::TrackSource) -> bool {
    matches!(
        source,
        lk::track::TrackSource::Screenshare
            | lk::track::TrackSource::ScreenshareAudio
            | lk::track::TrackSource::Camera
    )
}

/// Reads one subscribed video track and passes its frames on as I420, until the track ends
/// or nobody listens. Frames the session has no room for are dropped.
async fn read_video(
    mut stream: NativeVideoStream,
    (identity, sid): (String, String),
    events: mpsc::Sender<RoomEvent>,
) {
    // `FLUXER_FRAME_CHECK=1` (#589): count decoded frames whose top strip is black while the
    // rest is not, or whose top is a later frame's, and log each one.
    let mut check = FrameCheck::enabled().then(StreamCheck::default);
    while let Some(frame) = stream.next().await {
        let Some(i420) = rtc_to_i420(frame.buffer.as_ref()) else {
            continue;
        };
        let frame = from_rtc_i420(&i420, frame.timestamp_us);
        if let Some(check) = check.as_mut() {
            log_frame_check(check, &frame, "received", &sid);
        }
        let event = RoomEvent::Video {
            identity: identity.clone(),
            sid: sid.clone(),
            frame,
        };
        if let Err(mpsc::error::TrySendError::Closed(_)) = events.try_send(event) {
            return;
        }
    }
}

/// Feeds one frame to the `FLUXER_FRAME_CHECK` counters and logs what they report (#589).
/// `side` is `received` (decoded, per track `sid`) or `encoder-input` (what the screen
/// share hands to WebRTC's encoder).
fn log_frame_check(check: &mut StreamCheck, frame: &VideoFrame, side: &str, sid: &str) {
    for report in check.observe(frame) {
        match report {
            StreamReport::BlackTopAppeared => tracing::warn!(
                side,
                sid,
                width = frame.width,
                height = frame.height,
                frames = check.black.frames,
                black_top = check.black.black_top,
                flickers = check.black.flickers,
                "frame check: the top strip of a frame is black while the rest is not"
            ),
            StreamReport::Splice(splice) => tracing::warn!(
                side,
                sid,
                row = splice.row,
                rest_rows = splice.rest_rows,
                frames = check.black.frames,
                splices = check.splice.splices,
                "frame check: the top of a frame is a later frame's (torn)"
            ),
            StreamReport::BlackBand { row, rows } => tracing::warn!(
                side,
                sid,
                row,
                rows,
                width = frame.width,
                height = frame.height,
                frames = check.band.frames,
                banded = check.band.banded,
                "frame check: a band of black rows inside the frame (#589)"
            ),
            StreamReport::Totals => tracing::info!(
                side,
                sid,
                frames = check.black.frames,
                black_top = check.black.black_top,
                flickers = check.black.flickers,
                splices = check.splice.splices,
                banded = check.band.banded,
                "frame check totals"
            ),
        }
    }
}

pub(crate) mod pre_encoded;

/// The Windows hardware encoder of a share (#229, #888): the event that tells the session an
/// encoder was given up, and the one that says the codecs changed (a self-test passed, or
/// hardware was turned on or off), so that the next share is chosen with them.
#[cfg(all(windows, feature = "mf-encoder"))]
mod windows_encoder {
    use std::sync::atomic::{AtomicBool, Ordering};

    use flaxative_core::voice::{CodecCap, VideoCodec};
    use tokio::sync::mpsc;

    use super::pre_encoded::Fallback;
    use crate::room::{CodecCapabilities, RoomEvent};

    /// Whether the latest share allowed the hardware encoder ("Prefer hardware", #888): its
    /// H.264 is announced as hardware only then.
    static ALLOWED: AtomicBool = AtomicBool::new(false);

    /// Records whether hardware is allowed and keeps the room told when the hardware codecs
    /// change; tells it at once when the allowance itself changed.
    pub(super) fn listen(events: mpsc::Sender<RoomEvent>, allowed: bool) {
        let changed = ALLOWED.swap(allowed, Ordering::SeqCst) != allowed;
        let sender = events.clone();
        crate::hwenc::manager().set_listener(Some(std::sync::Arc::new(move || {
            let _ = sender.try_send(RoomEvent::CodecsChanged);
        })));
        if changed && crate::hwenc::manager().any_passed() {
            let _ = events.try_send(RoomEvent::CodecsChanged);
        }
    }

    /// The probe's capabilities with this process's hardware H.264 and GPUs: H.264 is
    /// hardware when an encoder passed its self-test and the latest share allowed it.
    pub(super) fn adjust(capabilities: &mut CodecCapabilities) {
        let manager = crate::hwenc::manager();
        if ALLOWED.load(Ordering::SeqCst) && manager.any_passed() {
            capabilities
                .encode
                .retain(|cap| cap.codec != VideoCodec::H264);
            capabilities.encode.push(CodecCap {
                codec: VideoCodec::H264,
                hardware: true,
            });
        }
        if capabilities.gpus.is_empty() {
            capabilities.gpus = crate::gpu::encoder_gpus();
        }
    }

    /// The event of a step given up.
    pub(super) fn event(codec: VideoCodec, fallback: &Fallback) -> RoomEvent {
        RoomEvent::EncoderFallback {
            codec,
            from: fallback.from.clone(),
            reason: fallback.reason.clone(),
            to: fallback.to.clone(),
        }
    }
}

pub mod apm {
    //! WebRTC's audio processing module, for the runtime's capture chain: echo cancellation
    //! and automatic gain control, which the pure-Rust chain of `flaxative-audio` does not
    //! have (Voice spec §12 Q3). Plain `i16` in and out; no LiveKit type is visible.
    //!
    //! Every call takes exactly 10 ms of 48 kHz audio, interleaved, 1 or 2 channels — the
    //! shape of `flaxative_audio::Frame`. Feed what is about to be **played** to
    //! [`Apm::process_render`] and what was **captured** to [`Apm::process_capture`], which
    //! cleans it in place.
    //!
    //! ```text
    //! let mut apm = Apm::new(ApmConfig { echo_cancellation: true, auto_gain: true, ..ApmConfig::default() });
    //! apm.process_render(&mut playback_frame, 2)?;   // the mixer's output, before the device
    //! apm.process_capture(&mut microphone_frame, 1)?; // before the rest of the chain
    //! ```

    use std::time::Duration;

    use livekit::webrtc::native::apm::AudioProcessingModule;

    use crate::room::{FRAME_LEN, SAMPLE_RATE};

    /// Which processing stages run.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ApmConfig {
        /// Remove what the speakers play from what the microphone hears.
        pub echo_cancellation: bool,
        /// Level the microphone automatically.
        pub auto_gain: bool,
        /// Remove rumble below the voice band.
        pub high_pass_filter: bool,
        /// WebRTC's noise suppression. The application's chain has RNNoise; off by default.
        pub noise_suppression: bool,
    }

    /// Why the module did not process a frame.
    #[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
    pub enum ApmError {
        /// The slice is not 10 ms of 48 kHz audio in 1 or 2 channels.
        #[error("not 10 ms of 48 kHz audio: {samples} samples in {channels} channels")]
        Shape { samples: usize, channels: u8 },
        /// The delay does not fit what the module accepts.
        #[error("stream delay out of range")]
        Delay,
        /// WebRTC refused, in its words.
        #[error("audio processing failed: {0}")]
        Processing(String),
    }

    /// One audio processing module. Used from one thread at a time; it can be moved to the
    /// thread that runs the capture chain.
    pub struct Apm {
        module: AudioProcessingModule,
        config: ApmConfig,
    }

    impl std::fmt::Debug for Apm {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter
                .debug_struct("Apm")
                .field("config", &self.config)
                .finish_non_exhaustive()
        }
    }

    impl Apm {
        /// A module running the stages of `config`.
        #[must_use]
        pub fn new(config: ApmConfig) -> Self {
            Self {
                module: AudioProcessingModule::new(
                    config.echo_cancellation,
                    config.auto_gain,
                    config.high_pass_filter,
                    config.noise_suppression,
                ),
                config,
            }
        }

        /// The stages this module runs.
        #[must_use]
        pub fn config(&self) -> ApmConfig {
            self.config
        }

        /// Processes 10 ms of captured (microphone) audio in place.
        pub fn process_capture(
            &mut self,
            samples: &mut [i16],
            channels: u8,
        ) -> Result<(), ApmError> {
            check_shape(samples, channels)?;
            self.module
                .process_stream(samples, SAMPLE_RATE as i32, i32::from(channels))
                .map_err(|error| ApmError::Processing(error.message))
        }

        /// Shows the module 10 ms of audio that is about to be played, so that the echo
        /// canceller knows what to remove from the capture.
        pub fn process_render(
            &mut self,
            samples: &mut [i16],
            channels: u8,
        ) -> Result<(), ApmError> {
            check_shape(samples, channels)?;
            self.module
                .process_reverse_stream(samples, SAMPLE_RATE as i32, i32::from(channels))
                .map_err(|error| ApmError::Processing(error.message))
        }

        /// Tells the echo canceller how long audio takes from [`Apm::process_render`] through
        /// the speakers and the microphone back to [`Apm::process_capture`].
        pub fn set_stream_delay(&mut self, delay: Duration) -> Result<(), ApmError> {
            let millis = i32::try_from(delay.as_millis()).map_err(|_| ApmError::Delay)?;
            self.module
                .set_stream_delay_ms(millis)
                .map_err(|_| ApmError::Delay)
        }
    }

    /// The SDK asserts on another shape; this client never panics on a frame.
    fn check_shape(samples: &[i16], channels: u8) -> Result<(), ApmError> {
        if matches!(channels, 1 | 2) && samples.len() == FRAME_LEN * usize::from(channels) {
            Ok(())
        } else {
            Err(ApmError::Shape {
                samples: samples.len(),
                channels,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::apm::{Apm, ApmConfig, ApmError};
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).expect("test URL")
    }

    #[test]
    fn signalling_base_keeps_the_path_prefix() {
        assert_eq!(
            signalling_base(&url("https://fluxer.example/livekit")).unwrap(),
            "https://fluxer.example/livekit"
        );
        assert_eq!(
            signalling_base(&url("wss://fluxer.example/a/b")).unwrap(),
            "wss://fluxer.example/a/b"
        );
    }

    #[test]
    fn signalling_base_drops_trailing_slash_query_and_fragment() {
        assert_eq!(
            signalling_base(&url("https://fluxer.example/livekit/")).unwrap(),
            "https://fluxer.example/livekit"
        );
        assert_eq!(
            signalling_base(&url("https://fluxer.example/livekit?x=1#y")).unwrap(),
            "https://fluxer.example/livekit"
        );
        assert_eq!(
            signalling_base(&url("ws://127.0.0.1:7880")).unwrap(),
            "ws://127.0.0.1:7880"
        );
        assert_eq!(
            signalling_base(&url("ws://127.0.0.1:7880/")).unwrap(),
            "ws://127.0.0.1:7880"
        );
    }

    /// What the SDK does with the base: it parses it and pushes `rtc` onto the path. The
    /// result must sit under the prefix (Review Focus 4).
    #[test]
    fn the_sdk_s_signalling_url_sits_under_the_prefix() {
        for endpoint in [
            "https://fluxer.example/livekit",
            "https://fluxer.example/livekit/",
        ] {
            let mut signalling = url(&signalling_base(&url(endpoint)).unwrap());
            signalling.path_segments_mut().unwrap().push("rtc");
            assert_eq!(signalling.path(), "/livekit/rtc", "{endpoint}");
        }
        let mut root = url(&signalling_base(&url("ws://127.0.0.1:7880/")).unwrap());
        root.path_segments_mut().unwrap().push("rtc");
        assert_eq!(root.path(), "/rtc");
    }

    #[test]
    fn signalling_base_refuses_what_is_not_a_web_address() {
        assert!(signalling_base(&url("file:///tmp/livekit")).is_err());
        assert!(signalling_base(&url("mailto:someone@fluxer.example")).is_err());
    }

    #[test]
    fn microphone_is_published_with_the_original_s_options() {
        let options = microphone_options(64_000, false);
        assert_eq!(options.source, lk::track::TrackSource::Microphone);
        assert!(options.red, "RED on");
        assert!(!options.dtx, "DTX off");
        assert_eq!(options.audio_encoding.unwrap().max_bitrate, 64_000);
        assert!(!options.stereo, "mono unless asked");
        let stereo = microphone_options(96_000, true);
        assert!(stereo.stereo, "forceStereo (#1562)");
        assert!(stereo.red && !stereo.dtx);
        assert_eq!(stereo.audio_encoding.unwrap().max_bitrate, 96_000);
    }

    #[test]
    fn microphone_bitrate_is_clamped_to_8_and_510_kbit() {
        assert_eq!(clamp_mic_bitrate(0), 8_000);
        assert_eq!(clamp_mic_bitrate(7_999), 8_000);
        assert_eq!(clamp_mic_bitrate(96_000), 96_000);
        assert_eq!(clamp_mic_bitrate(510_000), 510_000);
        assert_eq!(clamp_mic_bitrate(u32::MAX), 510_000);
        assert_eq!(
            microphone_options(u32::MAX, false)
                .audio_encoding
                .unwrap()
                .max_bitrate,
            510_000
        );
    }

    #[test]
    fn microphone_frames_take_the_track_s_channel_count() {
        let mono = Frame10ms {
            samples: (0..FRAME_LEN as i16).collect(),
            channels: 1,
        };
        let stereo = Frame10ms {
            samples: [100, -100].repeat(FRAME_LEN),
            channels: 2,
        };
        // As they are.
        assert_eq!(mic_samples(&mono, 1).unwrap().as_ref(), &mono.samples[..]);
        assert_eq!(
            mic_samples(&stereo, 2).unwrap().as_ref(),
            &stereo.samples[..]
        );
        // A mono frame on a stereo track: the same sample in both channels.
        let doubled = mic_samples(&mono, 2).unwrap();
        assert_eq!(doubled.len(), FRAME_LEN * 2);
        assert!(doubled.as_chunks::<2>().0.iter().all(|[l, r]| l == r));
        assert_eq!(doubled[2 * 7], 7);
        // A stereo frame on a mono track: mixed down.
        assert_eq!(
            mic_samples(&stereo, 1).unwrap().as_ref(),
            &vec![0; FRAME_LEN][..]
        );
        // Odd shapes go nowhere.
        let odd = Frame10ms {
            samples: vec![0; FRAME_LEN],
            channels: 2,
        };
        assert!(mic_samples(&odd, 2).is_none());
        assert!(mic_samples(&odd, 1).is_none());
    }

    #[test]
    fn stereo_microphone_frames_are_mixed_down_and_odd_shapes_dropped() {
        let mono = Frame10ms {
            samples: vec![7; FRAME_LEN],
            channels: 1,
        };
        assert_eq!(to_mono(&mono).unwrap().as_ref(), &vec![7; FRAME_LEN][..]);

        let stereo = Frame10ms {
            samples: [i16::MAX, i16::MAX - 2].repeat(FRAME_LEN),
            channels: 2,
        };
        assert_eq!(
            to_mono(&stereo).unwrap().as_ref(),
            &vec![i16::MAX - 1; FRAME_LEN][..]
        );

        for (len, channels) in [
            (FRAME_LEN - 1, 1),
            (FRAME_LEN, 2),
            (0, 1),
            (FRAME_LEN * 3, 3),
        ] {
            let odd = Frame10ms {
                samples: vec![0; len],
                channels,
            };
            assert!(
                to_mono(&odd).is_none(),
                "{len} samples, {channels} channels"
            );
        }
    }

    #[test]
    fn errors_never_carry_the_token() {
        let token = SecretString::from("header.payload.signature");
        let error = describe(
            &"handshake failed for wss://host/livekit/rtc?access_token=header.payload.signature",
            &token,
        );
        assert!(!error.to_string().contains("header.payload.signature"));
        assert!(error.to_string().contains("handshake failed"));
    }

    #[test]
    fn sources_and_reasons_are_mapped() {
        assert_eq!(
            map_source(lk::track::TrackSource::ScreenshareAudio),
            TrackSource::ScreenShareAudio
        );
        assert_eq!(
            map_source(lk::track::TrackSource::Unknown),
            TrackSource::Unknown
        );
        assert_eq!(
            map_reason(lk::DisconnectReason::DuplicateIdentity),
            DisconnectReason::DuplicateIdentity
        );
        assert_eq!(
            map_reason(lk::DisconnectReason::RoomClosed),
            DisconnectReason::RoomDeleted
        );
        assert_eq!(
            map_reason(lk::DisconnectReason::UnknownReason),
            DisconnectReason::ConnectionLost
        );
        assert!(matches!(
            map_reason(lk::DisconnectReason::JoinFailure),
            DisconnectReason::Other(_)
        ));
    }

    fn packet(byte: u8) -> Packet {
        Packet {
            topic: "topic".to_owned(),
            payload: vec![byte],
        }
    }

    fn keep(early: &mut EarlyData, byte: u8, now: Instant) {
        early.unnamed("topic".to_owned(), vec![byte], now);
    }

    /// Review Focus 2: what a newcomer sends before it is announced is not lost.
    #[test]
    fn early_data_goes_to_the_participant_announced_next() {
        let start = Instant::now();
        let mut early = EarlyData::default();
        assert_eq!(early.due(), None);
        keep(&mut early, 1, start);
        keep(&mut early, 2, start + Duration::from_millis(5));
        assert_eq!(early.due(), None, "nobody to give them to yet");

        let announced = start + Duration::from_millis(40);
        early.announced("user_1_a", announced);
        let due = announced + EARLY_DATA_SETTLE;
        assert_eq!(early.due(), Some(due));
        assert_eq!(early.settle(due - Duration::from_millis(1)), None);
        assert_eq!(
            early.settle(due),
            Some(("user_1_a".to_owned(), vec![packet(1), packet(2)]))
        );
        assert_eq!(early.due(), None);
        assert_eq!(early.settle(due + EARLY_DATA_HOLD), None, "handed out once");
    }

    #[test]
    fn early_data_is_dropped_when_two_participants_arrive_at_once() {
        let start = Instant::now();
        let mut early = EarlyData::default();
        keep(&mut early, 1, start);
        early.announced("user_1_a", start);
        // Kept after the first announcement: not the first one's, and not surely the
        // second one's either.
        keep(&mut early, 2, start + Duration::from_millis(10));
        assert_eq!(
            early.announced(
                "user_2_b",
                start + EARLY_DATA_SETTLE - Duration::from_millis(1),
            ),
            None,
            "the first one sent nothing under its own name"
        );
        assert_eq!(early.due(), None);
        assert_eq!(early.settle(start + EARLY_DATA_HOLD), None);

        // The next lone newcomer is served again.
        let later = start + Duration::from_secs(10);
        keep(&mut early, 3, later);
        early.announced("user_3_c", later);
        assert_eq!(
            early.settle(later + EARLY_DATA_SETTLE),
            Some(("user_3_c".to_owned(), vec![packet(3)]))
        );
    }

    /// Review Focus 2: several people joining at once must not cost anyone the answer and
    /// the advertisement the others sent under their own name.
    #[test]
    fn packets_with_a_known_sender_survive_a_second_arrival() {
        let start = Instant::now();
        let mut early = EarlyData::default();
        keep(&mut early, 1, start);
        assert_eq!(early.announced("user_1_a", start), None);
        assert_eq!(early.named("user_1_a", "topic".to_owned(), vec![2]), None);
        assert_eq!(early.named("user_1_a", "topic".to_owned(), vec![3]), None);
        // Not the first one's, and not surely the second one's either.
        keep(&mut early, 4, start + Duration::from_millis(20));

        assert_eq!(
            early.announced("user_2_b", start + Duration::from_millis(50)),
            Some(("user_1_a".to_owned(), vec![packet(2), packet(3)])),
            "only the packets without a sender are in doubt"
        );
        assert_eq!(early.due(), None);
        assert_eq!(
            early.settle(start + EARLY_DATA_HOLD),
            None,
            "handed out once"
        );
        // Nothing waits any more: both newcomers' packets pass straight through, in order.
        assert_eq!(
            early.named("user_1_a", "topic".to_owned(), vec![5]),
            Some(packet(5))
        );
        assert_eq!(
            early.named("user_2_b", "topic".to_owned(), vec![6]),
            Some(packet(6))
        );
    }

    #[test]
    fn early_data_waits_for_an_announcement_only_so_long() {
        let start = Instant::now();
        let mut early = EarlyData::default();
        keep(&mut early, 1, start);
        keep(&mut early, 2, start + Duration::from_secs(1));
        early.announced(
            "user_1_a",
            start + EARLY_DATA_HOLD + Duration::from_millis(1),
        );
        assert_eq!(
            early.settle(start + EARLY_DATA_HOLD * 2),
            Some(("user_1_a".to_owned(), vec![packet(2)])),
            "the packet older than the hold is nobody's"
        );

        keep(&mut early, 3, start);
        early.announced("user_2_b", start + EARLY_DATA_HOLD * 3);
        assert_eq!(early.due(), None);
    }

    #[test]
    fn early_data_stays_in_order_with_what_the_participant_sends_next() {
        let start = Instant::now();
        let mut early = EarlyData::default();
        // Nothing kept: packets pass straight through.
        assert_eq!(
            early.named("user_1_a", "topic".to_owned(), vec![9]),
            Some(packet(9))
        );

        keep(&mut early, 1, start);
        early.announced("user_1_a", start);
        assert_eq!(
            early.named("user_1_a", "topic".to_owned(), vec![2]),
            None,
            "queued behind the kept packet"
        );
        assert_eq!(
            early.named("user_2_b", "topic".to_owned(), vec![7]),
            Some(packet(7)),
            "someone else's packet does not wait"
        );
        assert_eq!(
            early.settle(start + EARLY_DATA_SETTLE),
            Some(("user_1_a".to_owned(), vec![packet(1), packet(2)]))
        );
        assert_eq!(
            early.named("user_1_a", "topic".to_owned(), vec![3]),
            Some(packet(3))
        );
    }

    #[test]
    fn early_data_of_a_participant_that_left_is_dropped() {
        let start = Instant::now();
        let mut early = EarlyData::default();
        keep(&mut early, 1, start);
        early.announced("user_1_a", start);
        assert_eq!(early.left("user_2_b"), None);
        assert!(
            early.due().is_some(),
            "another participant leaving changes nothing"
        );
        assert_eq!(early.left("user_1_a"), None);
        assert_eq!(early.due(), None);
        assert_eq!(early.settle(start + EARLY_DATA_HOLD), None);

        // What it sent under its own name before leaving is still its.
        let later = start + Duration::from_secs(10);
        keep(&mut early, 2, later);
        early.announced("user_3_c", later);
        assert_eq!(early.named("user_3_c", "topic".to_owned(), vec![3]), None);
        assert_eq!(
            early.left("user_3_c"),
            Some(("user_3_c".to_owned(), vec![packet(3)]))
        );
        assert_eq!(early.settle(later + EARLY_DATA_HOLD), None);
    }

    #[test]
    fn early_data_is_bounded() {
        let start = Instant::now();
        let mut early = EarlyData::default();
        for index in 0..EARLY_DATA_MAX_PACKETS + 3 {
            keep(&mut early, index as u8, start);
        }
        // Larger than everything that may be kept: not kept at all.
        early.unnamed("topic".to_owned(), vec![0; EARLY_DATA_MAX_BYTES + 1], start);
        early.announced("user_1_a", start);
        let (_, packets) = early.settle(start + EARLY_DATA_SETTLE).unwrap();
        assert_eq!(packets.len(), EARLY_DATA_MAX_PACKETS);
        assert_eq!(packets[0], packet(3), "the oldest went first");

        // By size: two packets of more than half the limit do not both fit.
        let big = EARLY_DATA_MAX_BYTES / 2 + 1;
        early.unnamed("first".to_owned(), vec![0; big], start);
        early.unnamed("second".to_owned(), vec![0; big], start);
        early.announced("user_2_b", start + Duration::from_secs(1));
        let (_, packets) = early
            .settle(start + Duration::from_secs(1) + EARLY_DATA_SETTLE)
            .unwrap();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].topic, "second");
    }

    #[tokio::test]
    async fn a_room_that_is_not_joined_refuses_politely() {
        let mut room = LiveKitRoom::new();
        room.disconnect().await;
        assert_eq!(room.bytes_received().await, None);
        assert!(room.set_mic_muted(false).await.is_err());
        assert!(room.set_subscribed("user_1_a", "TR_x", true).await.is_err());
        assert!(room.publish_data("topic", vec![1], true).await.is_err());
        room.push_mic(Frame10ms {
            samples: vec![0; FRAME_LEN],
            channels: 1,
        })
        .await;
    }

    #[tokio::test]
    async fn odd_endpoints_are_refused_before_any_network() {
        let mut room = LiveKitRoom::new();
        let token = SecretString::from("token");
        let error = room
            .connect(&url("file:///livekit"), &token, RoomOptions::default())
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("token"), "{error}");
    }

    fn track(identity: &str, sid: &str) -> (String, String) {
        (identity.to_owned(), sid.to_owned())
    }

    #[test]
    fn an_unencrypted_room_watches_nothing() {
        let mut watch = DecryptWatch::new(false);
        let now = Instant::now();
        watch.watch(track("a", "TR_1"), now);
        assert_eq!(watch.due(), None);
        assert!(watch.expired(now + E2EE_DECRYPT_GRACE).is_empty());
    }

    #[test]
    fn a_track_that_does_not_decrypt_is_reported_once() {
        let mut watch = DecryptWatch::new(true);
        let now = Instant::now();
        watch.watch(track("a", "TR_1"), now);
        watch.watch(track("a", "TR_2"), now);
        assert_eq!(watch.due(), Some(now + E2EE_DECRYPT_GRACE));
        assert!(watch.expired(now + Duration::from_secs(1)).is_empty());
        assert_eq!(watch.expired(now + E2EE_DECRYPT_GRACE), ["a"]);
        assert_eq!(watch.due(), None);
        // Unmuted again: still failing, not reported a second time.
        watch.watch(track("a", "TR_1"), now + E2EE_DECRYPT_GRACE);
        assert!(watch.expired(now + E2EE_DECRYPT_GRACE * 2).is_empty());
    }

    #[test]
    fn decrypting_muted_or_gone_tracks_are_not_reported() {
        let mut watch = DecryptWatch::new(true);
        let now = Instant::now();
        let later = now + E2EE_DECRYPT_GRACE;
        watch.watch(track("a", "TR_1"), now);
        watch.reported("a", true);
        watch.watch(track("b", "TR_2"), now);
        watch.forget(&track("b", "TR_2"));
        watch.watch(track("c", "TR_3"), now);
        watch.left("c");
        assert_eq!(watch.due(), None);
        assert!(watch.expired(later).is_empty());
        // A participant whose frames decrypt is not watched again.
        watch.watch(track("a", "TR_4"), later);
        assert_eq!(watch.due(), None);
        // One the SDK reported failing is not reported again by the watch.
        watch.reported("d", false);
        watch.watch(track("d", "TR_5"), now);
        assert!(watch.expired(later).is_empty());
    }

    #[test]
    fn e2ee_uses_the_original_s_shared_key_parameters() {
        let key = "q3Jm0vJ2rWbS9yJ8kz1X0n4dT5uQ7cE2hL6aP9fG3sY";
        let options = e2ee_options(&SecretString::from(key));
        assert_eq!(options.encryption_type, lk::e2ee::EncryptionType::Gcm);
        // The string's own bytes, not a base64 decoding of it, at key index 0.
        assert_eq!(
            options.key_provider.get_shared_key(0),
            Some(key.as_bytes().to_vec())
        );
        assert_eq!(options.key_provider.get_latest_key_index(), 0);
        assert_eq!(E2EE_RATCHET_SALT, "LKFrameEncryptionKey");
        // `Debug` never shows the key.
        assert!(!format!("{options:?}").contains(key));
    }

    #[test]
    fn apm_processes_10_ms_frames_and_refuses_other_shapes() {
        let mut apm = Apm::new(ApmConfig {
            echo_cancellation: true,
            auto_gain: true,
            high_pass_filter: true,
            noise_suppression: false,
        });
        let mut playback = vec![0_i16; FRAME_LEN * 2];
        let mut capture = vec![0_i16; FRAME_LEN];
        for _ in 0..10 {
            apm.process_render(&mut playback, 2).unwrap();
            apm.process_capture(&mut capture, 1).unwrap();
        }
        assert!(
            capture.iter().all(|&sample| sample == 0),
            "silence stays silence"
        );

        let mut short = vec![0_i16; FRAME_LEN - 1];
        assert_eq!(
            apm.process_capture(&mut short, 1),
            Err(ApmError::Shape {
                samples: FRAME_LEN - 1,
                channels: 1
            })
        );
        assert!(apm.process_render(&mut capture, 3).is_err());
        assert!(apm.process_capture(&mut [], 1).is_err());
    }

    #[test]
    fn apm_can_move_to_the_capture_thread() {
        fn assert_send<T: Send>() {}
        assert_send::<Apm>();
    }
}

#[cfg(test)]
mod screen_tests {
    use flaxative_core::voice::{CodecCap, Degradation, EncodeParams, EncoderBackend, VideoCodec};

    use super::*;

    fn params(scalability_mode: Option<&str>) -> EncodeParams {
        EncodeParams {
            width: 1920,
            height: 1080,
            fps: 30,
            max_bitrate: 4_500_000,
            degradation: Degradation::MaintainResolution,
            scalability_mode: scalability_mode.map(str::to_owned),
            backend: EncoderBackend::PreferHardware,
            encoder_gpu: None,
            motion: false,
        }
    }

    #[test]
    fn publish_options_from_params() {
        use lk::webrtc::prelude::VideoEncoderBackend as Sdk;

        let options = screen_video_options(VideoCodec::Vp9, &params(Some("L1T3")), Sdk::Software);
        assert_eq!(options.source, lk::track::TrackSource::Screenshare);
        assert_eq!(options.stream, "screen_share");
        assert!(!options.simulcast, "no simulcast, as the original");
        assert_eq!(options.video_codec, lk::options::VideoCodec::VP9);
        let encoding = options.video_encoding.expect("an explicit encoding");
        assert_eq!(encoding.max_bitrate, 4_500_000);
        assert!((encoding.max_framerate - 30.0).abs() < f64::EPSILON);
        assert_eq!(
            options.degradation_preference,
            Some(lk::webrtc::prelude::DegradationPreference::MaintainResolution)
        );
        assert_eq!(options.scalability_mode.as_deref(), Some("L1T3"));
        assert_eq!(options.video_encoder, Sdk::Software);

        // A scalability mode is for AV1 and VP9 only.
        let h264 = screen_video_options(VideoCodec::H264, &params(Some("L1T3")), Sdk::Hardware);
        assert_eq!(h264.video_codec, lk::options::VideoCodec::H264);
        assert_eq!(h264.scalability_mode, None);
        assert_eq!(h264.video_encoder, Sdk::Hardware);
        let mut motion = params(None);
        motion.degradation = Degradation::MaintainFramerate;
        let av1 = screen_video_options(VideoCodec::Av1, &motion, Sdk::Auto);
        assert_eq!(av1.video_codec, lk::options::VideoCodec::AV1);
        assert_eq!(
            av1.degradation_preference,
            Some(lk::webrtc::prelude::DegradationPreference::MaintainFramerate)
        );
        assert_eq!(av1.video_encoder, Sdk::Auto);

        // The stream audio: stereo 128 kbit/s, RED on, DTX off, in the same stream.
        let audio = screen_audio_options();
        assert_eq!(audio.source, lk::track::TrackSource::ScreenshareAudio);
        assert_eq!(audio.stream, "screen_share");
        assert!(audio.red, "RED on");
        assert!(!audio.dtx, "DTX off");
        assert_eq!(
            audio
                .audio_encoding
                .expect("an explicit encoding")
                .max_bitrate,
            u64::from(SCREEN_AUDIO_BITRATE)
        );
        assert_eq!(SCREEN_AUDIO_BITRATE, 128_000);
        assert!(audio.stereo, "stream audio is published as stereo");
    }

    /// A device share (Capture card spec §4.4): `motion` publishes from a video source that
    /// is not a screencast, under the share's own source, stream name and layers.
    #[test]
    fn motion_share_uses_a_non_screencast_source() {
        use lk::webrtc::prelude::VideoEncoderBackend as Sdk;

        let mut motion = params(Some("L1T3"));
        motion.motion = true;
        motion.degradation = Degradation::Balanced;
        assert!(!screen_source_is_screencast(&motion));

        for codec in [
            VideoCodec::Vp8,
            VideoCodec::Vp9,
            VideoCodec::Av1,
            VideoCodec::H264,
            VideoCodec::H265,
        ] {
            let options = screen_video_options(codec, &motion, Sdk::Software);
            assert_eq!(options.source, lk::track::TrackSource::Screenshare);
            assert_eq!(options.stream, "screen_share");
            assert!(
                !options.simulcast,
                "{codec:?}: no simulcast for a device share"
            );
            let layers = matches!(codec, VideoCodec::Vp9 | VideoCodec::Av1).then_some("L1T3");
            assert_eq!(options.scalability_mode.as_deref(), layers, "{codec:?}");
        }
        assert_eq!(SCREEN_TRACK_NAME, "screen_share");

        // Whether the source is a screencast cannot change on a published track: a change
        // of `motion` waits for the next publish, like the bitrate.
        let screen = params(Some("L1T3"));
        assert!(!deferred_to_next_publish(&screen, &screen));
        let mut flipped = screen.clone();
        flipped.motion = true;
        assert!(deferred_to_next_publish(&screen, &flipped));
        assert!(deferred_to_next_publish(&flipped, &screen));
        let mut faster = screen.clone();
        faster.fps = 60;
        assert!(
            !deferred_to_next_publish(&screen, &faster),
            "the rate applies at once"
        );
        // #224: bitrate, degradation and scalability change in place, not at a publish.
        let mut changed = screen.clone();
        changed.max_bitrate *= 2;
        changed.degradation = Degradation::MaintainFramerate;
        changed.scalability_mode = Some("L1T1".to_owned());
        assert!(!deferred_to_next_publish(&screen, &changed));
        assert!(sender_update_needed(&screen, &changed));
        assert!(!sender_update_needed(&screen, &faster));
        assert!(!sender_update_needed(&screen, &flipped));
        let mut backend = screen.clone();
        backend.backend = EncoderBackend::PreferSoftware;
        assert!(deferred_to_next_publish(&screen, &backend));
        assert!(!sender_update_needed(&screen, &backend));
    }

    /// #224: what the RTP sender is given for new parameters, as a publish would set them.
    #[test]
    fn screen_sender_parameters_follow_the_encoding() {
        use lk::webrtc::rtp_parameters::{RtpEncodingParameters, RtpParameters};
        let mut new = params(Some("L1T1"));
        new.max_bitrate = 2_500_000;
        new.fps = 30;
        new.degradation = Degradation::MaintainFramerate;
        let fresh = || {
            let mut parameters = RtpParameters::default();
            parameters.encodings = vec![RtpEncodingParameters {
                max_bitrate: Some(1_000_000),
                scalability_mode: Some("L1T3".to_owned()),
                ..RtpEncodingParameters::default()
            }];
            parameters
        };
        let mut parameters = fresh();
        screen_sender_parameters(&mut parameters, VideoCodec::Av1, &new);
        let encoding = &parameters.encodings[0];
        assert_eq!(encoding.max_bitrate, Some(2_500_000));
        assert_eq!(encoding.max_framerate, Some(30.0));
        assert_eq!(encoding.scalability_mode.as_deref(), Some("L1T1"));
        assert_eq!(
            parameters.degradation_preference(),
            Some(DegradationPreference::MaintainFramerate)
        );
        // H.264 has no scalability mode: what the sender has stays.
        let mut parameters = fresh();
        screen_sender_parameters(&mut parameters, VideoCodec::H264, &new);
        assert_eq!(
            parameters.encodings[0].scalability_mode.as_deref(),
            Some("L1T3")
        );
        assert_eq!(parameters.encodings[0].max_bitrate, Some(2_500_000));
    }

    /// #1561: a channel's new bitrate is every encoding's ceiling, the rest left as it is.
    #[test]
    fn mic_sender_parameters_set_the_ceiling() {
        use lk::webrtc::rtp_parameters::{RtpEncodingParameters, RtpParameters};
        let mut parameters = RtpParameters::default();
        parameters.encodings = vec![RtpEncodingParameters {
            max_bitrate: Some(64_000),
            active: true,
            ..RtpEncodingParameters::default()
        }];
        mic_sender_parameters(&mut parameters, clamp_mic_bitrate(96_000));
        assert_eq!(parameters.encodings[0].max_bitrate, Some(96_000));
        assert!(parameters.encodings[0].active);
        mic_sender_parameters(&mut parameters, clamp_mic_bitrate(1_000));
        assert_eq!(parameters.encodings[0].max_bitrate, Some(8_000));
    }

    /// A screen or window share is published exactly as before: from a screencast source,
    /// and `motion` changes nothing in the publish options themselves.
    #[test]
    fn screen_share_options_unchanged_without_motion() {
        use lk::webrtc::prelude::VideoEncoderBackend as Sdk;

        for degradation in [
            Degradation::MaintainResolution,
            Degradation::MaintainFramerate,
            Degradation::Balanced,
        ] {
            let mut screen = params(Some("L1T3"));
            screen.degradation = degradation;
            assert!(screen_source_is_screencast(&screen));
            let mut motion = screen.clone();
            motion.motion = true;
            for codec in [
                VideoCodec::Vp8,
                VideoCodec::Vp9,
                VideoCodec::Av1,
                VideoCodec::H264,
                VideoCodec::H265,
            ] {
                for backend in [Sdk::Auto, Sdk::Software, Sdk::Hardware] {
                    assert_eq!(
                        format!("{:?}", screen_video_options(codec, &screen, backend)),
                        format!("{:?}", screen_video_options(codec, &motion, backend)),
                        "{codec:?} {backend:?} {degradation:?}"
                    );
                }
            }
        }
    }

    /// `Degradation::Balanced` is the SDK's own balanced preference (`livekit` 0.10.1 has
    /// one, `room/options.rs:160`), which the SDK hands to the RTP sender as it is.
    #[test]
    fn balanced_maps_as_documented() {
        use lk::webrtc::prelude::VideoEncoderBackend as Sdk;

        let cases = [
            (
                Degradation::MaintainResolution,
                DegradationPreference::MaintainResolution,
            ),
            (
                Degradation::MaintainFramerate,
                DegradationPreference::MaintainFramerate,
            ),
            (Degradation::Balanced, DegradationPreference::Balanced),
        ];
        for (ours, sdk) in cases {
            for motion in [false, true] {
                let mut p = params(None);
                p.degradation = ours;
                p.motion = motion;
                let options = screen_video_options(VideoCodec::Vp8, &p, Sdk::Auto);
                assert_eq!(options.degradation_preference, Some(sdk), "{ours:?}");
                // What the SDK gives the sender: the explicit choice, not the screen share's
                // default (`MaintainResolution`).
                assert_eq!(
                    lk::options::get_default_degradation_preference(&options, p.height),
                    sdk,
                    "{ours:?}"
                );
            }
        }
    }

    #[test]
    fn backend_mapping_from_encoder_mode() {
        use lk::webrtc::prelude::VideoEncoderBackend as Sdk;
        use {EncoderBackend::*, VideoCodec::*};

        let software = vec![Vp8, H264, Av1, Vp9];
        // This machine with VAAPI (spikes §1.2), the same without a usable VAAPI device or
        // without libva at build time, and a build with NVENC (CUDA headers found).
        let vaapi = EncoderLists {
            software: software.clone(),
            hardware: vec![H264],
            vaapi: vec![H264],
            ..EncoderLists::default()
        };
        let none = EncoderLists {
            software: software.clone(),
            ..EncoderLists::default()
        };
        let nvenc = EncoderLists {
            software,
            hardware: vec![H264, H265, Av1],
            nvenc: vec![H264, H265, Av1],
            ..EncoderLists::default()
        };
        let cases: &[(&EncoderLists, EncoderBackend, VideoCodec, Sdk, bool)] = &[
            // Auto: the SDK puts hardware first where it has it.
            (&vaapi, Auto, H264, Sdk::Auto, true),
            (&vaapi, Auto, Vp9, Sdk::Auto, false),
            (&none, Auto, H264, Sdk::Auto, false),
            // Prefer hardware: hardware for what it encodes, software for the rest.
            (&vaapi, PreferHardware, H264, Sdk::Hardware, true),
            (&vaapi, PreferHardware, Vp9, Sdk::Software, false),
            (&vaapi, PreferHardware, Av1, Sdk::Software, false),
            (&none, PreferHardware, H264, Sdk::Software, false),
            (&nvenc, PreferHardware, Av1, Sdk::Hardware, true),
            // Prefer software: software for what it encodes, hardware for the rest.
            (&vaapi, PreferSoftware, H264, Sdk::Software, false),
            (&vaapi, PreferSoftware, Vp8, Sdk::Software, false),
            (&nvenc, PreferSoftware, Av1, Sdk::Software, false),
            (&nvenc, PreferSoftware, H265, Sdk::Hardware, true),
            // Nothing encodes it: the SDK's own choice (it publishes VP8 instead).
            (&vaapi, PreferHardware, H265, Sdk::Auto, false),
            (&vaapi, PreferSoftware, H265, Sdk::Auto, false),
        ];
        for &(lists, mode, codec, backend, hardware) in cases {
            // One layer, as an automatic AV1 share on a hardware encoder is published.
            let choice = lists.choose(mode, codec, Some("L1T1"));
            assert_eq!(
                choice,
                EncoderChoice { backend, hardware },
                "{mode:?} {codec:?} with hardware {:?}",
                lists.hardware
            );
            assert_eq!(
                lists.software_reason(mode, codec, Some("L1T1")).is_none(),
                hardware,
                "{mode:?} {codec:?}"
            );
        }

        // #1163: NVENC's AV1 encoder takes `L1T1` only. Temporal layers go to software at
        // once, under "Automatic" too (not through an encoder that refuses to start).
        for mode in [Auto, PreferHardware] {
            assert_eq!(
                nvenc.choose(mode, Av1, Some("L1T3")),
                EncoderChoice {
                    backend: Sdk::Software,
                    hardware: false
                },
                "{mode:?}"
            );
            assert_eq!(
                nvenc.software_reason(mode, Av1, Some("L1T3")),
                Some(
                    "the hardware encoder makes one layer only and the SVC mode asks for \
                     temporal layers"
                )
            );
        }
        assert!(nvenc.choose(Auto, Av1, None).hardware);
        assert!(
            nvenc.choose(Auto, H264, Some("L1T3")).hardware,
            "no layers for H.264"
        );
        assert_eq!(
            vaapi.software_reason(Auto, Av1, Some("L1T1")),
            Some(
                "no hardware encoder here encodes this codec (NVENC encodes AV1 on RTX 40 and \
                 later only, VAAPI H.264 only)"
            )
        );
        assert_eq!(
            none.software_reason(Auto, H264, None),
            Some("no hardware encoder on this machine or in this build")
        );
        assert_eq!(
            nvenc.software_reason(PreferSoftware, Av1, Some("L1T1")),
            Some("the encoder path is Prefer software")
        );

        // The publish options carry the chosen backend.
        let options = screen_video_options(VideoCodec::H264, &params(None), Sdk::Hardware);
        assert_eq!(options.video_encoder, Sdk::Hardware);
    }

    const ALL_DECODERS: [&str; 6] = [
        "video/VP8",
        "video/VP9",
        "video/H264",
        "video/AV1",
        "video/rtx",
        "video/red",
    ];

    #[test]
    fn probe_never_claims_h264_without_decoder() {
        let software = [
            VideoCodec::Vp8,
            VideoCodec::H264,
            VideoCodec::Av1,
            VideoCodec::Vp9,
        ];
        // The receiver capabilities of a build whose FFmpeg has no H.264 decoder.
        let receiver = ["video/VP8", "video/VP9", "video/AV1", "video/rtx"];
        let capabilities = capabilities_from(&software, &[], &receiver);
        assert!(!capabilities.decode.contains(&VideoCodec::H264));
        assert_eq!(
            capabilities.decode,
            [VideoCodec::Av1, VideoCodec::Vp9, VideoCodec::Vp8]
        );
        // Encoding H264 is another matter (OpenH264).
        assert!(capabilities.encode.contains(&CodecCap {
            codec: VideoCodec::H264,
            hardware: false
        }));

        // With the decoder, it is claimed; H265 never is without a decoder for it.
        let capabilities = capabilities_from(&software, &[VideoCodec::H264], &ALL_DECODERS);
        assert_eq!(
            capabilities.decode,
            [
                VideoCodec::Av1,
                VideoCodec::H264,
                VideoCodec::Vp9,
                VideoCodec::Vp8
            ]
        );
        assert_eq!(
            capabilities.encode,
            [
                CodecCap {
                    codec: VideoCodec::Av1,
                    hardware: false
                },
                CodecCap {
                    codec: VideoCodec::H264,
                    hardware: true
                },
                CodecCap {
                    codec: VideoCodec::Vp9,
                    hardware: false
                },
                CodecCap {
                    codec: VideoCodec::Vp8,
                    hardware: false
                },
            ]
        );
        // Mime types are matched without regard to case, and only whole names count.
        let odd = capabilities_from(&[], &[], &["VIDEO/vp8", "video/H264X", "audio/opus"]);
        assert_eq!(odd.decode, [VideoCodec::Vp8]);
        assert!(odd.encode.is_empty());
    }

    #[test]
    fn video_frames_cross_into_webrtc_and_back() {
        let pattern = flaxative_video::pattern::TestPattern::new(64, 36);
        let frame = pattern.frame(1234);
        let buffer = to_rtc_buffer(&frame).expect("an I420 frame converts");
        assert_eq!((buffer.width(), buffer.height()), (64, 36));
        let back = from_rtc_i420(&buffer, 99);
        assert_eq!((back.width, back.height, back.timestamp_us), (64, 36, 99));
        assert_eq!(flaxative_video::pattern::read_counter(&back), Some(1234));

        // Other formats are converted; malformed frames are refused, never a panic.
        let bgra = flaxative_video::VideoFrame::bgra(4, 2, 0, vec![255; 4 * 4 * 2]);
        assert!(to_rtc_buffer(&bgra).is_some());
        let broken = flaxative_video::VideoFrame::i420(64, 36, 0, vec![0; 10], vec![], vec![]);
        assert!(to_rtc_buffer(&broken).is_none());
    }

    /// #842: a share published in H.265 whose statistics say VP8 was not taken by the
    /// server; statistics that name the codec asked for, or none yet, say nothing.
    #[test]
    fn a_share_sent_in_another_codec_is_refused() {
        let sample = |codec: Option<VideoCodec>| EncoderSample {
            bytes_sent: 0,
            frames_encoded: 0,
            fps: 0.0,
            implementation: "libvpx".to_owned(),
            hardware: false,
            codec,
            limitation: QualityLimitationReason::None,
        };
        assert_eq!(
            refused_codec(VideoCodec::H265, &sample(Some(VideoCodec::Vp8))),
            Some(VideoCodec::Vp8)
        );
        assert_eq!(
            refused_codec(VideoCodec::H265, &sample(Some(VideoCodec::H265))),
            None
        );
        assert_eq!(refused_codec(VideoCodec::H265, &sample(None)), None);
    }

    #[test]
    fn encoder_stats_from_two_samples() {
        let before = EncoderSample {
            bytes_sent: 1_000_000,
            frames_encoded: 300,
            fps: 0.0,
            implementation: String::new(),
            hardware: false,
            codec: None,
            limitation: QualityLimitationReason::None,
        };
        let after = EncoderSample {
            bytes_sent: 1_750_000,
            frames_encoded: 360,
            fps: 0.0,
            implementation: "libvpx".to_owned(),
            hardware: false,
            codec: Some(VideoCodec::Vp9),
            limitation: QualityLimitationReason::Cpu,
        };
        assert_eq!(
            encoder_stats(
                Some(&before),
                &after,
                Duration::from_secs(2),
                VideoCodec::Vp8
            ),
            RoomEvent::EncoderStats {
                codec: VideoCodec::Vp9,
                implementation: "libvpx".to_owned(),
                hardware: false,
                fps: 30.0,
                bitrate: 3_000_000,
            }
        );
        // The SDK's own frame rate wins when it has one; the published codec stands in for
        // a missing one; the first sample has no rate yet.
        let reported = EncoderSample {
            fps: 24.0,
            codec: None,
            hardware: true,
            implementation: "VAAPI H264 Encoder".to_owned(),
            ..after.clone()
        };
        assert_eq!(
            encoder_stats(None, &reported, Duration::from_secs(2), VideoCodec::H264),
            RoomEvent::EncoderStats {
                codec: VideoCodec::H264,
                implementation: "VAAPI H264 Encoder".to_owned(),
                hardware: true,
                fps: 24.0,
                bitrate: 0,
            }
        );
        // Counters that went backwards (a new encoder) give a rate of 0, not a wrap.
        assert!(matches!(
            encoder_stats(
                Some(&after),
                &before,
                Duration::from_secs(2),
                VideoCodec::Vp8
            ),
            RoomEvent::EncoderStats { bitrate: 0, .. }
        ));
    }

    #[tokio::test]
    async fn screen_share_without_a_room_refuses_politely() {
        let mut room = LiveKitRoom::new();
        let publish = ScreenPublish {
            codec: VideoCodec::Vp8,
            params: params(None),
            with_audio: true,
        };
        assert!(room.publish_screen(publish).await.is_err());
        assert!(room.update_screen_encoding(params(None)).await.is_err());
        assert!(room.set_screen_audio_muted(true).await.is_err());
        room.unpublish_screen().await;
        room.push_video(flaxative_video::pattern::TestPattern::new(64, 36).frame(0))
            .await;
        room.push_screen_audio(Frame10ms {
            samples: vec![0; FRAME_LEN * 2],
            channels: 2,
        })
        .await;
    }

    #[test]
    fn frames_are_paced_to_the_encoding_fps() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // A 60 fps capture into a 30 fps encoding: every other frame.
        let mut pace = FramePace::new(30);
        let admitted: Vec<u64> = (0..8)
            .map(|frame| frame * 1000 / 60)
            .filter(|&ms| pace.admit(at(ms)))
            .collect();
        assert_eq!(admitted, [0, 33, 66, 100]);
        // A 30 fps capture with jitter into a 30 fps encoding: every frame.
        let mut pace = FramePace::new(30);
        assert!(
            [0, 30, 70, 95, 133]
                .into_iter()
                .all(|ms| pace.admit(at(ms)))
        );
        // A frame rate of 0 is taken as 1, not a division by zero.
        let mut pace = FramePace::new(0);
        assert!(pace.admit(at(0)));
        assert!(!pace.admit(at(500)));
        assert!(pace.admit(at(800)));
    }

    fn joined(identity: &str) -> RoomEvent {
        RoomEvent::ParticipantJoined {
            identity: identity.to_owned(),
        }
    }

    fn published(identity: &str, sid: &str) -> RoomEvent {
        RoomEvent::TrackPublished {
            identity: identity.to_owned(),
            sid: sid.to_owned(),
            source: TrackSource::Microphone,
        }
    }

    #[test]
    fn participant_joined_waits_for_active_and_keeps_order() {
        let mut arrivals = Arrivals::default();
        let now = Instant::now();
        // Already active: reported at once, nothing held.
        assert!(arrivals.connected("a", true, now));
        assert_eq!(
            arrivals.hold("a", published("a", "TR_1")),
            Some(published("a", "TR_1"))
        );

        // Not active yet: its tracks wait behind its arrival.
        assert!(!arrivals.connected("b", false, now));
        assert_eq!(arrivals.hold("b", published("b", "TR_2")), None);
        assert_eq!(arrivals.due(), Some(now + PARTICIPANT_ACTIVE_FALLBACK));
        assert_eq!(
            arrivals.active("b"),
            vec![joined("b"), published("b", "TR_2")]
        );
        assert_eq!(arrivals.due(), None);
        // Active twice (or for a participant reported already) is nothing new.
        assert!(arrivals.active("b").is_empty());
        assert!(arrivals.active("a").is_empty());
        assert_eq!(
            arrivals.hold("b", published("b", "TR_3")),
            Some(published("b", "TR_3"))
        );
    }

    #[test]
    fn a_participant_that_never_turns_active_is_reported_after_the_fallback() {
        let mut arrivals = Arrivals::default();
        let now = Instant::now();
        assert!(!arrivals.connected("c", false, now));
        assert_eq!(arrivals.hold("c", published("c", "TR_4")), None);
        assert!(arrivals.expired(now + Duration::from_secs(1)).is_empty());
        assert_eq!(
            arrivals.expired(now + PARTICIPANT_ACTIVE_FALLBACK),
            vec![joined("c"), published("c", "TR_4")]
        );
        assert!(arrivals.active("c").is_empty());
    }

    #[test]
    fn a_participant_that_leaves_before_active_was_never_there() {
        let mut arrivals = Arrivals::default();
        let now = Instant::now();
        assert!(!arrivals.connected("d", false, now));
        assert_eq!(arrivals.hold("d", published("d", "TR_5")), None);
        assert!(!arrivals.left("d"), "nothing to report for it");
        assert_eq!(arrivals.due(), None);
        assert!(arrivals.connected("e", true, now));
        assert!(arrivals.left("e"));
    }
}

#[cfg(test)]
mod camera_tests {
    use flaxative_core::voice::VideoCodec;
    use flaxative_core::voice::camera::{CameraEncode, CameraLayers};
    use lk::options::compute_video_encodings;
    use lk::webrtc::prelude::VideoEncoderBackend as Sdk;

    use super::*;

    /// An encoding's `rid`, scale-down factor, bitrate and frame rate.
    type Summary = (String, Option<f64>, Option<u64>, Option<f64>);

    fn encode(
        width: u32,
        height: u32,
        fps: u32,
        max_bitrate: u32,
        layers: CameraLayers,
    ) -> CameraEncode {
        CameraEncode {
            width,
            height,
            fps,
            max_bitrate,
            layers,
        }
    }

    fn svc() -> CameraLayers {
        CameraLayers::Svc("L3T3_KEY".to_owned())
    }

    fn encodings(codec: VideoCodec, encode: &CameraEncode) -> Vec<Summary> {
        let options = camera_video_options(codec, encode);
        compute_video_encodings(encode.width, encode.height, &options)
            .into_iter()
            .map(|encoding| {
                (
                    encoding.rid,
                    encoding.scale_resolution_down_by,
                    encoding.max_bitrate,
                    encoding.max_framerate,
                )
            })
            .collect()
    }

    fn layer(rid: &str, scale: f64, bitrate: u64, fps: f64) -> Summary {
        (rid.to_owned(), Some(scale), Some(bitrate), Some(fps))
    }

    /// Camera 3's table (*spikes §3.4*), and the JavaScript SDK's rules for the other sizes
    /// (`publishUtils.ts:150-180`, `:264-281`, `:283-310`): SVC `L3T3_KEY` for VP9 and AV1,
    /// simulcast with the 16:9 or 4:3 lower layers for VP8 and H264, each layer no faster
    /// than the source.
    #[test]
    fn camera_options_per_codec_and_layers() {
        // VP9 medium: one encoding carrying the mode, the codec's 85 %.
        let vp9 = encode(1280, 720, 30, 1_445_000, svc());
        let options = camera_video_options(VideoCodec::Vp9, &vp9);
        assert_eq!(options.source, lk::track::TrackSource::Camera);
        assert_eq!(options.stream, "", "no stream name, as the original");
        assert_eq!(options.video_codec, lk::options::VideoCodec::VP9);
        assert_eq!(options.scalability_mode.as_deref(), Some("L3T3_KEY"));
        assert_eq!(
            options.degradation_preference, None,
            "the SDK's default for a camera (maintain frame rate)"
        );
        // #1163: no hardware encoder makes spatial layers; software by name.
        assert_eq!(options.video_encoder, Sdk::Software);
        let encoding = options.video_encoding.expect("an explicit encoding");
        assert_eq!(encoding.max_bitrate, 1_445_000);
        assert!((encoding.max_framerate - 30.0).abs() < f64::EPSILON);
        assert_eq!(
            encodings(VideoCodec::Vp9, &vp9),
            [layer("q", 1.0, 1_445_000, 30.0)],
            "the SDK sends one encoding and leaves the layers to libvpx"
        );
        let av1 = encode(1280, 720, 30, 1_190_000, svc());
        let options = camera_video_options(VideoCodec::Av1, &av1);
        assert_eq!(options.video_codec, lk::options::VideoCodec::AV1);
        assert_eq!(options.scalability_mode.as_deref(), Some("L3T3_KEY"));
        assert_eq!(options.video_encoder, Sdk::Software);

        // VP8 and H264 medium: f h q, the lower two at 20 fps.
        for codec in [VideoCodec::Vp8, VideoCodec::H264] {
            let medium = encode(1280, 720, 30, 1_700_000, CameraLayers::Simulcast);
            let options = camera_video_options(codec, &medium);
            assert!(options.simulcast, "{codec:?}");
            assert_eq!(options.scalability_mode, None, "{codec:?}");
            assert_eq!(options.video_encoder, Sdk::Auto, "{codec:?}");
            assert_eq!(
                encodings(codec, &medium),
                [
                    layer("f", 1.0, 1_700_000, 30.0),
                    layer("h", 2.0, 450_000, 20.0),
                    layer("q", 4.0, 160_000, 20.0),
                ],
                "{codec:?}"
            );
        }

        // High: the same lower layers under 1080p.
        let high = encode(1920, 1080, 30, 3_000_000, CameraLayers::Simulcast);
        assert_eq!(
            encodings(VideoCodec::Vp8, &high),
            [
                layer("f", 1.0, 3_000_000, 30.0),
                layer("h", 3.0, 450_000, 20.0),
                layer("q", 6.0, 160_000, 20.0),
            ]
        );

        // Low (640×360): under 960 px, the original and the lowest layer only.
        let low = encode(640, 360, 20, 450_000, CameraLayers::Simulcast);
        assert_eq!(
            encodings(VideoCodec::Vp8, &low),
            [
                layer("h", 1.0, 450_000, 20.0),
                layer("q", 2.0, 160_000, 20.0),
            ]
        );
        // Under 480 px: one layer.
        let tiny = encode(320, 240, 20, 140_000, CameraLayers::Simulcast);
        assert_eq!(
            encodings(VideoCodec::Vp8, &tiny),
            [layer("q", 1.0, 140_000, 20.0)]
        );

        // A 4:3 camera (a capture card or an old webcam): `VideoPresets43`'s lower layers.
        let four_three = encode(960, 720, 30, 1_700_000, CameraLayers::Simulcast);
        assert_eq!(
            encodings(VideoCodec::Vp8, &four_three),
            [
                layer("f", 1.0, 1_700_000, 30.0),
                layer("h", 2.0, 330_000, 20.0),
                layer("q", 4.0, 125_000, 20.0),
            ]
        );
        // Portrait counts by its long side, as the SDKs do.
        let portrait = encode(720, 1280, 30, 1_700_000, CameraLayers::Simulcast);
        assert_eq!(encodings(VideoCodec::Vp8, &portrait).len(), 3);

        // A source slower than a layer's preset caps that layer's rate.
        let slow = encode(1280, 720, 15, 1_700_000, CameraLayers::Simulcast);
        assert_eq!(
            encodings(VideoCodec::Vp8, &slow),
            [
                layer("f", 1.0, 1_700_000, 15.0),
                layer("h", 2.0, 450_000, 15.0),
                layer("q", 4.0, 160_000, 15.0),
            ]
        );

        // One layer when asked, and a scalability mode only where the codec has one.
        let single = encode(1280, 720, 30, 1_700_000, CameraLayers::Single);
        let options = camera_video_options(VideoCodec::Vp8, &single);
        assert!(!options.simulcast);
        assert_eq!(
            encodings(VideoCodec::Vp8, &single),
            [layer("q", 1.0, 1_700_000, 30.0)]
        );
        let confused = encode(1280, 720, 30, 1_700_000, svc());
        let options = camera_video_options(VideoCodec::H264, &confused);
        assert_eq!(options.scalability_mode, None);
        assert!(!options.simulcast);
    }

    /// The camera never goes through the screen share's pre-encoded path, its self-test or
    /// its GPU order (spec §8.1): the SDK's own encoder, from a source that is not a
    /// screencast (libvpx encodes no SVC layer for a screencast, *spikes §3.4*).
    #[test]
    fn camera_never_uses_pre_encoded() {
        const { assert!(!CAMERA_IS_SCREENCAST) };
        assert_eq!(CAMERA_TRACK_NAME, "camera");
        for codec in VideoCodec::ALL {
            for layers in [CameraLayers::Single, CameraLayers::Simulcast, svc()] {
                let options =
                    camera_video_options(codec, &encode(1280, 720, 30, 1_700_000, layers));
                // An SVC camera (VP9, AV1) in software by name (#1163), the rest automatic.
                let svc = options.scalability_mode.is_some();
                let expected = if svc { Sdk::Software } else { Sdk::Auto };
                assert_eq!(options.video_encoder, expected, "{codec:?}");
                assert_ne!(options.video_encoder, Sdk::PreEncoded, "{codec:?}");
                assert_eq!(options.source, lk::track::TrackSource::Camera);
            }
        }
    }

    #[tokio::test]
    async fn camera_without_a_room_refuses_politely() {
        let mut room = LiveKitRoom::new();
        let publish = CameraPublish {
            codec: VideoCodec::Vp9,
            encode: encode(1280, 720, 30, 1_445_000, svc()),
        };
        assert!(room.publish_camera(publish).await.is_err());
        assert!(
            room.update_camera_encoding(encode(640, 360, 20, 382_500, svc()))
                .await
                .is_err()
        );
        room.unpublish_camera().await;
        room.push_camera(flaxative_video::pattern::TestPattern::camera(64, 36).frame(0))
            .await;
    }
}
