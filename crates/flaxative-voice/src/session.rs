//! The session: a task that owns one [`Room`], carries out
//! [`VoiceCommand`]s and reports [`VoiceEvent`]s (Voice spec §7).
//!
//! The rules, each covered by `tests/session.rs`:
//!
//! - **Idle** (no room asked for): every command but `Connect` is rejected, that is,
//!   dropped. `Disconnect` reports nothing.
//! - **Connecting**: `SetMicrophoneMuted` and `SetSubscribed` are queued and applied once
//!   the room is joined; `PublishData` is rejected. `Disconnect` abandons the attempt and
//!   reports `Disconnected { ClientInitiated }`; another `Connect` replaces the attempt.
//! - **Connected**: commands go to the room. `SetSubscribed` names a participant and a
//!   source; the session resolves them to the publication, and remembers the wish for a
//!   track that is published later. A second `Connect` leaves the room and joins the new
//!   one without a `Disconnected` in between, keeping the microphone state and the wished
//!   subscriptions.
//! - Every accepted `Connect` ends in exactly one of: `ConnectFailed`, `Disconnected`, or
//!   being replaced by another `Connect`. After either event the session is idle and the
//!   next room starts muted and unsubscribed.
//! - Remote audio is passed on only for tracks the session is subscribed to, and
//!   microphone frames reach the room only while it is connected and unmuted.
//!
//! Screen share (Screen share spec §6.4, §7.3, §8.1; each rule is a test in
//! `tests/session_video.rs`):
//!
//! - `PublishScreenShare` publishes through the room and reports `LocalTrackPublished` for
//!   the video track, then the audio track, once the room confirmed them, each with the
//!   command's share id; tracks the room publishes again later carry it too (#923). A failed
//!   publication is logged and reports nothing. Screen-share commands are dropped while no
//!   room is joined, and `UpdateScreenShareEncoding`, `RepublishScreenShare` and
//!   `SetScreenShareAudioMuted` while nothing is published.
//! - Commands are carried out one at a time, in order: an `UnpublishScreenShare` sent while
//!   a publication is still on its way waits for it and takes down what it produced (#921).
//! - `RepublishScreenShare` is `unpublish` then `publish` with the same parameters and the
//!   new codec (break before make); the audio mute carries over.
//! - `UnpublishScreenShare`, `Disconnect`, the room going away and a move to another room
//!   report `LocalTrackUnpublished` for each track of the share, before `Disconnected`
//!   where there is one.
//! - Video frames reach the room only while a video track is published, and only the
//!   newest: frames pushed faster than the room takes them are dropped. Stream audio reaches
//!   it only while an audio track is published and not muted; a mute holds even if the room
//!   could not be told.
//! - Remote video is passed on only for subscribed tracks, latest wins: at most two frames
//!   of a track wait for the reader (one in the channel, the newest held by the session).
//!   `VideoFrameInfo` is reported on a track's first frame after subscribing and when the
//!   size changes.
//! - `CodecCapabilities` is reported once per session, right after the first `Connected`.
//!
//! Camera (Camera spec §5.4, §8.1; each rule is a test in `tests/session_camera.rs`):
//!
//! - `PublishCamera` publishes one `camera` track through the room and reports
//!   `LocalTrackPublished` with the command's camera id once the room confirmed it; a
//!   publication the room restores after a reconnect carries it too. A failed publication
//!   is logged and reports nothing. At most one camera: a second `PublishCamera` takes the
//!   first down first. Camera commands are dropped while no room is joined, and
//!   `UpdateCameraEncoding` while no camera is published; `UnpublishCamera` is harmless.
//! - The camera and the screen share are independent: either is published, updated and
//!   unpublished around the other, whose track, options and frames stay as they were.
//! - Commands are carried out in order, so an `UnpublishCamera` sent while the publication
//!   is on its way takes down what it produced (#921 for the camera).
//! - `UnpublishCamera`, `Disconnect`, the room going away and a move to another room report
//!   `LocalTrackUnpublished` for the camera's track, before `Disconnected` where there is
//!   one; so does the server taking it down.
//! - Camera frames reach the room only while the camera's track is published, newest only,
//!   and never the screen share's track (nor the share's frames the camera's).
//! - Remote video carries its track's source, so the runtime tells a camera from a share.
//!
//! The session never logs a URL, a token, a key or a payload.

use flaxative_core::voice::LocalPublication;
use flaxative_core::voice::camera::{CameraEncode, CameraId};
use flaxative_core::voice::details::DetailsTarget;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use flaxative_core::voice::{
    DisconnectReason, EncodeParams, ShareId, TrackSource, VideoCodec, VoiceCommand, VoiceEvent,
};
use flaxative_video::VideoFrame;
use secrecy::SecretString;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, Interval, MissedTickBehavior};
use url::Url;

use crate::audio_watch::{AudioWatch, log_report};
use crate::room::{
    CameraPublish, DEFAULT_MAX_BITRATE, FRAME_LEN, Frame10ms, Room, RoomEvent, RoomOptions,
    ScreenPublish,
};

/// How often the signalling round-trip time is reported while connected (the original
/// samples it every 2000 ms).
pub const RTT_INTERVAL: Duration = Duration::from_secs(2);

/// Microphone frames waiting for the session; beyond 100 ms the newest are dropped rather
/// than sent late.
const MIC_QUEUE_FRAMES: usize = 10;

/// Remote frames waiting for the runtime (all participants together); beyond that the
/// newest are dropped. The mixer has its own, per-source catch-up rule.
const REMOTE_QUEUE_FRAMES: usize = 256;

/// Stream audio frames waiting for the session, as for the microphone.
const SCREEN_AUDIO_QUEUE_FRAMES: usize = 10;

/// Remote video frames in the channel to the runtime. With the newest frame of each track
/// that the session holds back, at most two frames of a track wait.
const REMOTE_VIDEO_QUEUE_FRAMES: usize = 1;

/// 10 ms of a remote participant's audio at 48 kHz, as it left the room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteAudio {
    /// The participant's identity (`user_<user id>_<connection id>`).
    pub identity: String,
    /// Interleaved samples.
    pub samples: Vec<i16>,
    /// Number of interleaved channels: 1 or 2.
    pub channels: u8,
    /// The track's source: the microphone, or a screen share's sound
    /// ([`TrackSource::ScreenShareAudio`]), which the runtime mixes as a stream of its own.
    pub source: TrackSource,
}

/// A frame of a remote participant's subscribed video track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteVideo {
    /// The participant's identity (`user_<user id>_<connection id>`).
    pub identity: String,
    /// The track (the runtime's `FrameBus` key `Remote { sid }`).
    pub sid: String,
    /// The track's source: a screen share or a camera ([`TrackSource::Camera`]).
    pub source: TrackSource,
    pub frame: VideoFrame,
}

/// Starts sessions; see [`VoiceSession::spawn`].
pub struct VoiceSession;

