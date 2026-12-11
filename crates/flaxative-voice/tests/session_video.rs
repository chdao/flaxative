//! Screen share through the session and the fake room (Screen share spec §6.4, §7.3, §8.1;
//! plan Screen share 16): publishing, the video and screen-audio paths, remote video and
//! what the session reports about them.
//!
//! Every test runs on tokio's paused clock, as `tests/session.rs` does.

use flaxative_core::voice::LocalPublication;
use std::time::Duration;

use flaxative_core::voice::{
    CodecCap, Degradation, EncodeParams, EncoderBackend, ShareId, TrackSource, VideoCodec,
    VoiceCommand, VoiceEvent,
};
use flaxative_video::VideoFrame;
use flaxative_video::pattern::{TestPattern, read_counter};
use flaxative_voice::{
    CodecCapabilities, FRAME_LEN, FakeCall, FakeRoom, FakeRoomControl, RemoteVideo, VoiceHandle,
    VoiceSession,
};
use secrecy::SecretString;
use tokio::sync::mpsc;
use url::Url;

const ALICE: &str = "user_1001_quiet-otter";

struct Rig {
    handle: VoiceHandle,
    control: FakeRoomControl,
    events: mpsc::Receiver<VoiceEvent>,
}

fn connect() -> VoiceCommand {
    VoiceCommand::Connect {
        url: Url::parse("wss://voice.example/livekit").expect("test URL"),
        token: SecretString::from("token-one"),
        e2ee_key: None,
        max_bitrate: 64_000,
        stereo: false,
    }
}

fn params() -> EncodeParams {
    EncodeParams {
        width: 1280,
        height: 720,
        fps: 30,
        max_bitrate: 3_000_000,
        degradation: Degradation::MaintainResolution,
        scalability_mode: Some("L1T3".to_owned()),
        backend: EncoderBackend::Auto,
        encoder_gpu: None,
        motion: false,
    }
}

/// The share id the tests publish under.
const SHARE: ShareId = ShareId(7);

fn publish(with_audio: bool) -> VoiceCommand {
    publish_as(SHARE, with_audio)
}

fn publish_as(share: ShareId, with_audio: bool) -> VoiceCommand {
    VoiceCommand::PublishScreenShare {
        share,
        codec: VideoCodec::Vp9,
        params: params(),
        with_audio,
    }
}

fn frame(n: u32) -> VideoFrame {
    TestPattern::new(64, 36).frame(n)
}

fn stereo(value: i16) -> Vec<i16> {
    vec![value; FRAME_LEN * 2]
}

/// Runs the session until it has nothing left to do.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

fn drain(video: &mut mpsc::Receiver<RemoteVideo>) -> Vec<RemoteVideo> {
    let mut frames = Vec::new();
    while let Ok(frame) = video.try_recv() {
        frames.push(frame);
    }
    frames
}

impl Rig {
    /// A connected rig; `Connected` and the codec capabilities are consumed.
    async fn connected() -> Self {
        let (room, control) = FakeRoom::new();
        let (sender, events) = mpsc::channel(256);
        let handle = VoiceSession::spawn(room, sender);
        let mut rig = Self {
            handle,
            control,
            events,
        };
        rig.handle.send(connect());
        assert_eq!(rig.next().await, VoiceEvent::Connected);
        assert!(matches!(
            rig.next().await,
            VoiceEvent::CodecCapabilities { .. }
        ));
        rig
    }

    async fn next(&mut self) -> VoiceEvent {
        tokio::time::timeout(Duration::from_secs(60), self.events.recv())
            .await
            .expect("an event within a minute")
            .expect("the session is alive")
    }

    async fn quiet(&mut self) {
        settle().await;
        assert_eq!(self.events.try_recv().ok(), None, "unexpected event");
    }

