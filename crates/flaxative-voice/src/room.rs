//! The seam between the session and the media server: [`Room`] is what the session needs
//! from one, [`RoomEvent`] what the room tells it.
//!
//! [`LiveKitRoom`](crate::LiveKitRoom) (`rtc.rs`) and [`FakeRoom`](crate::FakeRoom) are the
//! two rooms. Nothing here names a LiveKit type.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use flaxative_core::voice::camera::CameraEncode;
use flaxative_core::voice::details::{DetailsTarget, TrackStats};
use flaxative_core::voice::{CodecCap, DisconnectReason, EncodeParams, TrackSource, VideoCodec};
use flaxative_video::VideoFrame;
use secrecy::SecretString;
use tokio::sync::mpsc;
use url::Url;

/// Sample rate of every frame this crate exchanges, in Hz.
pub const SAMPLE_RATE: u32 = 48_000;

/// Samples per channel in 10 ms at [`SAMPLE_RATE`].
pub const FRAME_LEN: usize = 480;

/// The microphone bitrate of a room whose channel does not say otherwise, in bit/s (the
/// original's default channel bitrate).
pub const DEFAULT_MAX_BITRATE: u32 = 64_000;

/// 10 ms of 48 kHz audio, interleaved when there is more than one channel.
///
/// The same shape as `flaxative_audio::Frame`; this crate does not depend on the audio crate,
/// the runtime converts. A well-formed frame holds [`FRAME_LEN`]` * channels` samples;
/// nothing here panics on another shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame10ms {
    /// Interleaved samples, full scale = `i16::MIN..=i16::MAX`.
    pub samples: Vec<i16>,
    /// Number of interleaved channels: 1 or 2.
    pub channels: u8,
}

/// How a room is joined.
#[derive(Clone, Debug)]
pub struct RoomOptions {
    /// The shared key of an end-to-end encrypted channel. Not printed by `Debug`.
    pub e2ee_key: Option<SecretString>,
    /// Upper bound of the microphone track's bitrate, in bit/s.
    pub max_bitrate: u32,
    /// The microphone track is published in two channels (#1562, the original's
    /// `forceStereo`).
    pub stereo: bool,
}

impl Default for RoomOptions {
    fn default() -> Self {
        Self {
            e2ee_key: None,
            max_bitrate: DEFAULT_MAX_BITRATE,
            stereo: false,
        }
    }
}

/// Why a room operation failed, in the room's words. Never holds a token or a key.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RoomError(pub String);

impl RoomError {
    /// An error with the given description.
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// What [`Room::publish_screen`] publishes: one `screen_share` video track and, with
/// `with_audio`, one `screen_share_audio` track (Screen share spec §7.3). `params.motion`
/// marks a capture device's share, published from a source that is not a screencast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenPublish {
    pub codec: VideoCodec,
    pub params: EncodeParams,
    pub with_audio: bool,
}

/// What [`Room::publish_camera`] publishes: one `camera` video track (Camera spec §8.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraPublish {
    pub codec: VideoCodec,
    pub encode: CameraEncode,
}

/// The track sids of a published screen share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenSids {
    /// The `screen_share` video track.
    pub video: String,
    /// The `screen_share_audio` track, when one was asked for.
    pub audio: Option<String>,
}

/// What a room can encode (and whether in hardware) and decode; the payload of
/// [`VoiceEvent::CodecCapabilities`](flaxative_core::voice::VoiceEvent::CodecCapabilities).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodecCapabilities {
    pub encode: Vec<CodecCap>,
    pub decode: Vec<VideoCodec>,
    /// The GPUs and their hardware encoders (#857); reported as
    /// [`VoiceEvent::EncoderGpus`](flaxative_core::voice::VoiceEvent::EncoderGpus) when there are
    /// any.
    pub gpus: Vec<flaxative_core::voice::EncoderGpu>,
}

