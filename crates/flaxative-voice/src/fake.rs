//! A scripted room without a network (feature `fake`): [`FakeRoom`] is handed to
//! [`VoiceSession::spawn`](crate::VoiceSession::spawn), [`FakeRoomControl`] stays with the
//! test or the devserver runtime, plays the other participants and shows what the session
//! did to the room.

use std::collections::{BTreeSet, HashMap};
use std::f32::consts::TAU;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use flaxative_core::voice::camera::CameraEncode;
use flaxative_core::voice::details::{DetailsTarget, TrackStats};
use flaxative_core::voice::{CodecCap, DisconnectReason, EncodeParams, TrackSource, VideoCodec};
use flaxative_video::VideoFrame;
use flaxative_video::pattern::TestPattern;
use secrecy::SecretString;
use tokio::sync::mpsc;
use url::Url;

use crate::room::{
    CameraPublish, CodecCapabilities, FRAME_LEN, Frame10ms, Room, RoomError, RoomEvent,
    RoomOptions, SAMPLE_RATE, ScreenPublish, ScreenSids, StatsRead,
};

/// Events a connection of the fake can hold before the session reads them; beyond that they
/// are dropped (about 40 s of one participant's audio).
const EVENT_CAPACITY: usize = 4096;

/// Peak amplitude of [`FakeRoomControl::play_tone`], a quarter of full scale.
const TONE_AMPLITUDE: f32 = 8192.0;

/// Something the session asked the fake room to do, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FakeCall {
    Connect {
        url: Url,
        /// Whether an end-to-end encryption key came with it.
        e2ee: bool,
        max_bitrate: u32,
        /// The microphone is joined in two channels (#1562).
        stereo: bool,
    },
    Disconnect,
    SetMicMuted(bool),
    /// The microphone's bitrate ceiling changed in place, in bit/s (#1561).
    SetMicBitrate(u32),
    /// The microphone was published again in two channels or one (#1562).
    SetMicStereo(bool),
    SetSubscribed {
        identity: String,
        sid: String,
        subscribed: bool,
    },
    PublishData {
        topic: String,
        payload: Vec<u8>,
        reliable: bool,
    },
    PublishScreen {
        codec: VideoCodec,
        params: EncodeParams,
        with_audio: bool,
    },
    UpdateScreenEncoding(EncodeParams),
    UnpublishScreen,
    SetScreenAudioMuted(bool),
    PublishCamera {
        codec: VideoCodec,
        encode: CameraEncode,
    },
    UnpublishCamera,
    UpdateCameraEncoding(CameraEncode),
    /// The session asked for the audio device to be started again: no subscribed track
    /// delivered (#931).
    RestartAudioDevice,
}

/// This client's camera as the fake room holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeCamera {
    pub sid: String,
    pub codec: VideoCodec,
    pub encode: CameraEncode,
}

/// This client's screen share as the fake room holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeScreen {
    pub video_sid: String,
    /// `None` for a share without audio.
    pub audio_sid: Option<String>,
    pub codec: VideoCodec,
    pub params: EncodeParams,
    pub audio_muted: bool,
    /// Published as a `motion` share, from a video source that is not a screencast (a
    /// capture device, Capture card spec §4.4). Fixed at the publish, as in the real room:
    /// an [`update_screen_encoding`](Room::update_screen_encoding) changing `params.motion`
    /// applies from the next publish only.
    pub motion: bool,
}

#[derive(Clone, Debug)]
struct FakeTrack {
    sid: String,
    source: TrackSource,
}

#[derive(Clone, Debug)]
struct FakeParticipant {
    identity: String,
    tracks: Vec<FakeTrack>,
}