impl VoiceSession {
    /// Starts a session on `room` and returns the handle that drives it. Must be called
    /// inside a tokio runtime.
    ///
    /// Events are sent to `events` in order; the session waits for room in that channel, so
    /// its reader should not block for long. The session ends, leaving the room, when the
    /// handle is dropped or `events` is closed.
    pub fn spawn<R: Room>(room: R, events: mpsc::Sender<VoiceEvent>) -> VoiceHandle {
        let (inputs, input_receiver) = mpsc::unbounded_channel();
        let (mic, mic_receiver) = mpsc::channel(MIC_QUEUE_FRAMES);
        let (video, video_receiver) = watch::channel(None);
        let (screen_audio, screen_audio_receiver) = mpsc::channel(SCREEN_AUDIO_QUEUE_FRAMES);
        let (camera, camera_receiver) = watch::channel(None);
        let task = Task {
            room,
            events,
            inputs: input_receiver,
            mic: mic_receiver,
            video: video_receiver,
            screen_audio: screen_audio_receiver,
            camera: camera_receiver,
            audio_sink: None,
            audio_out: AudioOut::default(),
            video_out: VideoOut::default(),
            link: None,
            wanted: Wanted::default(),
            mic_bitrate: None,
            mic_stereo: None,
            capabilities_reported: false,
            closing: None,
        };
        tokio::spawn(task.run());
        VoiceHandle {
            inputs,
            mic,
            video,
            screen_audio,
            camera,
        }
    }
}

/// Drives a session started with [`VoiceSession::spawn`]. Dropping it ends the session.
///
/// None of its methods block or fail: what cannot be delivered (the session ended, a queue
/// is full) is dropped.
#[derive(Debug)]
pub struct VoiceHandle {
    inputs: mpsc::UnboundedSender<Input>,
    mic: mpsc::Sender<Frame10ms>,
    /// The newest captured frame; the session takes whichever is newest when it gets to it.
    video: watch::Sender<Option<VideoFrame>>,
    screen_audio: mpsc::Sender<Frame10ms>,
    /// The newest captured camera frame, as `video` for the share.
    camera: watch::Sender<Option<VideoFrame>>,
}

impl VoiceHandle {
    /// Hands a command of the store to the session. Commands are carried out in order.
    pub fn send(&self, command: VoiceCommand) {
        // A closed channel means the session ended; there is nobody to tell.
        let _ = self.inputs.send(Input::Command(command));
    }

    /// Feeds 10 ms of processed microphone audio: `samples` holds
    /// [`FRAME_LEN`]` * channels` interleaved samples at 48 kHz, `channels` is 1 or 2.
    /// Anything else is dropped, as are frames while the room is not connected or the
    /// microphone is muted.
    pub fn push_microphone(&self, samples: &[i16], channels: u8) {
        if !matches!(channels, 1 | 2) || samples.len() != FRAME_LEN * usize::from(channels) {
            tracing::debug!(
                samples = samples.len(),
                channels,
                "dropped a microphone frame that is not 10 ms"
            );
            return;
        }
        // Full (the session is busy connecting) or closed: late audio is worth nothing.
        let _ = self.mic.try_send(Frame10ms {
            samples: samples.to_vec(),
            channels,
        });
    }

    /// The audio of the subscribed tracks, 10 ms at a time, from now on. There is one
    /// consumer: calling this again closes the receiver returned before.
    pub fn remote_audio(&self) -> mpsc::Receiver<RemoteAudio> {
        let (sink, receiver) = mpsc::channel(REMOTE_QUEUE_FRAMES);
        // If the session ended, `sink` is dropped here and the receiver reads as closed.
        let _ = self.inputs.send(Input::AudioSink(sink));
        receiver
    }

    /// Feeds a captured frame to the screen share. Only the newest frame counts: one pushed
    /// before the session took the previous one replaces it. Dropped while no video track
    /// is published.
    pub fn push_video(&self, frame: VideoFrame) {
        self.video.send_replace(Some(frame));
    }

    /// Feeds a captured camera frame to the camera track. Only the newest frame counts: one
    /// pushed before the session took the previous one replaces it. Dropped while no camera
    /// track is published; never sent on the screen share's track.
    pub fn push_camera(&self, frame: VideoFrame) {
        self.camera.send_replace(Some(frame));
    }

    /// Feeds 10 ms of stream audio: [`FRAME_LEN`]` * 2` interleaved stereo samples at
    /// 48 kHz. Anything else is dropped, as are frames while no screen audio track is
    /// published or it is muted.
    pub fn push_screen_audio(&self, samples: &[i16]) {
        if samples.len() != FRAME_LEN * 2 {
            tracing::debug!(
                samples = samples.len(),
                "dropped a stream audio frame that is not 10 ms of stereo"
            );
            return;
        }
        let _ = self.screen_audio.try_send(Frame10ms {
            samples: samples.to_vec(),
            channels: 2,
        });
    }

    /// The frames of the subscribed video tracks from now on, latest wins: a reader that
    /// falls behind gets the newest frame of each track next, the ones between are dropped.
    /// There is one consumer: calling this again closes the receiver returned before.
    pub fn remote_video(&self) -> mpsc::Receiver<RemoteVideo> {
        let (sink, receiver) = mpsc::channel(REMOTE_VIDEO_QUEUE_FRAMES);
        let _ = self.inputs.send(Input::VideoSink(sink));
        receiver
    }

    /// Ends the session: the room is left (its peer connections closed, the server told) and
    /// the returned future resolves once that is done, or at once if the session has already
    /// ended. Commands sent after it are dropped.
    ///
    /// The runtime awaits it before it shuts down: a session that is merely dropped leaves
    /// the room on a task of its own, and a tokio runtime that ends meanwhile cancels that
    /// leave halfway, dropping the room's peer connections without closing them. libwebrtc
    /// then calls into the freed observer of a peer connection it still runs (an ICE
    /// candidate, a renegotiation) and the process crashes (SIGSEGV).
    ///
    /// While the session is still joining, it returns too, and the join in flight is dropped
    /// (as a `Disconnect` then does): the server is not told, but the peer connections it had
    /// made are closed as they go (the vendored SDK's transports close their connection when
    /// dropped, #1572).
    pub async fn close(&self) {
        let (done, left) = oneshot::channel();
        if self.inputs.send(Input::Close(done)).is_ok() {
            // An error: the session ended without reading it, so there is nothing to wait for.
            let _ = left.await;
        }
    }
}

/// What the handle sends to the task.
#[derive(Debug)]
enum Input {
    Command(VoiceCommand),
    AudioSink(mpsc::Sender<RemoteAudio>),
    VideoSink(mpsc::Sender<RemoteVideo>),
    /// [`VoiceHandle::close`]: leave, end, then answer.
    Close(oneshot::Sender<()>),
}

/// Remote video on its way to the runtime: the channel, and the newest frame of each track
/// that did not fit in it yet.
#[derive(Default)]
struct VideoOut {
    sink: Option<mpsc::Sender<RemoteVideo>>,
    waiting: HashMap<String, RemoteVideo>,
    /// The sids of `waiting`, the longest waiting first.
    order: VecDeque<String>,
}

impl VideoOut {
    fn set_sink(&mut self, sink: mpsc::Sender<RemoteVideo>) {
        self.sink = Some(sink);
        self.waiting.clear();
        self.order.clear();
    }

    /// Hands a frame on, or holds it (replacing an older one of its track) until the
    /// channel has room.
    fn offer(&mut self, frame: RemoteVideo) {
        if self.sink.is_none() {
            return;
        }
        let sid = frame.sid.clone();
        if self.waiting.insert(sid.clone(), frame).is_none() {
            self.order.push_back(sid);
        }
        self.flush();
    }