/// Something a joined room reports.
#[derive(Clone, Debug, PartialEq)]
pub enum RoomEvent {
    /// The connection dropped and the room is trying to restore it.
    Reconnecting,
    /// The connection is back.
    Reconnected,
    /// The room is gone for good. Nothing follows on this stream.
    Disconnected {
        reason: DisconnectReason,
    },
    /// A participant is in the room: sent for everyone already there right after joining,
    /// then for each arrival.
    ParticipantJoined {
        identity: String,
    },
    ParticipantLeft {
        identity: String,
    },
    /// A participant has a track: sent for the existing ones right after
    /// [`RoomEvent::ParticipantJoined`], then for each new publication.
    TrackPublished {
        identity: String,
        sid: String,
        source: TrackSource,
    },
    TrackUnpublished {
        identity: String,
        sid: String,
    },
    TrackMuted {
        identity: String,
        sid: String,
        muted: bool,
    },
    /// The identities the media server currently considers speaking.
    ActiveSpeakers(Vec<String>),
    /// A data packet from a participant.
    Data {
        identity: String,
        topic: String,
        payload: Vec<u8>,
    },
    /// A new measurement of the signalling connection's round-trip time.
    Rtt(Duration),
    /// Whether frames of a participant decrypt (end-to-end encrypted rooms only).
    E2eeState {
        identity: String,
        ok: bool,
    },
    /// 10 ms of a subscribed audio track.
    Audio {
        identity: String,
        /// The track the audio belongs to.
        sid: String,
        samples: Frame10ms,
    },
    /// A frame of a subscribed video track (a screen share or a camera).
    Video {
        identity: String,
        /// The track the frame belongs to.
        sid: String,
        frame: VideoFrame,
    },
    /// One of this client's own tracks was published without the session asking (the room
    /// restored a publication after a reconnect). Not sent for the tracks of
    /// [`Room::publish_screen`] and [`Room::publish_camera`], whose sids they return.
    LocalTrackPublished {
        sid: String,
        source: TrackSource,
    },
    /// One of this client's own tracks is gone without the session asking (the server
    /// removed it). Not sent for [`Room::unpublish_screen`], [`Room::unpublish_camera`] or
    /// a disconnect.
    LocalTrackUnpublished {
        sid: String,
    },
    /// What the encoder of the published screen share is doing.
    EncoderStats {
        codec: VideoCodec,
        /// The encoder's name as WebRTC reports it.
        implementation: String,
        hardware: bool,
        fps: f32,
        /// Bits per second.
        bitrate: u32,
    },
    /// The screen share published in `asked` is sent in `sent` (#842): the statistics name
    /// another codec than the one asked for (the server's answer did not take it). Once per
    /// publication.
    ScreenCodecRefused {
        asked: VideoCodec,
        sent: VideoCodec,
    },
    /// A hardware encoder of the screen share was given up (#229): it failed its
    /// self-test, errored, stalled or produced a stream the checks reject. `to` is the
    /// encoder that takes over, `None` for the software encoder.
    EncoderFallback {
        codec: VideoCodec,
        from: String,
        reason: String,
        to: Option<String>,
    },
    /// What the room can encode changed (#888: a Windows hardware encoder passed its
    /// self-test in the background, or was turned on or off): the session asks
    /// [`Room::codec_capabilities`] again and reports it, for the next share.
    CodecsChanged,
}

/// One reading of a video's RTC statistics (#1166), handed out by
/// [`Room::stats_reader`]: a future of its own, which the session runs beside its loop.
pub type StatsRead = Pin<Box<dyn Future<Output = Option<TrackStats>> + Send + 'static>>;