struct Shared {
    /// The scripted participants; they outlive connections.
    participants: Vec<FakeParticipant>,
    /// The event stream of the connection that is up.
    events: Option<mpsc::Sender<RoomEvent>>,
    fail_next_connect: Option<String>,
    connect_delay: Option<Duration>,
    disconnect_delay: Option<Duration>,
    calls: Vec<FakeCall>,
    /// The token of the last connect.
    token: Option<SecretString>,
    /// `None` while no microphone track is published.
    mic_muted: Option<bool>,
    /// The published microphone's bitrate ceiling in bit/s; `None` while none is published.
    mic_bitrate: Option<u32>,
    /// The ceiling the room was joined with, which a full reconnect publishes again.
    joined_mic_bitrate: Option<u32>,
    /// Whether the published microphone has two channels; `None` while none is published.
    mic_stereo: Option<bool>,
    mic_frames: Vec<Frame10ms>,
    /// `(identity, sid)` of the tracks the session subscribed to.
    subscribed: BTreeSet<(String, String)>,
    codec_capabilities: CodecCapabilities,
    fail_next_publish_screen: Option<String>,
    /// While `Some`, a screen publication waits for [`FakeRoomControl::release_screen_publish`]
    /// (a publication still on its way to the server).
    publish_hold: Option<Arc<tokio::sync::Semaphore>>,
    /// This client's screen share, while published.
    screen: Option<FakeScreen>,
    /// Numbers the sids of this client's screen tracks.
    screen_publications: u32,
    /// Every frame the session fed the video track, published or not.
    video_frames: Vec<VideoFrame>,
    /// Every frame the session fed the screen audio track, published or not.
    screen_audio_frames: Vec<Frame10ms>,
    fail_next_publish_camera: Option<String>,
    /// While `Some`, a camera publication waits for
    /// [`FakeRoomControl::release_camera_publish`].
    camera_hold: Option<Arc<tokio::sync::Semaphore>>,
    /// This client's camera, while published.
    camera: Option<FakeCamera>,
    /// Numbers the sids of this client's camera tracks.
    camera_publications: u32,
    /// Every frame the session fed the camera track.
    camera_frames: Vec<VideoFrame>,
    /// What a reading of each video's statistics answers (#1166).
    stream_stats: HashMap<DetailsTarget, TrackStats>,
    /// The videos whose statistics the session read, in order.
    stats_reads: Vec<DetailsTarget>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            participants: Vec::new(),
            events: None,
            fail_next_connect: None,
            connect_delay: None,
            disconnect_delay: None,
            calls: Vec::new(),
            token: None,
            mic_muted: None,
            mic_bitrate: None,
            joined_mic_bitrate: None,
            mic_stereo: None,
            mic_frames: Vec::new(),
            subscribed: BTreeSet::new(),
            codec_capabilities: default_codec_capabilities(),
            fail_next_publish_screen: None,
            publish_hold: None,
            screen: None,
            screen_publications: 0,
            video_frames: Vec::new(),
            screen_audio_frames: Vec::new(),
            fail_next_publish_camera: None,
            camera_hold: None,
            camera: None,
            camera_publications: 0,
            camera_frames: Vec::new(),
            stream_stats: HashMap::new(),
            stats_reads: Vec::new(),
        }
    }
}

/// What the fake can do until told otherwise: the software codecs of a desktop build
/// (VP8, VP9 and AV1 both ways; no H264 decoder, as the SDK's desktop prebuilts).
fn default_codec_capabilities() -> CodecCapabilities {
    let software = |codec| CodecCap {
        codec,
        hardware: false,
    };
    CodecCapabilities {
        encode: vec![
            software(VideoCodec::Av1),
            software(VideoCodec::Vp9),
            software(VideoCodec::Vp8),
        ],
        decode: vec![VideoCodec::Av1, VideoCodec::Vp9, VideoCodec::Vp8],
        gpus: Vec::new(),
    }
}

impl Shared {
    fn emit(&self, event: RoomEvent) {
        if let Some(events) = &self.events {
            // A full or closed stream loses the event, as a room nobody listens to would.
            let _ = events.try_send(event);
        }
    }

    fn hang_up(&mut self) {
        self.events = None;
        self.mic_muted = None;
        self.mic_bitrate = None;
        self.mic_stereo = None;
        self.subscribed.clear();
        self.screen = None;
        self.camera = None;
    }

    /// A new sid for this client's camera track.
    fn next_camera_sid(&mut self) -> String {
        self.camera_publications += 1;
        format!("TR_camera_{}", self.camera_publications)
    }