    /// Publishes a share and returns the `(video, audio)` sids it reported.
    async fn published(&mut self, with_audio: bool) -> (String, Option<String>) {
        self.handle.send(publish(with_audio));
        let VoiceEvent::LocalTrackPublished {
            sid: video,
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(SHARE),
        } = self.next().await
        else {
            panic!("the video track is reported first");
        };
        let audio = if with_audio {
            let VoiceEvent::LocalTrackPublished {
                sid,
                source: TrackSource::ScreenShareAudio,
                publication: LocalPublication::Share(SHARE),
            } = self.next().await
            else {
                panic!("then the audio track");
            };
            Some(sid)
        } else {
            None
        };
        (video, audio)
    }

    /// Alice publishes a screen share `TR_screen`; the session is told about it.
    async fn alice_streams(&mut self) {
        self.control
            .publish_track(ALICE, "TR_screen", TrackSource::ScreenShare);
        assert!(matches!(
            self.next().await,
            VoiceEvent::ParticipantJoined { .. }
        ));
        assert!(matches!(
            self.next().await,
            VoiceEvent::TrackPublished { .. }
        ));
    }

    fn watch(&self, subscribed: bool) {
        self.handle.send(VoiceCommand::SetSubscribed {
            identity: ALICE.to_owned(),
            source: TrackSource::ScreenShare,
            subscribed,
        });
    }
}

#[tokio::test(start_paused = true)]
async fn codec_capabilities_reported_once_after_first_connect() {
    let (room, control) = FakeRoom::new();
    let caps = CodecCapabilities {
        encode: vec![
            CodecCap {
                codec: VideoCodec::Vp8,
                hardware: false,
            },
            CodecCap {
                codec: VideoCodec::H264,
                hardware: true,
            },
        ],
        decode: vec![VideoCodec::Vp8, VideoCodec::Vp9],
        gpus: Vec::new(),
    };
    control.set_codec_capabilities(caps.clone());
    let (sender, mut events) = mpsc::channel(64);
    let handle = VoiceSession::spawn(room, sender);
    settle().await;
    assert_eq!(events.try_recv().ok(), None, "nothing before a room");

    handle.send(connect());
    assert_eq!(events.recv().await, Some(VoiceEvent::Connected));
    assert_eq!(
        events.recv().await,
        Some(VoiceEvent::CodecCapabilities {
            encode: caps.encode,
            decode: caps.decode,
        })
    );
    handle.send(VoiceCommand::Disconnect);
    assert!(matches!(
        events.recv().await,
        Some(VoiceEvent::Disconnected { .. })
    ));
    handle.send(connect());
    assert_eq!(events.recv().await, Some(VoiceEvent::Connected));
    settle().await;
    assert_eq!(events.try_recv().ok(), None, "once per session");
}

/// #888: a Windows hardware encoder that passes its self-test in the background changes what
/// the room encodes; the session reports it again (with the GPUs), for the next share.
#[tokio::test(start_paused = true)]
async fn changed_codecs_are_reported_again() {
    let (room, control) = FakeRoom::new();
    let software = CodecCapabilities {
        encode: vec![CodecCap {
            codec: VideoCodec::H264,
            hardware: false,
        }],
        decode: vec![VideoCodec::H264],
        gpus: Vec::new(),
    };
    control.set_codec_capabilities(software.clone());
    let (sender, mut events) = mpsc::channel(64);
    let handle = VoiceSession::spawn(room, sender);
    handle.send(connect());
    assert_eq!(events.recv().await, Some(VoiceEvent::Connected));
    assert!(matches!(
        events.recv().await,
        Some(VoiceEvent::CodecCapabilities { .. })
    ));
    let gpu = flaxative_core::voice::EncoderGpu {
        id: "10de:2786@dxgi0".to_owned(),
        name: "NVIDIA GeForce RTX 4070".to_owned(),
        kind: flaxative_core::voice::GpuKind::Discrete,
        display: true,
        encoder: Some("mft".to_owned()),
    };
    control.change_codec_capabilities(CodecCapabilities {
        encode: vec![CodecCap {
            codec: VideoCodec::H264,
            hardware: true,
        }],
        gpus: vec![gpu.clone()],
        ..software
    });
    assert_eq!(
        events.recv().await,
        Some(VoiceEvent::CodecCapabilities {
            encode: vec![CodecCap {
                codec: VideoCodec::H264,
                hardware: true,
            }],
            decode: vec![VideoCodec::H264],
        })
    );
    assert_eq!(
        events.recv().await,
        Some(VoiceEvent::EncoderGpus(vec![gpu]))
    );
}

