//! The camera track through the session and the fake room (Camera spec §5.4, §8.1; plan
//! Camera 9): publishing beside the screen share, the camera's frames, the publications
//! the room restores or loses, and remote camera video.
//!
//! Every test runs on tokio's paused clock, as `tests/session.rs` does. Frames are the test
//! pattern's; no camera is opened.

use std::time::Duration;

use flaxative_core::voice::camera::{CameraEncode, CameraId, CameraLayers, LocalPublication};
use flaxative_core::voice::{
    Degradation, DisconnectReason, EncodeParams, EncoderBackend, ShareId, TrackSource, VideoCodec,
    VoiceCommand, VoiceEvent,
};
use flaxative_video::VideoFrame;
use flaxative_video::pattern::{TestPattern, read_counter};
use flaxative_voice::{FakeCall, FakeCamera, FakeRoom, FakeRoomControl, VoiceHandle, VoiceSession};
use secrecy::SecretString;
use tokio::sync::mpsc;
use url::Url;

const ALICE: &str = "user_1001_quiet-otter";

/// The camera publication the tests publish under.
const CAMERA: CameraId = CameraId(3);
/// The share the tests publish beside it.
const SHARE: ShareId = ShareId(7);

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

/// The medium quality in VP9, as `flaxative_core::voice::camera::params` makes it.
fn encode() -> CameraEncode {
    CameraEncode {
        width: 1280,
        height: 720,
        fps: 30,
        max_bitrate: 1_445_000,
        layers: CameraLayers::Svc("L3T3_KEY".to_owned()),
    }
}

fn publish_camera() -> VoiceCommand {
    publish_camera_as(CAMERA)
}

fn publish_camera_as(id: CameraId) -> VoiceCommand {
    VoiceCommand::PublishCamera {
        id,
        codec: VideoCodec::Vp9,
        encode: encode(),
    }
}

fn publish_camera_call() -> FakeCall {
    FakeCall::PublishCamera {
        codec: VideoCodec::Vp9,
        encode: encode(),
    }
}

fn share_params() -> EncodeParams {
    EncodeParams {
        width: 1920,
        height: 1080,
        fps: 30,
        max_bitrate: 4_000_000,
        degradation: Degradation::MaintainResolution,
        scalability_mode: Some("L1T3".to_owned()),
        backend: EncoderBackend::Auto,
        encoder_gpu: None,
        motion: false,
    }
}

fn publish_share() -> VoiceCommand {
    VoiceCommand::PublishScreenShare {
        share: SHARE,
        codec: VideoCodec::Vp9,
        params: share_params(),
        with_audio: false,
    }
}

fn camera_frame(n: u32) -> VideoFrame {
    TestPattern::camera(64, 36).frame(n)
}

fn screen_frame(n: u32) -> VideoFrame {
    TestPattern::new(64, 36).frame(n)
}

fn counters(frames: &[VideoFrame]) -> Vec<Option<u32>> {
    frames.iter().map(read_counter).collect()
}

/// Runs the session until it has nothing left to do.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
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

    /// Publishes the camera and returns the sid it reported.
    async fn camera_published(&mut self) -> String {
        self.handle.send(publish_camera());
        self.expect_camera_published(CAMERA).await
    }

    async fn expect_camera_published(&mut self, id: CameraId) -> String {
        let event = self.next().await;
        let VoiceEvent::LocalTrackPublished {
            sid,
            source: TrackSource::Camera,
            publication: LocalPublication::Camera(reported),
        } = event
        else {
            panic!("expected the camera's publication, got {event:?}");
        };
        assert_eq!(reported, id);
        sid
    }

    /// Publishes a screen share without audio and returns its video sid.
    async fn share_published(&mut self) -> String {
        self.handle.send(publish_share());
        let event = self.next().await;
        let VoiceEvent::LocalTrackPublished {
            sid,
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(SHARE),
        } = event
        else {
            panic!("expected the share's publication, got {event:?}");
        };
        sid
    }
}