    /// The source of a scripted participant's track.
    fn source_of(&self, identity: &str, sid: &str) -> Option<TrackSource> {
        self.participants
            .iter()
            .find(|participant| participant.identity == identity)?
            .tracks
            .iter()
            .find(|track| track.sid == sid)
            .map(|track| track.source)
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // The state is plain data: a panic elsewhere while holding the lock leaves it usable.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The room half of the fake: give it to [`VoiceSession::spawn`](crate::VoiceSession::spawn).
pub struct FakeRoom {
    shared: Arc<Mutex<Shared>>,
}

/// The script half of the fake: plays the server and the other participants, and records
/// what the session did. Cheap to clone.
#[derive(Clone)]
pub struct FakeRoomControl {
    shared: Arc<Mutex<Shared>>,
}

impl FakeRoom {
    /// A room that accepts every connect, with nobody in it.
    #[must_use]
    pub fn new() -> (Self, FakeRoomControl) {
        let shared = Arc::new(Mutex::new(Shared::default()));
        (
            Self {
                shared: Arc::clone(&shared),
            },
            FakeRoomControl { shared },
        )
    }
}

impl Room for FakeRoom {
    async fn connect(
        &mut self,
        url: &Url,
        token: &SecretString,
        options: RoomOptions,
    ) -> Result<mpsc::Receiver<RoomEvent>, RoomError> {
        let delay = {
            let mut shared = lock(&self.shared);
            shared.calls.push(FakeCall::Connect {
                url: url.clone(),
                e2ee: options.e2ee_key.is_some(),
                max_bitrate: options.max_bitrate,
                stereo: options.stereo,
            });
            shared.token = Some(token.clone());
            shared.connect_delay
        };
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        let mut shared = lock(&self.shared);
        if let Some(error) = shared.fail_next_connect.take() {
            return Err(RoomError(error));
        }
        let (sender, receiver) = mpsc::channel(EVENT_CAPACITY);
        shared.events = Some(sender);
        shared.mic_muted = Some(true);
        shared.mic_bitrate = Some(options.max_bitrate);
        shared.joined_mic_bitrate = Some(options.max_bitrate);
        shared.mic_stereo = Some(options.stereo);
        shared.subscribed.clear();
        for participant in &shared.participants {
            shared.emit(RoomEvent::ParticipantJoined {
                identity: participant.identity.clone(),
            });
            for track in &participant.tracks {
                shared.emit(RoomEvent::TrackPublished {
                    identity: participant.identity.clone(),
                    sid: track.sid.clone(),
                    source: track.source,
                });
            }
        }
        Ok(receiver)
    }

    async fn disconnect(&mut self) {
        let delay = lock(&self.shared).disconnect_delay;
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        let mut shared = lock(&self.shared);
        shared.calls.push(FakeCall::Disconnect);
        shared.hang_up();
    }

    async fn set_mic_muted(&mut self, muted: bool) -> Result<(), RoomError> {
        let mut shared = lock(&self.shared);
        shared.calls.push(FakeCall::SetMicMuted(muted));
        if shared.mic_muted.is_none() {
            return Err(RoomError::new("no microphone track is published"));
        }
        shared.mic_muted = Some(muted);
        Ok(())
    }

    async fn set_mic_bitrate(&mut self, max_bitrate: u32) -> Result<(), RoomError> {
        let mut shared = lock(&self.shared);
        shared.calls.push(FakeCall::SetMicBitrate(max_bitrate));
        if shared.mic_bitrate.is_none() {
            return Err(RoomError::new("no microphone track is published"));
        }
        shared.mic_bitrate = Some(max_bitrate);
        Ok(())
    }

    async fn set_mic_stereo(&mut self, stereo: bool) -> Result<(), RoomError> {
        let mut shared = lock(&self.shared);
        shared.calls.push(FakeCall::SetMicStereo(stereo));
        if shared.mic_stereo.is_none() {
            return Err(RoomError::new("no microphone track is published"));
        }
        shared.mic_stereo = Some(stereo);
        // A new publication carries the bitrate the old one held.
        shared.joined_mic_bitrate = shared.mic_bitrate;
        Ok(())
    }

    async fn set_subscribed(
        &mut self,
        identity: &str,
        sid: &str,
        subscribed: bool,
    ) -> Result<(), RoomError> {
        let mut shared = lock(&self.shared);
        shared.calls.push(FakeCall::SetSubscribed {
            identity: identity.to_owned(),
            sid: sid.to_owned(),
            subscribed,
        });
        let published = shared.participants.iter().any(|participant| {
            participant.identity == identity
                && participant.tracks.iter().any(|track| track.sid == sid)
        });
        if !published {
            return Err(RoomError::new("no such track"));
        }
        let key = (identity.to_owned(), sid.to_owned());
        if subscribed {
            shared.subscribed.insert(key);
        } else {
            shared.subscribed.remove(&key);
        }
        Ok(())
    }

    async fn publish_data(
        &mut self,
        topic: &str,
        payload: Vec<u8>,
        reliable: bool,
    ) -> Result<(), RoomError> {
        lock(&self.shared).calls.push(FakeCall::PublishData {
            topic: topic.to_owned(),
            payload,
            reliable,
        });
        Ok(())
    }

    async fn restart_audio_device(&mut self) {
        lock(&self.shared).calls.push(FakeCall::RestartAudioDevice);
    }

    async fn push_mic(&mut self, frame: Frame10ms) {
        let mut shared = lock(&self.shared);
        // A muted track sends nothing, whatever it is fed.
        if shared.mic_muted == Some(false) {
            shared.mic_frames.push(frame);
        }
    }

    async fn codec_capabilities(&mut self) -> CodecCapabilities {
        lock(&self.shared).codec_capabilities.clone()
    }

    async fn publish_screen(&mut self, publish: ScreenPublish) -> Result<ScreenSids, RoomError> {
        let hold = {
            let mut shared = lock(&self.shared);
            shared.calls.push(FakeCall::PublishScreen {
                codec: publish.codec,
                params: publish.params.clone(),
                with_audio: publish.with_audio,
            });
            shared.publish_hold.clone()
        };
        if let Some(hold) = hold {
            // Released by closing it, or one at a time by a permit, which this publication
            // uses up.
            if let Ok(permit) = hold.acquire().await {
                permit.forget();
            }
        }
        let mut shared = lock(&self.shared);
        if let Some(error) = shared.fail_next_publish_screen.take() {
            return Err(RoomError(error));
        }
        if shared.events.is_none() {
            return Err(RoomError::new("not connected"));
        }
        if shared.screen.is_some() {
            return Err(RoomError::new("a screen share is already published"));
        }
        shared.screen_publications += 1;
        let n = shared.screen_publications;
        let sids = ScreenSids {
            video: format!("TR_screen_{n}"),
            audio: publish.with_audio.then(|| format!("TR_screen_audio_{n}")),
        };
        shared.screen = Some(FakeScreen {
            video_sid: sids.video.clone(),
            audio_sid: sids.audio.clone(),
            codec: publish.codec,
            motion: publish.params.motion,
            params: publish.params,
            audio_muted: false,
        });
        Ok(sids)
    }

    async fn update_screen_encoding(&mut self, params: EncodeParams) -> Result<(), RoomError> {
        let mut shared = lock(&self.shared);
        shared
            .calls
            .push(FakeCall::UpdateScreenEncoding(params.clone()));
        let Some(screen) = &mut shared.screen else {
            return Err(RoomError::new("no screen share is published"));
        };
        screen.params = params;
        Ok(())
    }

    async fn unpublish_screen(&mut self) {
        let mut shared = lock(&self.shared);
        shared.calls.push(FakeCall::UnpublishScreen);
        shared.screen = None;
    }

    async fn set_screen_audio_muted(&mut self, muted: bool) -> Result<(), RoomError> {
        let mut shared = lock(&self.shared);
        shared.calls.push(FakeCall::SetScreenAudioMuted(muted));
        match &mut shared.screen {
            Some(screen) if screen.audio_sid.is_some() => {
                screen.audio_muted = muted;
                Ok(())
            }
            _ => Err(RoomError::new("no screen audio track is published")),
        }
    }

    async fn push_video(&mut self, frame: VideoFrame) {
        lock(&self.shared).video_frames.push(frame);
    }

    async fn push_screen_audio(&mut self, frame: Frame10ms) {
        lock(&self.shared).screen_audio_frames.push(frame);
    }

    async fn publish_camera(&mut self, publish: CameraPublish) -> Result<String, RoomError> {
        let hold = {
            let mut shared = lock(&self.shared);
            shared.calls.push(FakeCall::PublishCamera {
                codec: publish.codec,
                encode: publish.encode.clone(),
            });
            shared.camera_hold.clone()
        };
        if let Some(hold) = hold
            && let Ok(permit) = hold.acquire().await
        {
            permit.forget();
        }
        let mut shared = lock(&self.shared);
        if let Some(error) = shared.fail_next_publish_camera.take() {
            return Err(RoomError(error));
        }
        if shared.events.is_none() {
            return Err(RoomError::new("not connected"));
        }
        if shared.camera.is_some() {
            return Err(RoomError::new("a camera is already published"));
        }
        let sid = shared.next_camera_sid();
        shared.camera = Some(FakeCamera {
            sid: sid.clone(),
            codec: publish.codec,
            encode: publish.encode,
        });
        Ok(sid)
    }

    async fn update_camera_encoding(&mut self, encode: CameraEncode) -> Result<(), RoomError> {
        let mut shared = lock(&self.shared);
        shared
            .calls
            .push(FakeCall::UpdateCameraEncoding(encode.clone()));
        let Some(camera) = &mut shared.camera else {
            return Err(RoomError::new("no camera is published"));
        };
        camera.encode = encode;
        Ok(())
    }

    async fn unpublish_camera(&mut self) {
        let mut shared = lock(&self.shared);
        shared.calls.push(FakeCall::UnpublishCamera);
        shared.camera = None;
    }

    async fn push_camera(&mut self, frame: VideoFrame) {
        lock(&self.shared).camera_frames.push(frame);
    }

    /// What [`FakeRoomControl::set_stream_stats`] scripted for `target`, else statistics made
    /// up from how many times it was read (one second apart, a steady 2.5 Mbit/s), so that
    /// the devserver's panel has something to show; `None` when the room has no such video.
    fn stats_reader(&mut self, target: &DetailsTarget) -> Option<StatsRead> {
        let mut shared = lock(&self.shared);
        shared.stats_reads.push(target.clone());
        let exists = match target {
            DetailsTarget::OwnScreenShare => shared.screen.is_some(),
            DetailsTarget::OwnCamera => shared.camera.is_some(),
            DetailsTarget::Remote { sid } => shared
                .participants
                .iter()
                .any(|participant| participant.tracks.iter().any(|track| track.sid == *sid)),
        };
        if !exists {
            return None;
        }
        let reads = shared
            .stats_reads
            .iter()
            .filter(|read| *read == target)
            .count();
        let stats = shared
            .stream_stats
            .get(target)
            .cloned()
            .unwrap_or_else(|| made_up_stats(target, reads));
        Some(Box::pin(async move { Some(stats) }))
    }
}

/// The statistics of the `reads`-th reading of a video nobody scripted.
fn made_up_stats(target: &DetailsTarget, reads: usize) -> TrackStats {
    use flaxative_core::voice::details::{QualityLimit, ReceivedStats, SentLayer, SentStats};
    let n = u64::try_from(reads).unwrap_or(u64::MAX);
    let timestamp_us = i64::try_from(n.saturating_mul(1_000_000)).unwrap_or(i64::MAX);
    // 2.5 Mbit/s.
    let bytes = n.saturating_mul(312_500);
    match target {
        DetailsTarget::Remote { .. } => TrackStats::Received(ReceivedStats {
            timestamp_us,
            codec: Some(VideoCodec::Vp9),
            width: 1280,
            height: 720,
            fps: 30.0,
            frames_received: n.saturating_mul(30),
            frames_decoded: u32::try_from(n.saturating_mul(30)).unwrap_or(u32::MAX),
            bytes_received: bytes,
            packets_received: n.saturating_mul(250),
            jitter: 0.003,
            decoder: "libvpx".to_owned(),
            ..ReceivedStats::default()
        }),
        DetailsTarget::OwnScreenShare | DetailsTarget::OwnCamera => TrackStats::Sent(SentStats {
            timestamp_us,
            codec: None,
            layers: vec![SentLayer {
                width: 1280,
                height: 720,
                fps: 30.0,
                bytes_sent: bytes,
                frames_encoded: u32::try_from(n.saturating_mul(30)).unwrap_or(u32::MAX),
                active: true,
                encoder: "libvpx".to_owned(),
                limitation: QualityLimit::None,
                ..SentLayer::default()
            }],
            round_trip: Some(0.02),
            fraction_lost: Some(0.0),
            ..SentStats::default()
        }),
    }
}

impl FakeRoomControl {
    // ----- the script: what the server and the other participants do -----

    /// Screen publications from now on stay on their way (the session waits in
    /// [`Room::publish_screen`]) until [`release_screen_publish`](Self::release_screen_publish).
    /// The publication's [`FakeCall::PublishScreen`] is recorded when it starts.
    pub fn hold_screen_publish(&self) {
        lock(&self.shared).publish_hold = Some(Arc::new(tokio::sync::Semaphore::new(0)));
    }

    /// Lets the held screen publications complete, and later ones at once.
    pub fn release_screen_publish(&self) {
        if let Some(hold) = lock(&self.shared).publish_hold.take() {
            hold.close();
        }
    }

    /// Lets one held screen publication complete; later ones stay held until
    /// [`release_screen_publish`](Self::release_screen_publish). Harmless when none is held.
    pub fn release_one_screen_publish(&self) {
        if let Some(hold) = &lock(&self.shared).publish_hold {
            hold.add_permits(1);
        }
    }

    /// Camera publications from now on stay on their way (the session waits in
    /// [`Room::publish_camera`]) until [`release_camera_publish`](Self::release_camera_publish).
    /// The publication's [`FakeCall::PublishCamera`] is recorded when it starts.
    pub fn hold_camera_publish(&self) {
        lock(&self.shared).camera_hold = Some(Arc::new(tokio::sync::Semaphore::new(0)));
    }

    /// Lets the held camera publications complete, and later ones at once.
    pub fn release_camera_publish(&self) {
        if let Some(hold) = lock(&self.shared).camera_hold.take() {
            hold.close();
        }
    }

    /// The next camera publication fails with `error`.
    pub fn fail_next_publish_camera(&self, error: impl Into<String>) {
        lock(&self.shared).fail_next_publish_camera = Some(error.into());
    }

    /// The server takes this client's camera down without being asked.
    pub fn remove_local_camera(&self) {
        let mut shared = lock(&self.shared);
        let Some(camera) = shared.camera.take() else {
            return;
        };
        shared.emit(RoomEvent::LocalTrackUnpublished { sid: camera.sid });
    }

    /// A full reconnect: the room publishes this client's camera again under a new sid, and
    /// says so as the SDK does (the old track unpublished, the new one published).
    pub fn restore_local_camera(&self) {
        let mut shared = lock(&self.shared);
        let Some(old) = shared.camera.as_ref().map(|camera| camera.sid.clone()) else {
            return;
        };
        let sid = shared.next_camera_sid();
        if let Some(camera) = &mut shared.camera {
            camera.sid.clone_from(&sid);
        }
        shared.emit(RoomEvent::LocalTrackUnpublished { sid: old });
        shared.emit(RoomEvent::LocalTrackPublished {
            sid,
            source: TrackSource::Camera,
        });
    }

    /// The next connect fails with `error`.
    pub fn fail_next_connect(&self, error: impl Into<String>) {
        lock(&self.shared).fail_next_connect = Some(error.into());
    }

    /// Every connect takes this long (on tokio's clock) from now on; `None` for at once.
    pub fn set_connect_delay(&self, delay: Option<Duration>) {
        lock(&self.shared).connect_delay = delay;
    }

    /// Every disconnect takes this long (on tokio's clock) from now on, and is recorded (and
    /// the connection hung up) at its end; `None` for at once.
    pub fn set_disconnect_delay(&self, delay: Option<Duration>) {
        lock(&self.shared).disconnect_delay = delay;
    }

    /// A participant is in the room: announced now if a connection is up, and at every
    /// later connect. Adding an identity twice changes nothing.
    pub fn add_participant(&self, identity: &str) {
        let mut shared = lock(&self.shared);
        if shared.participants.iter().any(|p| p.identity == identity) {
            return;
        }
        shared.participants.push(FakeParticipant {
            identity: identity.to_owned(),
            tracks: Vec::new(),
        });
        shared.emit(RoomEvent::ParticipantJoined {
            identity: identity.to_owned(),
        });
    }

    /// The participant leaves, with its tracks.
    pub fn remove_participant(&self, identity: &str) {
        let mut shared = lock(&self.shared);
        let before = shared.participants.len();
        shared.participants.retain(|p| p.identity != identity);
        if shared.participants.len() == before {
            return;
        }
        shared.subscribed.retain(|(owner, _)| owner != identity);
        shared.emit(RoomEvent::ParticipantLeft {
            identity: identity.to_owned(),
        });
    }

    /// The participant publishes a track (and joins first, if it was not in the room).
    pub fn publish_track(&self, identity: &str, sid: &str, source: TrackSource) {
        self.add_participant(identity);
        let mut shared = lock(&self.shared);
        let Some(participant) = shared
            .participants
            .iter_mut()
            .find(|p| p.identity == identity)
        else {
            return;
        };
        if participant.tracks.iter().any(|track| track.sid == sid) {
            return;
        }
        participant.tracks.push(FakeTrack {
            sid: sid.to_owned(),
            source,
        });
        shared.emit(RoomEvent::TrackPublished {
            identity: identity.to_owned(),
            sid: sid.to_owned(),
            source,
        });
    }

    /// The participant stops publishing a track.
    pub fn unpublish_track(&self, identity: &str, sid: &str) {
        let mut shared = lock(&self.shared);
        let Some(participant) = shared
            .participants
            .iter_mut()
            .find(|p| p.identity == identity)
        else {
            return;
        };
        let before = participant.tracks.len();
        participant.tracks.retain(|track| track.sid != sid);
        if participant.tracks.len() == before {
            return;
        }
        shared
            .subscribed
            .remove(&(identity.to_owned(), sid.to_owned()));
        shared.emit(RoomEvent::TrackUnpublished {
            identity: identity.to_owned(),
            sid: sid.to_owned(),
        });
    }

    /// The participant mutes or unmutes a track.
    pub fn set_track_muted(&self, identity: &str, sid: &str, muted: bool) {
        lock(&self.shared).emit(RoomEvent::TrackMuted {
            identity: identity.to_owned(),
            sid: sid.to_owned(),
            muted,
        });
    }

    /// The server's list of who is speaking.
    pub fn set_active_speakers(&self, identities: &[&str]) {
        lock(&self.shared).emit(RoomEvent::ActiveSpeakers(
            identities
                .iter()
                .map(|&identity| identity.to_owned())
                .collect(),
        ));
    }

    /// A data packet from a participant.
    pub fn send_data(&self, identity: &str, topic: &str, payload: &[u8]) {
        lock(&self.shared).emit(RoomEvent::Data {
            identity: identity.to_owned(),
            topic: topic.to_owned(),
            payload: payload.to_vec(),
        });
    }

    /// A new round-trip time measurement of the signalling connection.
    pub fn set_rtt(&self, rtt: Duration) {
        lock(&self.shared).emit(RoomEvent::Rtt(rtt));
    }

    /// Whether a participant's frames decrypt.
    pub fn set_e2ee_state(&self, identity: &str, ok: bool) {
        lock(&self.shared).emit(RoomEvent::E2eeState {
            identity: identity.to_owned(),
            ok,
        });
    }

    /// The connection drops and the room starts restoring it.
    pub fn start_reconnect(&self) {
        lock(&self.shared).emit(RoomEvent::Reconnecting);
    }

    /// The connection is back.
    pub fn finish_reconnect(&self) {
        lock(&self.shared).emit(RoomEvent::Reconnected);
    }

    /// The connection is back after a full reconnect, which publishes the microphone again
    /// with the options it was joined with (as the LiveKit SDK does): its bitrate ceiling
    /// is the join's again.
    pub fn finish_full_reconnect(&self) {
        let mut shared = lock(&self.shared);
        if shared.mic_bitrate.is_some() {
            shared.mic_bitrate = shared.joined_mic_bitrate;
        }
        shared.emit(RoomEvent::Reconnected);
    }

    /// The room ends from the server's side.
    pub fn drop_connection(&self, reason: DisconnectReason) {
        let mut shared = lock(&self.shared);
        shared.emit(RoomEvent::Disconnected { reason });
        shared.hang_up();
    }

    /// The participant sends `frames` × 10 ms of a mono sine at `hz` on its track. Like a
    /// media server, the fake delivers it only while the session is subscribed to the
    /// track; returns how many frames were delivered.
    pub fn play_tone(&self, identity: &str, sid: &str, hz: f32, frames: usize) -> usize {
        let shared = lock(&self.shared);
        if shared.events.is_none()
            || !shared
                .subscribed
                .contains(&(identity.to_owned(), sid.to_owned()))
        {
            return 0;
        }
        for index in 0..frames {
            shared.emit(RoomEvent::Audio {
                identity: identity.to_owned(),
                sid: sid.to_owned(),
                samples: tone_frame(hz, index),
            });
        }
        frames
    }

    /// The participant sends `frames` frames of the test pattern at `width` × `height` on
    /// its video track (numbered from 0, readable with
    /// [`read_counter`](flaxative_video::pattern::read_counter)): the camera look
    /// ([`TestPattern::camera`], unmirrored) on a track published with the source
    /// [`TrackSource::Camera`], the bars on any other. Like a media server, the fake
    /// delivers them only while the session is subscribed to the track; returns how many
    /// frames were delivered.
    pub fn play_video(
        &self,
        identity: &str,
        sid: &str,
        width: u32,
        height: u32,
        frames: u32,
    ) -> usize {
        let shared = lock(&self.shared);
        if shared.events.is_none()
            || !shared
                .subscribed
                .contains(&(identity.to_owned(), sid.to_owned()))
        {
            return 0;
        }
        let pattern = match shared.source_of(identity, sid) {
            Some(TrackSource::Camera) => TestPattern::camera(width, height),
            _ => TestPattern::new(width, height),
        };
        for n in 0..frames {
            shared.emit(RoomEvent::Video {
                identity: identity.to_owned(),
                sid: sid.to_owned(),
                frame: pattern.frame(n),
            });
        }
        frames as usize
    }

    /// A video frame arrives on a track whether or not the session subscribed to it. The
    /// session must not pass it on unless it is subscribed.
    pub fn push_remote_video(&self, identity: &str, sid: &str, frame: VideoFrame) {
        lock(&self.shared).emit(RoomEvent::Video {
            identity: identity.to_owned(),
            sid: sid.to_owned(),
            frame,
        });
    }

    /// The participant sends `frames` × 10 ms of a stereo sine at `hz` on its screen audio
    /// track, only while the session is subscribed to it; returns how many were delivered.
    pub fn play_screen_audio(&self, identity: &str, sid: &str, hz: f32, frames: usize) -> usize {
        let shared = lock(&self.shared);
        if shared.events.is_none()
            || !shared
                .subscribed
                .contains(&(identity.to_owned(), sid.to_owned()))
        {
            return 0;
        }
        for index in 0..frames {
            shared.emit(RoomEvent::Audio {
                identity: identity.to_owned(),
                sid: sid.to_owned(),
                samples: stereo_tone_frame(hz, index),
            });
        }
        frames
    }

    /// What the room says it can encode and decode, from the next session on.
    pub fn set_codec_capabilities(&self, capabilities: CodecCapabilities) {
        lock(&self.shared).codec_capabilities = capabilities;
    }

    /// What the room can encode changed while joined (#888: a hardware encoder passed its
    /// self-test): `capabilities` from now on, and the room says so.
    pub fn change_codec_capabilities(&self, capabilities: CodecCapabilities) {
        let mut shared = lock(&self.shared);
        shared.codec_capabilities = capabilities;
        shared.emit(RoomEvent::CodecsChanged);
    }

    /// The next screen-share publication fails with `error`.
    pub fn fail_next_publish_screen(&self, error: impl Into<String>) {
        lock(&self.shared).fail_next_publish_screen = Some(error.into());
    }

    /// The encoder of this client's screen share reports what it does.
    pub fn report_encoder_stats(
        &self,
        codec: VideoCodec,
        implementation: &str,
        hardware: bool,
        fps: f32,
        bitrate: u32,
    ) {
        lock(&self.shared).emit(RoomEvent::EncoderStats {
            codec,
            implementation: implementation.to_owned(),
            hardware,
            fps,
            bitrate,
        });
    }

    /// The screen share published in `asked` turns out to be sent in `sent` (#842).
    pub fn refuse_screen_codec(&self, asked: VideoCodec, sent: VideoCodec) {
        lock(&self.shared).emit(RoomEvent::ScreenCodecRefused { asked, sent });
    }

    /// What a reading of `target`'s statistics answers from now on, while the room has that
    /// video (#1166).
    pub fn set_stream_stats(&self, target: DetailsTarget, stats: TrackStats) {
        lock(&self.shared).stream_stats.insert(target, stats);
    }

    /// The videos whose statistics the session read, in order.
    pub fn stats_reads(&self) -> Vec<DetailsTarget> {
        lock(&self.shared).stats_reads.clone()
    }

    /// The server takes this client's screen share down without being asked.
    pub fn remove_local_screen(&self) {
        let mut shared = lock(&self.shared);
        let Some(screen) = shared.screen.take() else {
            return;
        };
        shared.emit(RoomEvent::LocalTrackUnpublished {
            sid: screen.video_sid,
        });
        if let Some(sid) = screen.audio_sid {
            shared.emit(RoomEvent::LocalTrackUnpublished { sid });
        }
    }

    /// Audio arrives on a track whether or not the session subscribed to it: what a room
    /// does while an unsubscribe is still on its way. The session must not pass it on.
    pub fn push_audio(&self, identity: &str, sid: &str, samples: Frame10ms) {
        lock(&self.shared).emit(RoomEvent::Audio {
            identity: identity.to_owned(),
            sid: sid.to_owned(),
            samples,
        });
    }

    // ----- the record: what the session did -----

    /// Everything the session asked of the room so far, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<FakeCall> {
        lock(&self.shared).calls.clone()
    }

    /// Whether a connection is up.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        lock(&self.shared).events.is_some()
    }