    /// Sends what waits, while the channel has room.
    fn flush(&mut self) {
        let Some(sink) = &self.sink else { return };
        while let Some(sid) = self.order.pop_front() {
            let Some(frame) = self.waiting.remove(&sid) else {
                continue;
            };
            match sink.try_send(frame) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(frame)) => {
                    self.waiting.insert(sid.clone(), frame);
                    self.order.push_front(sid);
                    return;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    self.close();
                    return;
                }
            }
        }
    }

    /// The reader is gone.
    fn close(&mut self) {
        self.sink = None;
        self.waiting.clear();
        self.order.clear();
    }

    /// Drops what waits of a track.
    fn forget(&mut self, sid: &str) {
        if self.waiting.remove(sid).is_some() {
            self.order.retain(|waiting| waiting != sid);
        }
    }

    /// Drops what waits of a participant's tracks.
    fn forget_identity(&mut self, identity: &str) {
        self.waiting.retain(|_, frame| frame.identity != identity);
        let waiting = &self.waiting;
        self.order.retain(|sid| waiting.contains_key(sid));
    }

    fn has_waiting(&self) -> bool {
        !self.order.is_empty()
    }

    /// Resolves when the channel has room (`true`) or the reader is gone (`false`).
    async fn ready(&self) -> bool {
        match &self.sink {
            Some(sink) => sink.reserve().await.is_ok(),
            None => std::future::pending().await,
        }
    }
}

/// Dropped remote frames in a row (the channel to the runtime was full) before it is
/// logged: about half a second of one participant's audio.
const AUDIO_DROPS_LOGGED: u64 = 50;

/// What became of the remote audio on its way to the runtime, for the log (#931).
#[derive(Debug, Default)]
struct AudioOut {
    /// Frames dropped in a row because the channel was full.
    dropped: u64,
    /// Subscribed audio arrived while nothing read it, and that was logged.
    unread_logged: bool,
}

impl AudioOut {
    /// The runtime reads the remote audio from a new channel from now on.
    fn new_reader(&mut self) {
        if self.unread_logged {
            tracing::info!("voice: remote audio is read again");
        }
        *self = Self::default();
    }
}

/// This client's screen share while it is published.
struct Screen {
    /// The share the store published; every report of its tracks carries it (#923).
    share: ShareId,
    params: EncodeParams,
    with_audio: bool,
    /// The video track; `None` once the room lost it.
    video: Option<String>,
    /// The audio track; `None` without audio or once the room lost it.
    audio: Option<String>,
    /// The wish: a mute holds even if the room could not be told.
    audio_muted: bool,
}

impl Screen {
    fn takes_audio(&self) -> bool {
        self.audio.is_some() && !self.audio_muted
    }
}

/// This client's camera while it is published.
struct Camera {
    /// The camera publication the store asked for; every report of its track carries it.
    id: CameraId,
    /// The track; `None` once the room lost it.
    sid: Option<String>,
}

/// What this client had published in a room that is gone.
#[derive(Default)]
struct Published {
    screen: Option<Screen>,
    camera: Option<Camera>,
}

impl Published {
    fn of(link: Link) -> Self {
        Self {
            screen: link.screen,
            camera: link.camera,
        }
    }
}

/// How long a call into the room may take before it is logged (#931). The session does
/// one thing at a time: while a call has not returned, no room event is handled, so no
/// remote audio is passed on.
const SLOW_ROOM_CALL: Duration = Duration::from_secs(5);

/// Awaits `call`, a call into the room named `what`; one that takes longer than
/// [`SLOW_ROOM_CALL`] is logged at `warn` then, and at `info` when it returns.
async fn slow<F: Future>(what: &'static str, call: F) -> F::Output {
    let started = Instant::now();
    let mut call = std::pin::pin!(call);
    tokio::select! {
        biased;
        output = &mut call => return output,
        () = tokio::time::sleep(SLOW_ROOM_CALL) => {}
    }
    tracing::warn!(
        call = what,
        "voice: the room has not answered a call for 5 s; until it does, no room event is \
         handled and no remote audio is played (#931)"
    );
    let output = call.await;
    tracing::info!(
        call = what,
        took_ms = started.elapsed().as_millis(),
        "voice: the room answered the slow call"
    );
    output
}

/// The handle or the reader of the session's events is gone: nobody to work for.
struct Closed;

/// What the store asked for, kept so that it can be applied to a room joined later.
struct Wanted {
    mic_muted: bool,
    /// The microphone's bitrate ceiling in bit/s: the channel's (#1561).
    mic_bitrate: u32,
    /// The microphone goes out in two channels (#1562).
    mic_stereo: bool,
    /// Wished subscription by participant identity and source.
    subscriptions: HashMap<(String, TrackSource), bool>,
}

impl Default for Wanted {
    /// A new room starts with the microphone muted and nothing subscribed.
    fn default() -> Self {
        Self {
            mic_muted: true,
            mic_bitrate: DEFAULT_MAX_BITRATE,
            mic_stereo: false,
            subscriptions: HashMap::new(),
        }
    }
}

/// A joined room.
struct Link {
    events: mpsc::Receiver<RoomEvent>,
    /// Source of every published track, by `(identity, sid)`.
    tracks: HashMap<(String, String), TrackSource>,
    /// `(identity, sid)` of the tracks whose audio is passed on.
    subscribed: HashSet<(String, String)>,
    /// `(identity, sid)` of the tracks their publisher muted.
    muted: HashSet<(String, String)>,
    /// Whether the subscribed audio tracks deliver (#931).
    audio: AudioWatch,
    /// The room's last round-trip time measurement.
    rtt: Option<Duration>,
    rtt_timer: Interval,
    /// This client's screen share.
    screen: Option<Screen>,
    /// This client's camera.
    camera: Option<Camera>,
    /// Size of the last frame of each subscribed video track, by `(identity, sid)`.
    video_sizes: HashMap<(String, String), (u32, u32)>,
}

impl Link {
    fn new(events: mpsc::Receiver<RoomEvent>) -> Self {
        let mut rtt_timer = tokio::time::interval_at(Instant::now() + RTT_INTERVAL, RTT_INTERVAL);
        rtt_timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            events,
            tracks: HashMap::new(),
            subscribed: HashSet::new(),
            muted: HashSet::new(),
            audio: AudioWatch::default(),
            rtt: None,
            rtt_timer,
            screen: None,
            camera: None,
            video_sizes: HashMap::new(),
        }
    }
}

/// What the task's loop woke up for.
enum Step {
    Input(Option<Input>),
    Room(Option<RoomEvent>),
    RttTick,
    Mic(Option<Frame10ms>),
    /// A new captured frame; `false` when the handle is gone.
    Video(bool),
    ScreenAudio(Option<Frame10ms>),
    /// A new captured camera frame; `false` when the handle is gone.
    Camera(bool),
    /// Room in the remote video channel; `false` when its reader is gone.
    VideoOut(bool),
}

/// How an attempt to join a room ended.
enum Attempt {
    /// The room is joined, its microphone published with this bitrate ceiling (bit/s) and
    /// in two channels or one.
    Joined(mpsc::Receiver<RoomEvent>, u32, bool),
    Failed(String),
    /// `Disconnect` arrived first.
    Cancelled,
    /// Another `Connect` arrived first.
    Replaced(Target),
    /// The handle was dropped.
    HandleDropped,
}

/// The bitrate ceiling of the room's microphone, in bit/s (#1561).
#[derive(Clone, Copy)]
struct MicBitrate {
    /// What the room was joined with: what the SDK publishes the track with again after a
    /// full reconnect.
    joined: u32,
    /// What the track's sender holds now.
    now: u32,
}

