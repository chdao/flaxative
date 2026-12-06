//! Fluxer voice transport: one media room, driven by commands, reporting events.
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! [`VoiceSession`] is a small state machine between the store's voice port
//! ([`VoiceCommand`](flaxative_core::voice::VoiceCommand) in,
//! [`VoiceEvent`](flaxative_core::voice::VoiceEvent) out) and a [`Room`]: [`LiveKitRoom`] in
//! the application ([`VoiceSession::livekit`]), [`FakeRoom`] in tests and in `--devserver`
//! mode. The session never plays or captures audio: microphone frames are pushed in through
//! the [`VoiceHandle`], remote frames come out of it tagged with the participant identity.
//! The same goes for screen share: captured video frames and stream audio are pushed in,
//! remote video comes out (Screen share spec §7.3, §8.1). The camera is one more video
//! track beside it: captured camera frames are pushed in with
//! [`VoiceHandle::push_camera`], remote cameras come out with the other remote video,
//! tagged with their source (Camera spec §5.4).

mod audio_watch;
#[cfg(feature = "fake")]
pub mod fake;
pub mod gpu;
pub mod h264_check;
pub mod hwenc;
#[cfg(all(windows, feature = "mf-encoder"))]
pub(crate) mod mf_encoder;
pub mod room;
pub mod rtc;
// The hardware encoder's self-test (#229), with the pre-encoded path it serves.
pub(crate) mod selftest;
pub mod session;
// The RTC statistics of one video, for the stream details panel (#1166).
pub(crate) mod stats;
pub mod trace;

#[cfg(feature = "fake")]
pub use fake::{
    FakeCall, FakeCamera, FakeRoom, FakeRoomControl, FakeScreen, stereo_tone_frame, tone_frame,
};
pub use room::{
    CameraPublish, CodecCapabilities, DEFAULT_MAX_BITRATE, FRAME_LEN, Frame10ms, Room, RoomError,
    RoomEvent, RoomOptions, SAMPLE_RATE, ScreenPublish, ScreenSids, StatsRead,
};
pub use rtc::{
    LiveKitRoom, WEBRTC_WARM_UP_WAIT, apm, wait_for_webrtc_warm_up, webrtc_audio_device_restarted,
    webrtc_audio_stalled, webrtc_codecs_probed, webrtc_runtime_remade,
};
pub use session::{RemoteAudio, RemoteVideo, VoiceHandle, VoiceSession};