    /// The access token of the last connect.
    #[must_use]
    pub fn last_token(&self) -> Option<SecretString> {
        lock(&self.shared).token.clone()
    }

    /// Whether the microphone track is muted; `None` while none is published.
    #[must_use]
    pub fn mic_muted(&self) -> Option<bool> {
        lock(&self.shared).mic_muted
    }

    /// The published microphone's bitrate ceiling in bit/s: the connect's, then the last
    /// change in place (#1561); `None` while no microphone is published.
    #[must_use]
    pub fn mic_bitrate(&self) -> Option<u32> {
        lock(&self.shared).mic_bitrate
    }

    /// Whether the published microphone has two channels: the connect's, then the last
    /// republish (#1562); `None` while no microphone is published.
    #[must_use]
    pub fn mic_stereo(&self) -> Option<bool> {
        lock(&self.shared).mic_stereo
    }

    /// The microphone frames that went out (those fed while the track was unmuted).
    #[must_use]
    pub fn mic_frames(&self) -> Vec<Frame10ms> {
        lock(&self.shared).mic_frames.clone()
    }

    /// Whether the session is subscribed to the track.
    #[must_use]
    pub fn is_subscribed(&self, identity: &str, sid: &str) -> bool {
        lock(&self.shared)
            .subscribed
            .contains(&(identity.to_owned(), sid.to_owned()))
    }