#[tokio::test(start_paused = true)]
async fn publish_reports_local_track_published() {
    let mut rig = Rig::connected().await;
    let (video, audio) = rig.published(true).await;
    rig.quiet().await;

    let screen = rig.control.screen().expect("a screen publication");
    assert_eq!(screen.video_sid, video);
    assert_eq!(screen.audio_sid, audio);
    assert_eq!(screen.codec, VideoCodec::Vp9);
    assert_eq!(screen.params, params());
    assert!(!screen.audio_muted);
    assert!(rig.control.calls().contains(&FakeCall::PublishScreen {
        codec: VideoCodec::Vp9,
        params: params(),
        with_audio: true,
    }));

    // Without audio, one track.
    let mut rig = Rig::connected().await;
    let (_, audio) = rig.published(false).await;
    assert_eq!(audio, None);
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn failed_publish_reports_nothing_and_takes_no_frames() {
    let mut rig = Rig::connected().await;
    rig.control.fail_next_publish_screen("no permission");
    rig.handle.send(publish(true));
    rig.quiet().await;
    assert_eq!(rig.control.screen(), None);
    rig.handle.push_video(frame(1));
    rig.handle.push_screen_audio(&stereo(5));
    settle().await;
    assert!(rig.control.video_frames().is_empty());
    assert!(rig.control.screen_audio_frames().is_empty());
}

#[tokio::test(start_paused = true)]
async fn video_frames_dropped_when_not_publishing() {
    // Before any room.
    let (room, control) = FakeRoom::new();
    let (sender, _events) = mpsc::channel(64);
    let handle = VoiceSession::spawn(room, sender);
    handle.push_video(frame(0));
    settle().await;
    assert!(control.video_frames().is_empty());
    drop(handle);

    let mut rig = Rig::connected().await;
    // Connected, nothing published.
    rig.handle.push_video(frame(1));
    settle().await;
    assert!(rig.control.video_frames().is_empty());

    rig.published(false).await;
    rig.handle.push_video(frame(2));
    settle().await;
    // Faster than the session takes them: the latest wins.
    rig.handle.push_video(frame(3));
    rig.handle.push_video(frame(4));
    rig.handle.push_video(frame(5));
    settle().await;
    let counters: Vec<_> = rig
        .control
        .video_frames()
        .iter()
        .map(read_counter)
        .collect();
    assert_eq!(counters, [Some(2), Some(5)], "a stale frame is never sent");

    rig.handle.send(VoiceCommand::UnpublishScreenShare);
    assert!(matches!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { .. }
    ));
    rig.handle.push_video(frame(6));
    settle().await;
    assert_eq!(rig.control.video_frames().len(), 2);
    assert_eq!(rig.control.screen(), None);

    // Unpublishing again is harmless and reports nothing.
    rig.handle.send(VoiceCommand::UnpublishScreenShare);
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn update_encoding_reaches_the_room_only_while_published() {
    let mut rig = Rig::connected().await;
    let mut lower = params();
    lower.width = 854;
    lower.height = 480;
    rig.handle
        .send(VoiceCommand::UpdateScreenShareEncoding(lower.clone()));
    rig.quiet().await;
    assert!(
        !rig.control
            .calls()
            .iter()
            .any(|call| matches!(call, FakeCall::UpdateScreenEncoding(_)))
    );

    rig.published(false).await;
    rig.handle
        .send(VoiceCommand::UpdateScreenShareEncoding(lower.clone()));
    rig.quiet().await;
    assert!(
        rig.control
            .calls()
            .contains(&FakeCall::UpdateScreenEncoding(lower.clone()))
    );
    assert_eq!(rig.control.screen().expect("published").params, lower);
}

#[tokio::test(start_paused = true)]
async fn republish_swaps_codec_and_reports_new_sid() {
    let mut rig = Rig::connected().await;
    let (video, audio) = rig.published(true).await;
    let audio = audio.expect("an audio track");
    rig.handle
        .send(VoiceCommand::SetScreenShareAudioMuted(true));
    rig.quiet().await;

    rig.handle.send(VoiceCommand::RepublishScreenShare {
        codec: VideoCodec::Av1,
    });
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: video.clone() }
    );
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: audio.clone() }
    );
    let VoiceEvent::LocalTrackPublished {
        sid: new_video,
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(SHARE),
    } = rig.next().await
    else {
        panic!("the new video track");
    };
    let VoiceEvent::LocalTrackPublished {
        sid: new_audio,
        source: TrackSource::ScreenShareAudio,
        publication: LocalPublication::Share(SHARE),
    } = rig.next().await
    else {
        panic!("the new audio track");
    };
    assert_ne!(new_video, video);
    assert_ne!(new_audio, audio);
    rig.quiet().await;

    let calls = rig.control.calls();
    let unpublish = calls
        .iter()
        .position(|call| *call == FakeCall::UnpublishScreen)
        .expect("unpublished");
    let republish = calls
        .iter()
        .rposition(|call| {
            *call
                == FakeCall::PublishScreen {
                    codec: VideoCodec::Av1,
                    params: params(),
                    with_audio: true,
                }
        })
        .expect("published again with the same parameters");
    assert!(unpublish < republish, "break before make");
    let screen = rig.control.screen().expect("published");
    assert_eq!(screen.codec, VideoCodec::Av1);
    assert!(screen.audio_muted, "the audio mute survives a republish");

    // Nothing to republish without a share.
    let mut rig = Rig::connected().await;
    rig.handle.send(VoiceCommand::RepublishScreenShare {
        codec: VideoCodec::Vp8,
    });
    rig.quiet().await;
    assert_eq!(rig.control.screen(), None);
}