#[tokio::test(start_paused = true)]
async fn publish_camera_reports_local_track_with_camera_id() {
    let mut rig = Rig::connected().await;
    let sid = rig.camera_published().await;
    rig.quiet().await;
    assert_eq!(rig.control.calls().last(), Some(&publish_camera_call()));
    assert_eq!(
        rig.control.camera(),
        Some(FakeCamera {
            sid: sid.clone(),
            codec: VideoCodec::Vp9,
            encode: encode(),
        })
    );

    // A new quality reaches the room in place: same track, nothing reported.
    let lower = CameraEncode {
        width: 640,
        height: 360,
        fps: 20,
        max_bitrate: 382_500,
        ..encode()
    };
    rig.handle
        .send(VoiceCommand::UpdateCameraEncoding(lower.clone()));
    rig.quiet().await;
    assert_eq!(
        rig.control.calls().last(),
        Some(&FakeCall::UpdateCameraEncoding(lower.clone()))
    );
    assert_eq!(
        rig.control
            .camera()
            .map(|camera| (camera.sid, camera.encode)),
        Some((sid, lower))
    );

    // A second publication replaces the first: at most one camera.
    rig.handle.send(publish_camera_as(CameraId(4)));
    let event = rig.next().await;
    let VoiceEvent::LocalTrackUnpublished { sid: gone } = event else {
        panic!("the first camera goes first, got {event:?}");
    };
    let next = rig.expect_camera_published(CameraId(4)).await;
    assert_ne!(gone, next);
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn camera_commands_need_a_room_and_a_camera() {
    // Without a room, every camera command is dropped.
    let (room, control) = FakeRoom::new();
    let (sender, mut events) = mpsc::channel(64);
    let handle = VoiceSession::spawn(room, sender);
    handle.send(publish_camera());
    handle.send(VoiceCommand::UpdateCameraEncoding(encode()));
    handle.send(VoiceCommand::UnpublishCamera);
    handle.push_camera(camera_frame(0));
    settle().await;
    assert_eq!(events.try_recv().ok(), None);
    assert!(control.calls().is_empty());
    assert!(control.camera_frames().is_empty());
    drop(handle);

    // Connected without a camera: an encoding change is not the room's business.
    let mut rig = Rig::connected().await;
    rig.handle
        .send(VoiceCommand::UpdateCameraEncoding(encode()));
    rig.quiet().await;
    assert!(
        !rig.control
            .calls()
            .iter()
            .any(|call| matches!(call, FakeCall::UpdateCameraEncoding(_)))
    );
}

#[tokio::test(start_paused = true)]
async fn failed_camera_publication_reports_nothing_and_takes_no_frames() {
    let mut rig = Rig::connected().await;
    rig.control.fail_next_publish_camera("refused");
    rig.handle.send(publish_camera());
    rig.quiet().await;
    assert_eq!(rig.control.camera(), None);
    rig.handle.push_camera(camera_frame(1));
    settle().await;
    assert!(rig.control.camera_frames().is_empty());

    // The next attempt goes through.
    rig.camera_published().await;
}

#[tokio::test(start_paused = true)]
async fn camera_and_screen_are_independent() {
    let mut rig = Rig::connected().await;

    // The camera first, then a share beside it.
    let camera = rig.camera_published().await;
    let share = rig.share_published().await;
    assert_ne!(camera, share);
    let screen = rig.control.screen().expect("the share is published");
    assert_eq!(
        screen.params,
        share_params(),
        "the share's options are its own"
    );

    // Each frame goes to its own track.
    rig.handle.push_camera(camera_frame(1));
    rig.handle.push_video(screen_frame(101));
    settle().await;
    assert_eq!(counters(&rig.control.camera_frames()), [Some(1)]);
    assert_eq!(counters(&rig.control.video_frames()), [Some(101)]);

    // The camera goes; the share stays and keeps taking frames.
    rig.handle.send(VoiceCommand::UnpublishCamera);
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished {
            sid: camera.clone()
        }
    );
    rig.quiet().await;
    assert_eq!(rig.control.camera(), None);
    assert_eq!(rig.control.screen(), Some(screen.clone()));
    rig.handle.push_camera(camera_frame(2));
    rig.handle.push_video(screen_frame(102));
    settle().await;
    assert_eq!(counters(&rig.control.camera_frames()), [Some(1)]);
    assert_eq!(
        counters(&rig.control.video_frames()),
        [Some(101), Some(102)]
    );

    // The camera comes back beside the share; then the share goes and the camera stays.
    let camera = rig.camera_published().await;
    assert_eq!(rig.control.screen(), Some(screen));
    rig.handle.send(VoiceCommand::UnpublishScreenShare);
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: share }
    );
    rig.quiet().await;
    assert_eq!(
        rig.control.camera().map(|published| published.sid),
        Some(camera)
    );
    rig.handle.push_camera(camera_frame(3));
    rig.handle.push_video(screen_frame(103));
    settle().await;
    assert_eq!(counters(&rig.control.camera_frames()), [Some(1), Some(3)]);
    assert_eq!(
        counters(&rig.control.video_frames()),
        [Some(101), Some(102)]
    );

    // Nothing the camera did touched the share's calls.
    let share_calls = rig
        .control
        .calls()
        .into_iter()
        .filter(|call| {
            matches!(
                call,
                FakeCall::PublishScreen { .. }
                    | FakeCall::UpdateScreenEncoding(_)
                    | FakeCall::UnpublishScreen
            )
        })
        .count();
    assert_eq!(share_calls, 2, "one publication and one unpublication");
}