    /// This client's screen share, while it is published.
    #[must_use]
    pub fn screen(&self) -> Option<FakeScreen> {
        lock(&self.shared).screen.clone()
    }

    /// Every video frame the session fed the room, in order.
    #[must_use]
    pub fn video_frames(&self) -> Vec<VideoFrame> {
        lock(&self.shared).video_frames.clone()
    }

    /// This client's camera, while it is published.
    #[must_use]
    pub fn camera(&self) -> Option<FakeCamera> {
        lock(&self.shared).camera.clone()
    }

    /// Every frame the session fed the camera track, in order.
    #[must_use]
    pub fn camera_frames(&self) -> Vec<VideoFrame> {
        lock(&self.shared).camera_frames.clone()
    }

    /// Every 10 ms of screen audio the session fed the room, in order.
    #[must_use]
    pub fn screen_audio_frames(&self) -> Vec<Frame10ms> {
        lock(&self.shared).screen_audio_frames.clone()
    }

    /// The data packets the session published, as `(topic, payload, reliable)`.
    #[must_use]
    pub fn published_data(&self) -> Vec<(String, Vec<u8>, bool)> {
        lock(&self.shared)
            .calls
            .iter()
            .filter_map(|call| match call {
                FakeCall::PublishData {
                    topic,
                    payload,
                    reliable,
                } => Some((topic.clone(), payload.clone(), *reliable)),
                _ => None,
            })
            .collect()
    }
}