/// Where to connect.
struct Target {
    url: Url,
    token: SecretString,
    e2ee_key: Option<SecretString>,
    /// The microphone's bitrate ceiling the room is joined with, in bit/s.
    max_bitrate: u32,
    /// The microphone is joined with two channels.
    stereo: bool,
}

struct Task<R> {
    room: R,
    events: mpsc::Sender<VoiceEvent>,
    inputs: mpsc::UnboundedReceiver<Input>,
    mic: mpsc::Receiver<Frame10ms>,
    video: watch::Receiver<Option<VideoFrame>>,
    screen_audio: mpsc::Receiver<Frame10ms>,
    camera: watch::Receiver<Option<VideoFrame>>,
    audio_sink: Option<mpsc::Sender<RemoteAudio>>,
    /// What became of the remote audio on its way to the runtime (#931).
    audio_out: AudioOut,
    video_out: VideoOut,
    /// `Some` while connected.
    link: Option<Link>,
    wanted: Wanted,
    /// The bitrate ceiling the room's microphone was joined with and the one it holds now,
    /// in bit/s; `None` without a room.
    mic_bitrate: Option<MicBitrate>,
    /// Whether the room's microphone is published in two channels; `None` without a room.
    mic_stereo: Option<bool>,
    /// Whether `CodecCapabilities` went out.
    capabilities_reported: bool,
    /// [`VoiceHandle::close`]'s answer, sent once the room is left.
    closing: Option<oneshot::Sender<()>>,
}

impl<R: Room> Task<R> {
    async fn run(mut self) {
        // Ends on `Err(Closed)`: with the handle or the event reader gone, leave.
        while self.step().await.is_ok() {}
        self.link = None;
        slow("disconnect", self.room.disconnect()).await;
        if let Some(closing) = self.closing.take() {
            let _ = closing.send(());
        }
    }

    async fn step(&mut self) -> Result<(), Closed> {
        let step = match &mut self.link {
            None => tokio::select! {
                biased;
                input = self.inputs.recv() => Step::Input(input),
                () = self.events.closed() => return Err(Closed),
                frame = self.mic.recv() => Step::Mic(frame),
                changed = self.video.changed() => Step::Video(changed.is_ok()),
                frame = self.screen_audio.recv() => Step::ScreenAudio(frame),
                changed = self.camera.changed() => Step::Camera(changed.is_ok()),
            },
            Some(link) => tokio::select! {
                biased;
                input = self.inputs.recv() => Step::Input(input),
                () = self.events.closed() => return Err(Closed),
                event = link.events.recv() => Step::Room(event),
                _ = link.rtt_timer.tick() => Step::RttTick,
                frame = self.mic.recv() => Step::Mic(frame),
                changed = self.video.changed() => Step::Video(changed.is_ok()),
                frame = self.screen_audio.recv() => Step::ScreenAudio(frame),
                changed = self.camera.changed() => Step::Camera(changed.is_ok()),
                ready = self.video_out.ready(), if self.video_out.has_waiting() => {
                    Step::VideoOut(ready)
                }
            },
        };
        match step {
            Step::Input(None)
            | Step::Mic(None)
            | Step::Video(false)
            | Step::ScreenAudio(None)
            | Step::Camera(false) => Err(Closed),
            Step::Input(Some(Input::AudioSink(sink))) => {
                self.audio_out.new_reader();
                self.audio_sink = Some(sink);
                Ok(())
            }
            Step::Input(Some(Input::VideoSink(sink))) => {
                self.video_out.set_sink(sink);
                Ok(())
            }
            Step::Input(Some(Input::Close(done))) => {
                self.closing = Some(done);
                Err(Closed)
            }
            Step::Video(true) => {
                // Whatever came in while the room was busy is replaced by the newest frame.
                let frame = self.video.borrow_and_update().clone();
                let publishing = self
                    .link
                    .as_ref()
                    .and_then(|link| link.screen.as_ref())
                    .is_some_and(|screen| screen.video.is_some());
                if publishing && let Some(frame) = frame {
                    slow("push_video", self.room.push_video(frame)).await;
                }
                Ok(())
            }
            Step::Camera(true) => {
                // As for the share: the newest frame replaces what came in meanwhile.
                let frame = self.camera.borrow_and_update().clone();
                let publishing = self
                    .link
                    .as_ref()
                    .and_then(|link| link.camera.as_ref())
                    .is_some_and(|camera| camera.sid.is_some());
                if publishing && let Some(frame) = frame {
                    slow("push_camera", self.room.push_camera(frame)).await;
                }
                Ok(())
            }
            Step::ScreenAudio(Some(frame)) => {
                let publishing = self
                    .link
                    .as_ref()
                    .and_then(|link| link.screen.as_ref())
                    .is_some_and(Screen::takes_audio);
                if publishing {
                    slow("push_screen_audio", self.room.push_screen_audio(frame)).await;
                }
                Ok(())
            }
            Step::VideoOut(true) => {
                self.video_out.flush();
                Ok(())
            }
            Step::VideoOut(false) => {
                self.video_out.close();
                Ok(())
            }
            Step::Input(Some(Input::Command(command))) => self.on_command(command).await,
            // The stream ending without a reason is a room that went away.
            Step::Room(None) => {
                self.on_room_event(RoomEvent::Disconnected {
                    reason: DisconnectReason::ConnectionLost,
                })
                .await
            }
            Step::Room(Some(event)) => self.on_room_event(event).await,
            Step::RttTick => {
                let mut nothing_heard = false;
                if let Some(link) = &mut self.link {
                    for report in link.audio.check(Instant::now()) {
                        log_report(&report);
                        nothing_heard |= report.nothing_heard();
                    }
                }
                // No subscribed track delivers: the audio device that hands them their
                // audio is started again, in the call (#931). Once per stall: a stalled
                // track is reported once.
                if nothing_heard {
                    slow("restart_audio_device", self.room.restart_audio_device()).await;
                }
                match self.link.as_ref().and_then(|link| link.rtt) {
                    Some(rtt) => self.emit(VoiceEvent::Rtt(rtt)).await,
                    None => Ok(()),
                }
            }
            Step::Mic(Some(frame)) => {
                if self.link.is_some() && !self.wanted.mic_muted {
                    slow("push_mic", self.room.push_mic(frame)).await;
                }
                Ok(())
            }
        }
    }

    async fn emit(&mut self, event: VoiceEvent) -> Result<(), Closed> {
        self.events.send(event).await.map_err(|_| Closed)
    }

    /// Hands a subscribed track's frame to the runtime. What cannot be handed on is dropped
    /// (late audio is worth nothing), and logged when it goes on (#931).
    fn pass_on_audio(&mut self, frame: RemoteAudio) {
        let Some(sink) = &self.audio_sink else {
            if !std::mem::replace(&mut self.audio_out.unread_logged, true) {
                tracing::warn!(
                    "voice: remote audio arrives but nothing reads it; no remote voice is \
                     played (#931)"
                );
            }
            return;
        };
        match sink.try_send(frame) {
            Ok(()) => {
                let dropped = std::mem::take(&mut self.audio_out.dropped);
                if dropped >= AUDIO_DROPS_LOGGED {
                    tracing::info!(dropped, "voice: remote audio reaches the playback again");
                }
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.audio_out.dropped += 1;
                if self.audio_out.dropped == AUDIO_DROPS_LOGGED {
                    tracing::warn!(
                        dropped = self.audio_out.dropped,
                        "voice: remote audio is dropped: the playback does not keep up"
                    );
                }
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                tracing::warn!(
                    "voice: the remote audio playback stopped reading; no remote voice is \
                     played until it asks again (#931)"
                );
                self.audio_sink = None;
                self.audio_out.unread_logged = true;
            }
        }
    }