#[tokio::test(start_paused = true)]
async fn remote_video_only_while_subscribed() {
    let mut rig = Rig::connected().await;
    let mut video = rig.handle.remote_video();
    rig.alice_streams().await;

    // Not watched: the room sends nothing, and what arrives anyway is not passed on.
    assert_eq!(rig.control.play_video(ALICE, "TR_screen", 64, 36, 3), 0);
    rig.control.push_remote_video(ALICE, "TR_screen", frame(9));
    rig.quiet().await;
    assert!(drain(&mut video).is_empty());

    rig.watch(true);
    settle().await;
    assert!(rig.control.is_subscribed(ALICE, "TR_screen"));
    assert_eq!(rig.control.play_video(ALICE, "TR_screen", 64, 36, 1), 1);
    assert!(matches!(
        rig.next().await,
        VoiceEvent::VideoFrameInfo { .. }
    ));
    let frames = drain(&mut video);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].identity, ALICE);
    assert_eq!(frames[0].sid, "TR_screen");
    assert_eq!(read_counter(&frames[0].frame), Some(0));

    rig.watch(false);
    settle().await;
    assert!(!rig.control.is_subscribed(ALICE, "TR_screen"));
    rig.control.push_remote_video(ALICE, "TR_screen", frame(10));
    rig.quiet().await;
    assert!(drain(&mut video).is_empty());
}