/// The `index`th 10 ms mono frame of a continuous sine at `hz`.
#[must_use]
pub fn tone_frame(hz: f32, index: usize) -> Frame10ms {
    let start = index * FRAME_LEN;
    let samples = (0..FRAME_LEN)
        .map(|offset| {
            let seconds = (start + offset) as f32 / SAMPLE_RATE as f32;
            // Within `i16` by construction: the amplitude is a quarter of full scale.
            ((seconds * hz * TAU).sin() * TONE_AMPLITUDE) as i16
        })
        .collect();
    Frame10ms {
        samples,
        channels: 1,
    }
}

/// The `index`th 10 ms stereo frame of a continuous sine at `hz` (the same on both
/// channels), as screen audio arrives.
#[must_use]
pub fn stereo_tone_frame(hz: f32, index: usize) -> Frame10ms {
    let mono = tone_frame(hz, index);
    Frame10ms {
        samples: mono
            .samples
            .iter()
            .flat_map(|&sample| [sample, sample])
            .collect(),
        channels: 2,
    }
}

#[cfg(test)]
mod tests {
    use flaxative_core::voice::{Degradation, EncoderBackend};

    use super::*;

    fn params(motion: bool) -> EncodeParams {
        EncodeParams {
            width: 1920,
            height: 1080,
            fps: 60,
            max_bitrate: 8_000_000,
            degradation: Degradation::Balanced,
            scalability_mode: Some("L1T3".to_owned()),
            backend: EncoderBackend::Auto,
            encoder_gpu: None,
            motion,
        }
    }