    /// Forgets the room and what was wanted of it; returns what it had published.
    fn go_idle(&mut self) -> Published {
        let published = self.link.take().map(Published::of).unwrap_or_default();
        self.mic_bitrate = None;
        self.mic_stereo = None;
        self.wanted = Wanted::default();
        self.video_out.waiting.clear();
        self.video_out.order.clear();
        published
    }

    /// Reports the tracks of a share and a camera that are gone: the share's first.
    async fn report_unpublished(&mut self, published: Published) -> Result<(), Closed> {
        let screen = published
            .screen
            .map(|screen| [screen.video, screen.audio])
            .into_iter()
            .flatten();
        let camera = published.camera.and_then(|camera| camera.sid);
        for sid in screen.chain(std::iter::once(camera)).flatten() {
            self.emit(VoiceEvent::LocalTrackUnpublished { sid }).await?;
        }
        Ok(())
    }

    fn screen_mut(&mut self) -> Option<&mut Screen> {
        self.link.as_mut().and_then(|link| link.screen.as_mut())
    }

    /// Publishes the screen share and reports its tracks. The caller made sure none is
    /// published.
    async fn publish_screen(
        &mut self,
        share: ShareId,
        codec: VideoCodec,
        params: EncodeParams,
        with_audio: bool,
        audio_muted: bool,
    ) -> Result<(), Closed> {
        let publish = ScreenPublish {
            codec,
            params: params.clone(),
            with_audio,
        };
        let sids = match slow("publish_screen", self.room.publish_screen(publish)).await {
            Ok(sids) => sids,
            Err(error) => {
                tracing::warn!(%error, ?codec, "the room did not publish the screen share");
                return Ok(());
            }
        };
        let Some(link) = &mut self.link else {
            return Ok(());
        };
        // What was pushed before the publication is stale.
        let _ = self.video.borrow_and_update();
        while self.screen_audio.try_recv().is_ok() {}
        let audio = sids.audio.filter(|_| with_audio);
        link.screen = Some(Screen {
            share,
            params,
            with_audio,
            video: Some(sids.video.clone()),
            audio: audio.clone(),
            audio_muted,
        });
        if audio_muted
            && audio.is_some()
            && let Err(error) = slow(
                "set_screen_audio_muted",
                self.room.set_screen_audio_muted(true),
            )
            .await
        {
            tracing::warn!(%error, "the room did not mute the screen audio");
        }
        self.emit(VoiceEvent::LocalTrackPublished {
            sid: sids.video,
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(share),
        })
        .await?;
        if let Some(sid) = audio {
            self.emit(VoiceEvent::LocalTrackPublished {
                sid,
                source: TrackSource::ScreenShareAudio,
                publication: LocalPublication::Share(share),
            })
            .await?;
        }
        Ok(())
    }

    /// Unpublishes the screen share, if any, and reports its tracks.
    async fn unpublish_screen(&mut self) -> Result<(), Closed> {
        let Some(screen) = self.link.as_mut().and_then(|link| link.screen.take()) else {
            return Ok(());
        };
        slow("unpublish_screen", self.room.unpublish_screen()).await;
        self.report_unpublished(Published {
            screen: Some(screen),
            camera: None,
        })
        .await
    }

    /// Publishes the camera and reports its track. The caller made sure none is published.
    async fn publish_camera(
        &mut self,
        id: CameraId,
        codec: VideoCodec,
        encode: CameraEncode,
    ) -> Result<(), Closed> {
        let publish = CameraPublish {
            codec,
            encode: encode.clone(),
        };
        let sid = match slow("publish_camera", self.room.publish_camera(publish)).await {
            Ok(sid) => sid,
            Err(error) => {
                tracing::warn!(%error, ?codec, "the room did not publish the camera");
                return Ok(());
            }
        };
        let Some(link) = &mut self.link else {
            return Ok(());
        };
        // What was pushed before the publication is stale.
        let _ = self.camera.borrow_and_update();
        link.camera = Some(Camera {
            id,
            sid: Some(sid.clone()),
        });
        tracing::debug!(
            ?codec,
            width = encode.width,
            height = encode.height,
            fps = encode.fps,
            "voice: camera track published"
        );
        self.emit(VoiceEvent::LocalTrackPublished {
            sid,
            source: TrackSource::Camera,
            publication: LocalPublication::Camera(id),
        })
        .await
    }

    /// Unpublishes the camera, if any, and reports its track.
    async fn unpublish_camera(&mut self) -> Result<(), Closed> {
        let Some(camera) = self.link.as_mut().and_then(|link| link.camera.take()) else {
            return Ok(());
        };
        slow("unpublish_camera", self.room.unpublish_camera()).await;
        self.report_unpublished(Published {
            screen: None,
            camera: Some(camera),
        })
        .await
    }