#[tokio::test(start_paused = true)]
async fn remote_video_latest_wins_two_per_sid() {
    let mut rig = Rig::connected().await;
    let mut video = rig.handle.remote_video();
    rig.alice_streams().await;
    rig.watch(true);
    settle().await;

    // Nobody reads for 10 frames.
    for n in 0..10 {
        rig.control.push_remote_video(ALICE, "TR_screen", frame(n));
    }
    settle().await;
    let first: Vec<_> = drain(&mut video)
        .iter()
        .map(|remote| read_counter(&remote.frame))
        .collect();
    settle().await;
    let second: Vec<_> = drain(&mut video)
        .iter()
        .map(|remote| read_counter(&remote.frame))
        .collect();
    let all: Vec<_> = first.into_iter().chain(second).collect();
    assert_eq!(
        all,
        [Some(0), Some(9)],
        "the oldest waiting frame and the newest; the ones between are dropped"
    );
}

#[tokio::test(start_paused = true)]
async fn video_frame_info_on_first_frame_and_resize_only() {
    let mut rig = Rig::connected().await;
    let _video = rig.handle.remote_video();
    rig.alice_streams().await;
    rig.watch(true);
    settle().await;

    rig.control.play_video(ALICE, "TR_screen", 64, 36, 3);
    assert_eq!(
        rig.next().await,
        VoiceEvent::VideoFrameInfo {
            identity: ALICE.to_owned(),
            sid: "TR_screen".to_owned(),
            width: 64,
            height: 36,
        }
    );
    rig.quiet().await;
    rig.control.play_video(ALICE, "TR_screen", 128, 72, 2);
    assert_eq!(
        rig.next().await,
        VoiceEvent::VideoFrameInfo {
            identity: ALICE.to_owned(),
            sid: "TR_screen".to_owned(),
            width: 128,
            height: 72,
        }
    );
    rig.quiet().await;

    // Watching again starts over: the first frame is reported again.
    rig.watch(false);
    settle().await;
    rig.watch(true);
    settle().await;
    rig.control.play_video(ALICE, "TR_screen", 128, 72, 1);
    assert!(matches!(
        rig.next().await,
        VoiceEvent::VideoFrameInfo { width: 128, .. }
    ));
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn screen_audio_muted_stops_frames() {
    let mut rig = Rig::connected().await;
    // Not published: dropped.
    rig.handle.push_screen_audio(&stereo(1));
    settle().await;
    assert!(rig.control.screen_audio_frames().is_empty());

    // A share without audio takes no screen audio either.
    rig.published(false).await;
    rig.handle.push_screen_audio(&stereo(2));
    settle().await;
    assert!(rig.control.screen_audio_frames().is_empty());
    rig.handle.send(VoiceCommand::UnpublishScreenShare);
    rig.next().await;

    rig.published(true).await;
    rig.handle.push_screen_audio(&stereo(3));
    // Not 10 ms of stereo: dropped.
    rig.handle.push_screen_audio(&vec![4; FRAME_LEN]);
    settle().await;
    let frames = rig.control.screen_audio_frames();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].channels, 2);
    assert_eq!(frames[0].samples, stereo(3));

    rig.handle
        .send(VoiceCommand::SetScreenShareAudioMuted(true));
    rig.handle.push_screen_audio(&stereo(5));
    rig.quiet().await;
    assert!(
        rig.control
            .calls()
            .contains(&FakeCall::SetScreenAudioMuted(true))
    );
    assert_eq!(rig.control.screen_audio_frames().len(), 1);

    rig.handle
        .send(VoiceCommand::SetScreenShareAudioMuted(false));
    rig.handle.push_screen_audio(&stereo(6));
    settle().await;
    assert_eq!(rig.control.screen_audio_frames().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn encoder_stats_are_reported() {
    let mut rig = Rig::connected().await;
    rig.published(false).await;
    rig.control
        .report_encoder_stats(VideoCodec::Vp9, "libvpx", false, 29.5, 2_500_000);
    assert_eq!(
        rig.next().await,
        VoiceEvent::EncoderStats {
            codec: VideoCodec::Vp9,
            implementation: "libvpx".to_owned(),
            hardware: false,
            fps: 29.5,
            bitrate: 2_500_000,
        }
    );
}

/// #842: a share the room says goes out in another codec than the one it was published in is
/// passed on to the store, which leaves that codec out.
#[tokio::test(start_paused = true)]
async fn a_refused_screen_codec_is_reported() {
    let mut rig = Rig::connected().await;
    rig.published(false).await;
    rig.control
        .refuse_screen_codec(VideoCodec::H265, VideoCodec::Vp8);
    assert_eq!(
        rig.next().await,
        VoiceEvent::ScreenShareCodecRefused {
            asked: VideoCodec::H265,
            sent: VideoCodec::Vp8,
        }
    );
}

/// The stream details panel's reading (#1166): the room's answer for the share comes back as
/// one event; a video the room does not have answers `None`.
#[tokio::test(start_paused = true)]
async fn stream_stats_are_read_on_request() {
    use flaxative_core::voice::details::{DetailsTarget, SentLayer, SentStats, TrackStats};

    let mut rig = Rig::connected().await;
    // Nothing is read until asked.
    assert!(rig.control.stats_reads().is_empty());
    rig.handle
        .send(VoiceCommand::ReadStreamStats(DetailsTarget::OwnScreenShare));
    assert_eq!(
        rig.next().await,
        VoiceEvent::StreamStats {
            target: DetailsTarget::OwnScreenShare,
            stats: None,
        }
    );
    rig.published(false).await;
    let stats = TrackStats::Sent(SentStats {
        timestamp_us: 1_000_000,
        codec: Some(VideoCodec::Vp9),
        layers: vec![SentLayer {
            width: 1280,
            height: 720,
            bytes_sent: 4096,
            ..SentLayer::default()
        }],
        ..SentStats::default()
    });
    rig.control
        .set_stream_stats(DetailsTarget::OwnScreenShare, stats.clone());
    rig.handle
        .send(VoiceCommand::ReadStreamStats(DetailsTarget::OwnScreenShare));
    assert_eq!(
        rig.next().await,
        VoiceEvent::StreamStats {
            target: DetailsTarget::OwnScreenShare,
            stats: Some(stats),
        }
    );
    assert_eq!(
        rig.control.stats_reads(),
        [DetailsTarget::OwnScreenShare, DetailsTarget::OwnScreenShare]
    );
}

#[tokio::test(start_paused = true)]
async fn disconnect_unpublishes_everything() {
    let mut rig = Rig::connected().await;
    let (video, audio) = rig.published(true).await;
    rig.handle.send(VoiceCommand::Disconnect);
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: video }
    );
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished {
            sid: audio.expect("an audio track")
        }
    );
    assert!(matches!(rig.next().await, VoiceEvent::Disconnected { .. }));
    assert_eq!(rig.control.screen(), None);
    rig.handle.push_video(frame(1));
    rig.handle.push_screen_audio(&stereo(1));
    settle().await;
    assert!(rig.control.video_frames().is_empty());
    assert!(rig.control.screen_audio_frames().is_empty());

    // The next room starts without a share.
    rig.handle.send(connect());
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    rig.handle.push_video(frame(2));
    rig.quiet().await;
    assert!(rig.control.video_frames().is_empty());

    // The room going away unpublishes too.
    let (video, _) = rig.published(false).await;
    rig.control
        .drop_connection(flaxative_core::voice::DisconnectReason::RoomDeleted);
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: video }
    );
    assert!(matches!(rig.next().await, VoiceEvent::Disconnected { .. }));

    // As does a move to another room.
    rig.handle.send(connect());
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    let (video, _) = rig.published(false).await;
    rig.handle.send(connect());
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: video }
    );
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert_eq!(rig.control.screen(), None);
}