    async fn connected() -> (FakeRoom, FakeRoomControl) {
        let (mut room, control) = FakeRoom::new();
        let url = Url::parse("wss://voice.example/livekit").expect("test URL");
        room.connect(&url, &SecretString::from("t"), RoomOptions::default())
            .await
            .expect("the fake connects");
        (room, control)
    }

    /// The fake records whether a share is a motion share, fixed at the publish.
    #[tokio::test]
    async fn fake_room_records_motion() {
        let (mut room, control) = connected().await;
        room.publish_screen(ScreenPublish {
            codec: VideoCodec::Vp9,
            params: params(true),
            with_audio: true,
        })
        .await
        .expect("published");
        let screen = control.screen().expect("a screen share");
        assert!(screen.motion);
        assert!(screen.params.motion);
        assert!(control.calls().contains(&FakeCall::PublishScreen {
            codec: VideoCodec::Vp9,
            params: params(true),
            with_audio: true,
        }));

        // A new encoding does not change the published source.
        room.update_screen_encoding(params(false))
            .await
            .expect("updated");
        let screen = control.screen().expect("a screen share");
        assert!(screen.motion, "the source stays as published");
        assert!(!screen.params.motion);

        room.unpublish_screen().await;
        room.publish_screen(ScreenPublish {
            codec: VideoCodec::Vp8,
            params: params(false),
            with_audio: false,
        })
        .await
        .expect("published");
        assert!(!control.screen().expect("a screen share").motion);
    }
}