#[tokio::test(start_paused = true)]
async fn unpublish_is_harmless_when_none() {
    let mut rig = Rig::connected().await;
    rig.handle.send(VoiceCommand::UnpublishCamera);
    rig.quiet().await;

    // Twice after a publication: reported once.
    let sid = rig.camera_published().await;
    rig.handle.send(VoiceCommand::UnpublishCamera);
    rig.handle.send(VoiceCommand::UnpublishCamera);
    assert_eq!(rig.next().await, VoiceEvent::LocalTrackUnpublished { sid });
    rig.quiet().await;
    assert_eq!(rig.control.camera(), None);
}

#[tokio::test(start_paused = true)]
async fn disconnect_takes_camera_down() {
    let mut rig = Rig::connected().await;
    let camera = rig.camera_published().await;
    let share = rig.share_published().await;
    rig.handle.send(VoiceCommand::Disconnect);
    let mut gone = vec![
        match rig.next().await {
            VoiceEvent::LocalTrackUnpublished { sid } => sid,
            other => panic!("expected an unpublication, got {other:?}"),
        },
        match rig.next().await {
            VoiceEvent::LocalTrackUnpublished { sid } => sid,
            other => panic!("expected an unpublication, got {other:?}"),
        },
    ];
    gone.sort();
    let mut expected = vec![camera, share];
    expected.sort();
    assert_eq!(gone, expected);
    assert_eq!(
        rig.next().await,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ClientInitiated
        }
    );
    assert_eq!(rig.control.camera(), None);
    rig.handle.push_camera(camera_frame(1));
    settle().await;
    assert!(rig.control.camera_frames().is_empty());

    // The next room starts without a camera.
    rig.handle.send(connect());
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    rig.handle.push_camera(camera_frame(2));
    rig.quiet().await;
    assert!(rig.control.camera_frames().is_empty());

    // The room going away takes it down too.
    let camera = rig.camera_published().await;
    rig.control.drop_connection(DisconnectReason::RoomDeleted);
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: camera }
    );
    assert!(matches!(rig.next().await, VoiceEvent::Disconnected { .. }));

    // As does a move to another room.
    rig.handle.send(connect());
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    let camera = rig.camera_published().await;
    rig.handle.send(connect());
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: camera }
    );
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert_eq!(rig.control.camera(), None);
}

/// #921 for the camera: the store turns the camera off while its publication is on its way.
/// The commands are carried out in order, so the unpublication waits for the publication
/// and takes down what it produced; each report carries the id of the camera that asked.
#[tokio::test(start_paused = true)]
async fn late_publication_after_unpublish_is_taken_down() {
    const ENDED: CameraId = CameraId(1);
    const NEXT: CameraId = CameraId(2);
    let mut rig = Rig::connected().await;
    rig.control.hold_camera_publish();
    rig.handle.send(publish_camera_as(ENDED));
    rig.handle.send(VoiceCommand::UnpublishCamera);
    rig.handle.send(publish_camera_as(NEXT));
    rig.quiet().await;
    assert_eq!(rig.control.calls().last(), Some(&publish_camera_call()));
    assert_eq!(rig.control.camera(), None, "still on its way");

    rig.control.release_camera_publish();
    let late = rig.expect_camera_published(ENDED).await;
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: late.clone() }
    );
    let next = rig.expect_camera_published(NEXT).await;
    assert_ne!(late, next);
    rig.quiet().await;
    assert_eq!(rig.control.camera().map(|camera| camera.sid), Some(next));

    // Turned off while on its way, with nothing after it: nothing stays published.
    rig.handle.send(VoiceCommand::UnpublishCamera);
    assert!(matches!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { .. }
    ));
    rig.control.hold_camera_publish();
    rig.handle.send(publish_camera());
    rig.handle.send(VoiceCommand::UnpublishCamera);
    rig.quiet().await;
    rig.control.release_camera_publish();
    let late = rig.expect_camera_published(CAMERA).await;
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: late }
    );
    rig.quiet().await;
    assert_eq!(rig.control.camera(), None);
    assert_eq!(rig.control.calls().last(), Some(&FakeCall::UnpublishCamera));
    rig.handle.push_camera(camera_frame(1));
    settle().await;
    assert!(rig.control.camera_frames().is_empty());
}