#[tokio::test(start_paused = true)]
async fn share_removed_by_the_server_is_reported_and_takes_no_frames() {
    let mut rig = Rig::connected().await;
    let (video, audio) = rig.published(true).await;
    rig.control.remove_local_screen();
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: video }
    );
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished {
            sid: audio.expect("an audio track")
        }
    );
    rig.handle.push_video(frame(1));
    rig.handle.push_screen_audio(&stereo(1));
    rig.quiet().await;
    assert!(rig.control.video_frames().is_empty());
    assert!(rig.control.screen_audio_frames().is_empty());

    // The store's unpublish still cleans up, and reports nothing more.
    rig.handle.send(VoiceCommand::UnpublishScreenShare);
    rig.quiet().await;
    assert_eq!(rig.control.calls().last(), Some(&FakeCall::UnpublishScreen));
}

/// #921: a share the store ends while its publication is still on its way. The commands are
/// carried out in order, so the unpublication waits for the publication and takes down what
/// it produced: nothing of the share stays published, and both its tracks are reported gone.
#[tokio::test(start_paused = true)]
async fn unpublish_sent_while_publishing_takes_down_what_the_publication_produced() {
    let mut rig = Rig::connected().await;
    rig.control.hold_screen_publish();
    rig.handle.send(publish(true));
    rig.handle.send(VoiceCommand::UnpublishScreenShare);
    rig.quiet().await;
    assert_eq!(rig.control.calls().last(), Some(&publish_call(true)));
    assert_eq!(rig.control.screen(), None, "still on its way");

    rig.control.release_screen_publish();
    let VoiceEvent::LocalTrackPublished {
        sid: video,
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(SHARE),
    } = rig.next().await
    else {
        panic!("the video track first");
    };
    let VoiceEvent::LocalTrackPublished {
        sid: audio,
        source: TrackSource::ScreenShareAudio,
        publication: LocalPublication::Share(SHARE),
    } = rig.next().await
    else {
        panic!("then the audio track");
    };
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: video }
    );
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: audio }
    );
    rig.quiet().await;
    assert_eq!(rig.control.calls().last(), Some(&FakeCall::UnpublishScreen));
    assert_eq!(rig.control.screen(), None);

    // A frame after that reaches nothing.
    rig.handle.push_video(frame(1));
    settle().await;
    assert!(rig.control.video_frames().is_empty());
}