/// One media room, as the session drives it.
///
/// A `Room` is joined, left and joined again any number of times; at most one connection is
/// up at a time. Every method is called from the session's task only.
///
/// Contract:
///
/// - [`connect`](Room::connect) joins with automatic subscription **off** and publishes one
///   microphone track, **muted**. It returns the events of that connection; the stream ends
///   when the connection does. The session may drop the future before it resolves (the user
///   left, or another connect arrived) and then calls [`disconnect`](Room::disconnect),
///   which must clean up whatever the abandoned attempt left behind.
/// - [`disconnect`](Room::disconnect) is harmless when nothing is connected, and no
///   [`RoomEvent::Disconnected`] is expected for it.
/// - The other methods are only called between a successful `connect` and the next
///   `disconnect`, except [`codec_capabilities`](Room::codec_capabilities).
/// - Screen share: at most one is published at a time. [`publish_screen`](Room::publish_screen)
///   is called only while none is, and [`unpublish_screen`](Room::unpublish_screen),
///   [`update_screen_encoding`](Room::update_screen_encoding),
///   [`set_screen_audio_muted`](Room::set_screen_audio_muted),
///   [`push_video`](Room::push_video) and [`push_screen_audio`](Room::push_screen_audio)
///   only while one is. `disconnect` takes the share down with the room. A share whose
///   `params.motion` is set (a capture device, Capture card spec §4.4) is published from a
///   video source that is not a screencast, under the same source, track name and stream;
///   a change of `motion` in [`update_screen_encoding`](Room::update_screen_encoding)
///   applies from the next publish.
/// - Camera: at most one is published at a time, independent of the screen share: either
///   is published, updated and unpublished around the other, which keeps its track, its
///   options and its frames. [`publish_camera`](Room::publish_camera) is called only while
///   none is, and [`update_camera_encoding`](Room::update_camera_encoding) and
///   [`push_camera`](Room::push_camera) only while one is; `unpublish_camera` is harmless
///   without one. The camera is a video source that is not a screencast, encoded by the
///   SDK's own encoder: never the screen share's pre-encoded path, encoder self-test or GPU
///   order. `disconnect` takes the camera down with the room.
///
/// The screen-share and camera methods have defaults for a room that cannot publish video:
/// publishing fails, and it reports no codec.
pub trait Room: Send + 'static {
    /// Join the room at `url` (path prefix included) with the access token `token`.
    fn connect(
        &mut self,
        url: &Url,
        token: &SecretString,
        options: RoomOptions,
    ) -> impl Future<Output = Result<mpsc::Receiver<RoomEvent>, RoomError>> + Send;

    /// Leave the room, if any.
    fn disconnect(&mut self) -> impl Future<Output = ()> + Send;

    /// Mute or unmute the published microphone track. The track stays published.
    fn set_mic_muted(&mut self, muted: bool) -> impl Future<Output = Result<(), RoomError>> + Send;

    /// Start or stop receiving the track `sid` of the participant `identity`.
    fn set_subscribed(
        &mut self,
        identity: &str,
        sid: &str,
        subscribed: bool,
    ) -> impl Future<Output = Result<(), RoomError>> + Send;

    /// Send a data packet to everyone in the room.
    fn publish_data(
        &mut self,
        topic: &str,
        payload: Vec<u8>,
        reliable: bool,
    ) -> impl Future<Output = Result<(), RoomError>> + Send;

    /// Change the upper bound of the published microphone track's bitrate, in bit/s, in
    /// place: no new publish (#1561, the original's `refreshMicrophonePublishSettings`). An
    /// error when there is no published microphone or its sender refused it.
    fn set_mic_bitrate(
        &mut self,
        max_bitrate: u32,
    ) -> impl Future<Output = Result<(), RoomError>> + Send;

    /// Publish the microphone track again in two channels or in one (#1562, the original's
    /// republish on a stereo setting change), at its current bitrate and mute. Nothing when
    /// it already is. An error when there is no published microphone or the new track could
    /// not be published.
    fn set_mic_stereo(
        &mut self,
        stereo: bool,
    ) -> impl Future<Output = Result<(), RoomError>> + Send;

    /// Feed 10 ms of microphone audio to the published track: one channel or two, whatever
    /// it is published with (a frame of the other shape is mixed down or doubled).
    fn push_mic(&mut self, frame: Frame10ms) -> impl Future<Output = ()> + Send;

    /// Starts the audio device that hands the subscribed tracks their audio again, when
    /// none of them delivers any (#931). Done in the call, without leaving the room; the
    /// default does nothing (a room without such a device).
    fn restart_audio_device(&mut self) -> impl Future<Output = ()> + Send {
        async {}
    }

    /// What this room can encode and decode. Asked once per session, after the first
    /// successful `connect`.
    fn codec_capabilities(&mut self) -> impl Future<Output = CodecCapabilities> + Send {
        async { CodecCapabilities::default() }
    }

    /// Publish the screen share; returns the sids of its tracks once the server confirmed
    /// them.
    fn publish_screen(
        &mut self,
        publish: ScreenPublish,
    ) -> impl Future<Output = Result<ScreenSids, RoomError>> + Send {
        let _ = publish;
        async { Err(RoomError::new("this room cannot publish video")) }
    }

    /// Change the encoding of the published screen share in place.
    fn update_screen_encoding(
        &mut self,
        params: EncodeParams,
    ) -> impl Future<Output = Result<(), RoomError>> + Send {
        let _ = params;
        async { Err(RoomError::new("this room cannot publish video")) }
    }

    /// Unpublish the screen share's tracks. Like `disconnect`, it cleans up whatever it
    /// can and does not fail.
    fn unpublish_screen(&mut self) -> impl Future<Output = ()> + Send {
        async {}
    }

    /// Mute or unmute the published `screen_share_audio` track. The track stays published.
    fn set_screen_audio_muted(
        &mut self,
        muted: bool,
    ) -> impl Future<Output = Result<(), RoomError>> + Send {
        let _ = muted;
        async { Err(RoomError::new("this room cannot publish video")) }
    }

    /// Feed a captured frame to the published video track.
    fn push_video(&mut self, frame: VideoFrame) -> impl Future<Output = ()> + Send {
        drop(frame);
        async {}
    }

    /// Feed 10 ms of 48 kHz stereo stream audio to the published `screen_share_audio` track.
    fn push_screen_audio(&mut self, frame: Frame10ms) -> impl Future<Output = ()> + Send {
        drop(frame);
        async {}
    }

    /// Publish the camera; returns the sid of its track once the server confirmed it.
    fn publish_camera(
        &mut self,
        publish: CameraPublish,
    ) -> impl Future<Output = Result<String, RoomError>> + Send {
        let _ = publish;
        async { Err(RoomError::new("this room cannot publish video")) }
    }

    /// Change the encoding of the published camera in place.
    fn update_camera_encoding(
        &mut self,
        encode: CameraEncode,
    ) -> impl Future<Output = Result<(), RoomError>> + Send {
        let _ = encode;
        async { Err(RoomError::new("this room cannot publish video")) }
    }

    /// Unpublish the camera's track. Like `disconnect`, it cleans up whatever it can and
    /// does not fail.
    fn unpublish_camera(&mut self) -> impl Future<Output = ()> + Send {
        async {}
    }

    /// Feed a captured camera frame to the published camera track.
    fn push_camera(&mut self, frame: VideoFrame) -> impl Future<Output = ()> + Send {
        drop(frame);
        async {}
    }

    /// A reading of the RTC statistics of the video `target` (the stream details panel,
    /// #1166): this client's screen share or camera as sent, or a subscribed video as
    /// received. `None` when the room has no such video. The reading does not hold the room:
    /// the session runs it on a task of its own, and it ends within about a second.
    fn stats_reader(&mut self, target: &DetailsTarget) -> Option<StatsRead> {
        let _ = target;
        None
    }
}