    async fn on_command(&mut self, command: VoiceCommand) -> Result<(), Closed> {
        match command {
            VoiceCommand::Connect {
                url,
                token,
                e2ee_key,
                max_bitrate,
                stereo,
            } => {
                self.connect(Target {
                    url,
                    token,
                    e2ee_key,
                    max_bitrate,
                    stereo,
                })
                .await
            }
            VoiceCommand::SetMicrophoneBitrate(max_bitrate) => {
                self.wanted.mic_bitrate = max_bitrate;
                self.sync_mic_bitrate().await;
                Ok(())
            }
            VoiceCommand::SetMicrophoneStereo(stereo) => {
                self.wanted.mic_stereo = stereo;
                self.sync_mic_stereo().await;
                Ok(())
            }
            VoiceCommand::Disconnect => {
                if self.link.is_none() {
                    return Ok(());
                }
                slow("disconnect", self.room.disconnect()).await;
                let published = self.go_idle();
                self.report_unpublished(published).await?;
                self.emit(VoiceEvent::Disconnected {
                    reason: DisconnectReason::ClientInitiated,
                })
                .await
            }
            VoiceCommand::SetMicrophoneMuted(muted) => {
                if self.link.is_none() {
                    tracing::debug!("rejected a microphone command: no room");
                    return Ok(());
                }
                // The wish decides what is fed to the room, so a mute holds even if the
                // room could not be told.
                self.wanted.mic_muted = muted;
                if let Err(error) = slow("set_mic_muted", self.room.set_mic_muted(muted)).await {
                    tracing::warn!(%error, muted, "the room did not change the microphone");
                }
                Ok(())
            }
            VoiceCommand::SetSubscribed {
                identity,
                source,
                subscribed,
            } => {
                let Some(link) = &self.link else {
                    tracing::debug!("rejected a subscription command: no room");
                    return Ok(());
                };
                let sids: Vec<String> = link
                    .tracks
                    .iter()
                    .filter(|((owner, _), track_source)| {
                        *owner == identity && **track_source == source
                    })
                    .map(|((_, sid), _)| sid.clone())
                    .collect();
                for sid in sids {
                    self.apply_subscription(&identity, &sid, subscribed).await;
                }
                self.wanted
                    .subscriptions
                    .insert((identity, source), subscribed);
                Ok(())
            }
            VoiceCommand::PublishData {
                topic,
                payload,
                reliable,
            } => {
                if self.link.is_none() {
                    tracing::debug!("rejected a data packet: no room");
                    return Ok(());
                }
                if let Err(error) = slow(
                    "publish_data",
                    self.room.publish_data(&topic, payload, reliable),
                )
                .await
                {
                    tracing::warn!(%error, "the room did not send a data packet");
                }
                Ok(())
            }
            VoiceCommand::PublishScreenShare {
                share,
                codec,
                params,
                with_audio,
            } => {
                let Some(link) = &self.link else {
                    tracing::debug!("rejected a screen share: no room");
                    return Ok(());
                };
                if link.screen.is_some() {
                    // At most one share: the new one replaces it.
                    self.unpublish_screen().await?;
                }
                self.publish_screen(share, codec, params, with_audio, false)
                    .await
            }
            VoiceCommand::UpdateScreenShareEncoding(params) => {
                if self.screen_mut().is_none() {
                    tracing::debug!("rejected an encoding change: no screen share");
                    return Ok(());
                }
                match slow(
                    "update_screen_encoding",
                    self.room.update_screen_encoding(params.clone()),
                )
                .await
                {
                    Ok(()) => {
                        if let Some(screen) = self.screen_mut() {
                            screen.params = params;
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "the room did not change the screen encoding");
                    }
                }
                Ok(())
            }
            VoiceCommand::RepublishScreenShare { codec } => {
                let Some(screen) = self.screen_mut() else {
                    tracing::debug!("rejected a republish: no screen share");
                    return Ok(());
                };
                let (share, params, with_audio, audio_muted) = (
                    screen.share,
                    screen.params.clone(),
                    screen.with_audio,
                    screen.audio_muted,
                );
                self.unpublish_screen().await?;
                self.publish_screen(share, codec, params, with_audio, audio_muted)
                    .await
            }
            VoiceCommand::UnpublishScreenShare => self.unpublish_screen().await,
            VoiceCommand::SetScreenShareAudioMuted(muted) => {
                let Some(screen) = self.screen_mut().filter(|screen| screen.audio.is_some()) else {
                    tracing::debug!("rejected a screen audio mute: no screen audio track");
                    return Ok(());
                };
                screen.audio_muted = muted;
                if let Err(error) = slow(
                    "set_screen_audio_muted",
                    self.room.set_screen_audio_muted(muted),
                )
                .await
                {
                    tracing::warn!(%error, muted, "the room did not change the screen audio");
                }
                Ok(())
            }
            VoiceCommand::PublishCamera { id, codec, encode } => {
                let Some(link) = &self.link else {
                    tracing::debug!("rejected a camera: no room");
                    return Ok(());
                };
                if link.camera.is_some() {
                    // At most one camera: the new one replaces it.
                    self.unpublish_camera().await?;
                }
                self.publish_camera(id, codec, encode).await
            }
            VoiceCommand::UnpublishCamera => self.unpublish_camera().await,
            VoiceCommand::UpdateCameraEncoding(encode) => {
                if self
                    .link
                    .as_ref()
                    .and_then(|link| link.camera.as_ref())
                    .is_none()
                {
                    tracing::debug!("rejected a camera encoding change: no camera");
                    return Ok(());
                }
                if let Err(error) = slow(
                    "update_camera_encoding",
                    self.room.update_camera_encoding(encode),
                )
                .await
                {
                    tracing::warn!(%error, "the room did not change the camera encoding");
                }
                Ok(())
            }
            VoiceCommand::ReadStreamStats(target) => {
                self.read_stream_stats(target);
                Ok(())
            }
        }
    }

    /// Reads the statistics of `target` beside the loop (#1166): they can take a while to
    /// come, and nothing else waits for them. The answer goes out as
    /// [`VoiceEvent::StreamStats`], `None` when the room has no such video.
    fn read_stream_stats(&mut self, target: DetailsTarget) {
        if self.link.is_none() {
            return;
        }
        let read = self.room.stats_reader(&target);
        let events = self.events.clone();
        tokio::spawn(async move {
            let stats = match read {
                Some(read) => read.await,
                None => None,
            };
            // Nobody listening any more: the session is ending.
            let _ = events.send(VoiceEvent::StreamStats { target, stats }).await;
        });
    }

    /// Tells the room, and passes audio on accordingly. An unsubscribed track is silent
    /// from here on even if the room could not be told.
    async fn apply_subscription(&mut self, identity: &str, sid: &str, subscribed: bool) {
        let result = slow(
            "set_subscribed",
            self.room.set_subscribed(identity, sid, subscribed),
        )
        .await;
        if let Err(error) = &result {
            tracing::warn!(%error, subscribed, "the room did not change a subscription");
        }
        let Some(link) = &mut self.link else { return };
        let key = (identity.to_owned(), sid.to_owned());
        if subscribed && result.is_ok() {
            if !link.subscribed.contains(&key) {
                let source = link
                    .tracks
                    .get(&key)
                    .copied()
                    .unwrap_or(TrackSource::Unknown);
                let muted = link.muted.contains(&key);
                link.audio.watch(key.clone(), source, muted, Instant::now());
            }
            link.subscribed.insert(key);
        } else {
            link.audio.forget(&key);
            link.subscribed.remove(&key);
            // Watching again starts with a first frame.
            link.video_sizes.remove(&key);
            self.video_out.forget(sid);
        }
    }

    /// Gives the room's microphone the bitrate ceiling asked for, in place, when it holds
    /// another (#1561). A ceiling the room refused is asked again at the next change.
    async fn sync_mic_bitrate(&mut self) {
        let wanted = self.wanted.mic_bitrate;
        let Some(mic) = self.mic_bitrate.filter(|mic| mic.now != wanted) else {
            return;
        };
        if self.link.is_none() {
            return;
        }
        match slow("set_mic_bitrate", self.room.set_mic_bitrate(wanted)).await {
            Ok(()) => self.mic_bitrate = Some(MicBitrate { now: wanted, ..mic }),
            Err(error) => {
                tracing::warn!(%error, wanted, "the room did not change the microphone bitrate");
            }
        }
    }

    /// Publishes the room's microphone again in the channel count asked for, when it has
    /// the other (#1562). One the room could not publish is asked again at the next change.
    async fn sync_mic_stereo(&mut self) {
        let wanted = self.wanted.mic_stereo;
        if self.link.is_none() || self.mic_stereo.is_none_or(|now| now == wanted) {
            return;
        }
        match slow("set_mic_stereo", self.room.set_mic_stereo(wanted)).await {
            Ok(()) => {
                self.mic_stereo = Some(wanted);
                // The new publication carries the bitrate it holds: what a full reconnect
                // publishes it with again.
                if let Some(mic) = &mut self.mic_bitrate {
                    mic.joined = mic.now;
                }
            }
            Err(error) => {
                tracing::warn!(%error, wanted, "the room did not republish the microphone");
            }
        }
    }