#[tokio::test(start_paused = true)]
async fn frames_pushed_only_while_published() {
    let mut rig = Rig::connected().await;
    // Connected, no camera.
    rig.handle.push_camera(camera_frame(1));
    settle().await;
    assert!(rig.control.camera_frames().is_empty());

    rig.camera_published().await;
    rig.handle.push_camera(camera_frame(2));
    settle().await;
    // Faster than the session takes them: the newest wins.
    rig.handle.push_camera(camera_frame(3));
    rig.handle.push_camera(camera_frame(4));
    rig.handle.push_camera(camera_frame(5));
    settle().await;
    assert_eq!(
        counters(&rig.control.camera_frames()),
        [Some(2), Some(5)],
        "a stale frame is never sent"
    );
    assert!(
        rig.control.video_frames().is_empty(),
        "camera frames never reach the share"
    );

    // The share's frames never reach the camera.
    rig.share_published().await;
    rig.handle.push_video(screen_frame(9));
    settle().await;
    assert_eq!(rig.control.camera_frames().len(), 2);

    // Taken down by the server: no more frames, and the store's unpublish still cleans up.
    rig.control.remove_local_camera();
    assert!(matches!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { .. }
    ));
    rig.handle.push_camera(camera_frame(6));
    rig.quiet().await;
    assert_eq!(rig.control.camera_frames().len(), 2);
    rig.handle.send(VoiceCommand::UnpublishCamera);
    rig.quiet().await;
    assert_eq!(rig.control.calls().last(), Some(&FakeCall::UnpublishCamera));

    // A frame pushed before the publication is stale when it lands.
    rig.handle.push_camera(camera_frame(7));
    rig.camera_published().await;
    settle().await;
    assert_eq!(rig.control.camera_frames().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn reconnect_restores_camera() {
    let mut rig = Rig::connected().await;
    let old = rig.camera_published().await;
    rig.control.start_reconnect();
    assert_eq!(rig.next().await, VoiceEvent::Reconnecting);
    // A full reconnect: the room publishes the camera again under a new sid.
    rig.control.restore_local_camera();
    rig.control.finish_reconnect();
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: old.clone() }
    );
    let new = rig.expect_camera_published(CAMERA).await;
    assert_ne!(new, old);
    assert_eq!(rig.next().await, VoiceEvent::Reconnected);
    rig.quiet().await;

    // The restored track takes the frames and is what an unpublish takes down.
    rig.handle.push_camera(camera_frame(1));
    settle().await;
    assert_eq!(counters(&rig.control.camera_frames()), [Some(1)]);
    rig.handle.send(VoiceCommand::UnpublishCamera);
    assert_eq!(
        rig.next().await,
        VoiceEvent::LocalTrackUnpublished { sid: new }
    );
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn remote_video_carries_source() {
    let mut rig = Rig::connected().await;
    let mut video = rig.handle.remote_video();
    rig.control
        .publish_track(ALICE, "TR_cam", TrackSource::Camera);
    rig.control
        .publish_track(ALICE, "TR_screen", TrackSource::ScreenShare);
    assert!(matches!(
        rig.next().await,
        VoiceEvent::ParticipantJoined { .. }
    ));
    assert!(matches!(
        rig.next().await,
        VoiceEvent::TrackPublished {
            source: TrackSource::Camera,
            ..
        }
    ));
    assert!(matches!(
        rig.next().await,
        VoiceEvent::TrackPublished {
            source: TrackSource::ScreenShare,
            ..
        }
    ));

    // A camera publication is not received until asked for.
    assert_eq!(rig.control.play_video(ALICE, "TR_cam", 64, 36, 1), 0);
    rig.handle.send(VoiceCommand::SetSubscribed {
        identity: ALICE.to_owned(),
        source: TrackSource::Camera,
        subscribed: true,
    });
    settle().await;
    assert!(rig.control.is_subscribed(ALICE, "TR_cam"));
    assert!(!rig.control.is_subscribed(ALICE, "TR_screen"));
    assert_eq!(rig.control.play_video(ALICE, "TR_cam", 64, 36, 1), 1);
    assert!(matches!(
        rig.next().await,
        VoiceEvent::VideoFrameInfo {
            width: 64,
            height: 36,
            ..
        }
    ));
    let frame = video.recv().await.expect("the camera's frame");
    assert_eq!(frame.sid, "TR_cam");
    assert_eq!(frame.source, TrackSource::Camera);
    assert_eq!(read_counter(&frame.frame), Some(0));
    // The fake plays a camera track in the camera look, unmirrored as sent.
    assert_eq!(
        flaxative_video::pattern::is_mirrored(&frame.frame),
        Some(false)
    );

    // The share's frames say so.
    rig.handle.send(VoiceCommand::SetSubscribed {
        identity: ALICE.to_owned(),
        source: TrackSource::ScreenShare,
        subscribed: true,
    });
    settle().await;
    assert_eq!(rig.control.play_video(ALICE, "TR_screen", 64, 36, 1), 1);
    assert!(matches!(
        rig.next().await,
        VoiceEvent::VideoFrameInfo { .. }
    ));
    let frame = video.recv().await.expect("the share's frame");
    assert_eq!(frame.sid, "TR_screen");
    assert_eq!(frame.source, TrackSource::ScreenShare);
}