/// #923: a share ended while its publication is on its way, and the next share started at
/// once. Each publication is reported with the id of the share that asked for it, so the
/// store can tell the late one of the ended share from the new share's.
#[tokio::test(start_paused = true)]
async fn each_publication_is_reported_with_the_share_that_asked_for_it() {
    const ENDED: ShareId = ShareId(1);
    const NEXT: ShareId = ShareId(2);
    let mut rig = Rig::connected().await;
    rig.control.hold_screen_publish();
    rig.handle.send(publish_as(ENDED, false));
    rig.handle.send(VoiceCommand::UnpublishScreenShare);
    rig.handle.send(publish_as(NEXT, false));
    rig.quiet().await;

    rig.control.release_screen_publish();
    let VoiceEvent::LocalTrackPublished {
        sid: late,
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(ENDED),
    } = rig.next().await
    else {
        panic!("the ended share's video, with its id");
    };
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: late.clone() }
    );
    let VoiceEvent::LocalTrackPublished {
        sid: video,
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(NEXT),
    } = rig.next().await
    else {
        panic!("the next share's video, with its id");
    };
    assert_ne!(video, late);
    rig.quiet().await;
    assert_eq!(
        rig.control.screen().map(|screen| screen.video_sid),
        Some(video)
    );
}

fn publish_call(with_audio: bool) -> FakeCall {
    FakeCall::PublishScreen {
        codec: VideoCodec::Vp9,
        params: params(),
        with_audio,
    }
}