    /// Joins the room at `target`, leaving the current one first, while still listening to
    /// the handle.
    async fn connect(&mut self, mut target: Target) -> Result<(), Closed> {
        if let Some(link) = self.link.take() {
            // A swap: the store hears about the new room only, and that the share and the
            // camera are gone.
            slow("disconnect", self.room.disconnect()).await;
            self.report_unpublished(Published::of(link)).await?;
        }
        self.wanted.mic_bitrate = target.max_bitrate;
        self.wanted.mic_stereo = target.stereo;
        loop {
            match self.attempt(&target).await {
                Attempt::Joined(events, joined, stereo) => {
                    // What the microphone queued while there was no room is stale.
                    while self.mic.try_recv().is_ok() {}
                    self.link = Some(Link::new(events));
                    self.mic_bitrate = Some(MicBitrate {
                        joined,
                        now: joined,
                    });
                    self.mic_stereo = Some(stereo);
                    // A bitrate and a channel count asked for while joining.
                    self.sync_mic_bitrate().await;
                    self.sync_mic_stereo().await;
                    // The room publishes the microphone muted.
                    if !self.wanted.mic_muted
                        && let Err(error) =
                            slow("set_mic_muted", self.room.set_mic_muted(false)).await
                    {
                        tracing::warn!(%error, "the room did not unmute the microphone");
                    }
                    self.emit(VoiceEvent::Connected).await?;
                    if !self.capabilities_reported {
                        self.capabilities_reported = true;
                        self.report_capabilities().await?;
                    }
                    return Ok(());
                }
                Attempt::Failed(error) => {
                    tracing::warn!(
                        since_join_ms = crate::trace::ms(),
                        %error,
                        "voice: joining the room failed"
                    );
                    self.go_idle();
                    return self.emit(VoiceEvent::ConnectFailed { error }).await;
                }
                Attempt::Cancelled => {
                    slow("disconnect", self.room.disconnect()).await;
                    self.go_idle();
                    return self
                        .emit(VoiceEvent::Disconnected {
                            reason: DisconnectReason::ClientInitiated,
                        })
                        .await;
                }
                Attempt::Replaced(next) => {
                    slow("disconnect", self.room.disconnect()).await;
                    target = next;
                    self.wanted.mic_bitrate = target.max_bitrate;
                    self.wanted.mic_stereo = target.stereo;
                }
                Attempt::HandleDropped => return Err(Closed),
            }
        }
    }

    /// One `Room::connect`, raced against the handle.
    async fn attempt(&mut self, target: &Target) -> Attempt {
        let max_bitrate = self.wanted.mic_bitrate;
        let stereo = self.wanted.mic_stereo;
        let options = RoomOptions {
            e2ee_key: target.e2ee_key.clone(),
            max_bitrate,
            stereo,
        };
        let joining = self.room.connect(&target.url, &target.token, options);
        tokio::pin!(joining);
        loop {
            let input = tokio::select! {
                biased;
                input = self.inputs.recv() => input,
                () = self.events.closed() => return Attempt::HandleDropped,
                result = &mut joining => {
                    return match result {
                        Ok(events) => Attempt::Joined(events, max_bitrate, stereo),
                        Err(error) => Attempt::Failed(error.to_string()),
                    };
                }
            };
            match input {
                None => return Attempt::HandleDropped,
                Some(Input::AudioSink(sink)) => {
                    self.audio_out.new_reader();
                    self.audio_sink = Some(sink);
                }
                Some(Input::VideoSink(sink)) => self.video_out.set_sink(sink),
                Some(Input::Close(done)) => {
                    self.closing = Some(done);
                    return Attempt::HandleDropped;
                }
                Some(Input::Command(command)) => match command {
                    VoiceCommand::Connect {
                        url,
                        token,
                        e2ee_key,
                        max_bitrate,
                        stereo,
                    } => {
                        return Attempt::Replaced(Target {
                            url,
                            token,
                            e2ee_key,
                            max_bitrate,
                            stereo,
                        });
                    }
                    VoiceCommand::SetMicrophoneBitrate(max_bitrate) => {
                        self.wanted.mic_bitrate = max_bitrate;
                    }
                    VoiceCommand::SetMicrophoneStereo(stereo) => {
                        self.wanted.mic_stereo = stereo;
                    }
                    VoiceCommand::Disconnect => return Attempt::Cancelled,
                    VoiceCommand::SetMicrophoneMuted(muted) => self.wanted.mic_muted = muted,
                    VoiceCommand::SetSubscribed {
                        identity,
                        source,
                        subscribed,
                    } => {
                        self.wanted
                            .subscriptions
                            .insert((identity, source), subscribed);
                    }
                    VoiceCommand::PublishData { .. } => {
                        tracing::debug!("rejected a data packet: still connecting");
                    }
                    VoiceCommand::PublishScreenShare { .. }
                    | VoiceCommand::UpdateScreenShareEncoding(_)
                    | VoiceCommand::RepublishScreenShare { .. }
                    | VoiceCommand::UnpublishScreenShare
                    | VoiceCommand::SetScreenShareAudioMuted(_) => {
                        tracing::debug!("rejected a screen-share command: still connecting");
                    }
                    VoiceCommand::PublishCamera { .. }
                    | VoiceCommand::UnpublishCamera
                    | VoiceCommand::UpdateCameraEncoding(_) => {
                        tracing::debug!("rejected a camera command: still connecting");
                    }
                    // No video to read yet; the panel reads again in a second.
                    VoiceCommand::ReadStreamStats(_) => {}
                },
            }
        }
    }

    /// Asks the room what it encodes and decodes and reports it (and the GPUs, if any).
    async fn report_capabilities(&mut self) -> Result<(), Closed> {
        let capabilities = slow("codec_capabilities", self.room.codec_capabilities()).await;
        self.emit(VoiceEvent::CodecCapabilities {
            encode: capabilities.encode,
            decode: capabilities.decode,
        })
        .await?;
        if !capabilities.gpus.is_empty() {
            self.emit(VoiceEvent::EncoderGpus(capabilities.gpus))
                .await?;
        }
        Ok(())
    }

    async fn on_room_event(&mut self, event: RoomEvent) -> Result<(), Closed> {
        if self.link.is_none() {
            return Ok(());
        }
        if matches!(event, RoomEvent::CodecsChanged) {
            // For the next share (#888).
            return self.report_capabilities().await;
        }
        if matches!(event, RoomEvent::Reconnected)
            && let Some(mic) = &mut self.mic_bitrate
        {
            // A full reconnect publishes the microphone again with what it was joined with.
            mic.now = mic.joined;
            self.sync_mic_bitrate().await;
        }
        let Some(link) = &mut self.link else {
            return Ok(());
        };
        let report = match event {
            RoomEvent::Audio {
                identity,
                sid,
                samples,
            } => {
                let key = (identity, sid);
                if !link.subscribed.contains(&key) {
                    return Ok(());
                }
                if let Some(report) = link.audio.frame(&key, Instant::now()) {
                    log_report(&report);
                }
                let source = link
                    .tracks
                    .get(&key)
                    .copied()
                    .unwrap_or(TrackSource::Unknown);
                let frame = RemoteAudio {
                    source,
                    identity: key.0,
                    samples: samples.samples,
                    channels: samples.channels,
                };
                self.pass_on_audio(frame);
                return Ok(());
            }
            RoomEvent::Video {
                identity,
                sid,
                frame,
            } => {
                let key = (identity, sid);
                if !link.subscribed.contains(&key) {
                    return Ok(());
                }
                let size = (frame.width, frame.height);
                let new_size = link.video_sizes.insert(key.clone(), size) != Some(size);
                let source = link
                    .tracks
                    .get(&key)
                    .copied()
                    .unwrap_or(TrackSource::Unknown);
                let (identity, sid) = key;
                self.video_out.offer(RemoteVideo {
                    identity: identity.clone(),
                    sid: sid.clone(),
                    source,
                    frame,
                });
                if !new_size {
                    return Ok(());
                }
                VoiceEvent::VideoFrameInfo {
                    identity,
                    sid,
                    width: size.0,
                    height: size.1,
                }
            }
            RoomEvent::Rtt(rtt) => {
                link.rtt = Some(rtt);
                return Ok(());
            }
            RoomEvent::Disconnected { reason } => {
                // Nothing is left to leave, but the room may have things to release.
                slow("disconnect", self.room.disconnect()).await;
                let published = self.go_idle();
                self.report_unpublished(published).await?;
                VoiceEvent::Disconnected { reason }
            }
            RoomEvent::LocalTrackPublished {
                sid,
                source: TrackSource::Camera,
            } => {
                let Some(camera) = &mut link.camera else {
                    tracing::debug!(%sid, "voice: ignored a publication of no camera");
                    return Ok(());
                };
                camera.sid = Some(sid.clone());
                VoiceEvent::LocalTrackPublished {
                    sid,
                    source: TrackSource::Camera,
                    publication: LocalPublication::Camera(camera.id),
                }
            }
            RoomEvent::LocalTrackPublished { sid, source } => {
                let Some(screen) = &mut link.screen else {
                    tracing::debug!(%sid, "voice: ignored a publication of no screen share");
                    return Ok(());
                };
                match source {
                    TrackSource::ScreenShare => screen.video = Some(sid.clone()),
                    TrackSource::ScreenShareAudio if screen.with_audio => {
                        screen.audio = Some(sid.clone());
                    }
                    _ => {}
                }
                VoiceEvent::LocalTrackPublished {
                    sid,
                    source,
                    publication: LocalPublication::Share(screen.share),
                }
            }
            RoomEvent::LocalTrackUnpublished { sid } => {
                if let Some(screen) = &mut link.screen {
                    if screen.video.as_deref() == Some(sid.as_str()) {
                        screen.video = None;
                    }
                    if screen.audio.as_deref() == Some(sid.as_str()) {
                        screen.audio = None;
                    }
                }
                if let Some(camera) = &mut link.camera
                    && camera.sid.as_deref() == Some(sid.as_str())
                {
                    camera.sid = None;
                }
                VoiceEvent::LocalTrackUnpublished { sid }
            }
            RoomEvent::EncoderStats {
                codec,
                implementation,
                hardware,
                fps,
                bitrate,
            } => VoiceEvent::EncoderStats {
                codec,
                implementation,
                hardware,
                fps,
                bitrate,
            },
            RoomEvent::ScreenCodecRefused { asked, sent } => {
                VoiceEvent::ScreenShareCodecRefused { asked, sent }
            }
            RoomEvent::EncoderFallback {
                codec,
                from,
                reason,
                to,
            } => VoiceEvent::HardwareEncoderFallback {
                codec,
                from,
                reason,
                to,
            },
            RoomEvent::CodecsChanged => return Ok(()),
            RoomEvent::TrackPublished {
                identity,
                sid,
                source,
            } => {
                link.tracks.insert((identity.clone(), sid.clone()), source);
                let wanted = self
                    .wanted
                    .subscriptions
                    .get(&(identity.clone(), source))
                    .copied()
                    .unwrap_or(false);
                if wanted {
                    self.apply_subscription(&identity, &sid, true).await;
                }
                VoiceEvent::TrackPublished {
                    identity,
                    sid,
                    source,
                }
            }
            RoomEvent::TrackUnpublished { identity, sid } => {
                let key = (identity, sid);
                link.tracks.remove(&key);
                link.subscribed.remove(&key);
                link.muted.remove(&key);
                link.audio.forget(&key);
                link.video_sizes.remove(&key);
                self.video_out.forget(&key.1);
                VoiceEvent::TrackUnpublished {
                    identity: key.0,
                    sid: key.1,
                }
            }
            RoomEvent::ParticipantLeft { identity } => {
                link.tracks.retain(|(owner, _), _| *owner != identity);
                link.subscribed.retain(|(owner, _)| *owner != identity);
                link.muted.retain(|(owner, _)| *owner != identity);
                link.audio.forget_identity(&identity);
                link.video_sizes.retain(|(owner, _), _| *owner != identity);
                self.video_out.forget_identity(&identity);
                self.wanted
                    .subscriptions
                    .retain(|(owner, _), _| *owner != identity);
                VoiceEvent::ParticipantLeft { identity }
            }
            RoomEvent::Reconnecting => {
                link.audio.pause(true, Instant::now());
                VoiceEvent::Reconnecting
            }
            RoomEvent::Reconnected => {
                link.audio.pause(false, Instant::now());
                VoiceEvent::Reconnected
            }
            RoomEvent::ParticipantJoined { identity } => VoiceEvent::ParticipantJoined { identity },
            RoomEvent::TrackMuted {
                identity,
                sid,
                muted,
            } => {
                let key = (identity, sid);
                if muted {
                    link.muted.insert(key.clone());
                } else {
                    link.muted.remove(&key);
                }
                link.audio.muted(&key, muted, Instant::now());
                let (identity, sid) = key;
                VoiceEvent::TrackMuted {
                    identity,
                    sid,
                    muted,
                }
            }
            RoomEvent::ActiveSpeakers(identities) => VoiceEvent::ActiveSpeakers(identities),
            RoomEvent::Data {
                identity,
                topic,
                payload,
            } => VoiceEvent::Data {
                identity,
                topic,
                payload,
            },
            RoomEvent::E2eeState { identity, ok } => VoiceEvent::E2eeState { identity, ok },
        };
        log_room_event(&report);
        self.emit(report).await
    }
}

/// The log line of what the room reported: `info` for the connection's life, `debug` for
/// who and what is in it. No payload, no key.
fn log_room_event(event: &VoiceEvent) {
    let since_join_ms = crate::trace::ms();
    match event {
        VoiceEvent::Disconnected { reason } => {
            tracing::info!(since_join_ms, %reason, "voice: room disconnected");
        }
        VoiceEvent::Reconnecting => tracing::info!(since_join_ms, "voice: room reconnecting"),
        VoiceEvent::Reconnected => tracing::info!(since_join_ms, "voice: room reconnected"),
        VoiceEvent::ParticipantJoined { identity } => {
            tracing::debug!(since_join_ms, %identity, "voice: participant in the room");
        }
        VoiceEvent::ParticipantLeft { identity } => {
            tracing::debug!(since_join_ms, %identity, "voice: participant left the room");
        }
        VoiceEvent::TrackPublished {
            identity,
            sid,
            source,
        } => tracing::debug!(since_join_ms, %identity, %sid, ?source, "voice: track published"),
        VoiceEvent::TrackUnpublished { identity, sid } => {
            tracing::debug!(since_join_ms, %identity, %sid, "voice: track unpublished");
        }
        VoiceEvent::E2eeState { identity, ok } => {
            tracing::info!(since_join_ms, %identity, ok, "voice: end-to-end decryption");
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room call that takes long is logged, never cut short: the session still gets its
    /// answer.
    #[tokio::test(start_paused = true)]
    async fn a_slow_room_call_is_waited_for_not_cancelled() {
        let started = Instant::now();
        let answer = slow("test", async {
            tokio::time::sleep(SLOW_ROOM_CALL * 3).await;
            7
        })
        .await;
        assert_eq!(answer, 7);
        assert_eq!(started.elapsed(), SLOW_ROOM_CALL * 3);
        assert_eq!(slow("test", async { 8 }).await, 8);
    }
}
