//! The session state machine against the fake room (Voice spec §7, plan Voice 12).
//!
//! Every test runs on tokio's paused clock: waiting for an event that never comes costs no
//! real time, and "nothing happened" is asserted after the runtime went idle.

use std::time::Duration;

use flaxative_core::voice::{DisconnectReason, TrackSource, VoiceCommand, VoiceEvent};
use flaxative_voice::{
    DEFAULT_MAX_BITRATE, FRAME_LEN, FakeCall, FakeRoom, FakeRoomControl, Frame10ms, RemoteAudio,
    VoiceHandle, VoiceSession, tone_frame,
};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::mpsc;
use tokio::time::Instant;
use url::Url;

const ALICE: &str = "user_1001_quiet-otter";
const BOB: &str = "user_1002_brave-finch";
const TOPIC: &str = "fluxer.rtc.codec-negotiation.v1";

struct Rig {
    handle: VoiceHandle,
    control: FakeRoomControl,
    events: mpsc::Receiver<VoiceEvent>,
}

fn rig() -> Rig {
    let (room, control) = FakeRoom::new();
    let (sender, events) = mpsc::channel(64);
    let handle = VoiceSession::spawn(room, sender);
    Rig {
        handle,
        control,
        events,
    }
}

fn connect_to(url: &str) -> VoiceCommand {
    VoiceCommand::Connect {
        url: Url::parse(url).expect("test URL"),
        token: SecretString::from("token-one"),
        e2ee_key: None,
        max_bitrate: 64_000,
        stereo: false,
    }
}

fn connect() -> VoiceCommand {
    connect_to("wss://voice.example/livekit")
}

fn subscribe(identity: &str, source: TrackSource, subscribed: bool) -> VoiceCommand {
    VoiceCommand::SetSubscribed {
        identity: identity.to_owned(),
        source,
        subscribed,
    }
}

impl Rig {
    /// The next event, which must come. The codec capabilities reported after the first
    /// `Connected` are skipped (they are `tests/session_video.rs`'s business).
    async fn next(&mut self) -> VoiceEvent {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(60), self.events.recv())
                .await
                .expect("an event within a minute")
                .expect("the session is alive");
            if !matches!(event, VoiceEvent::CodecCapabilities { .. }) {
                return event;
            }
        }
    }

    /// Lets the session finish what it was sent and asserts that it reported nothing (but
    /// the codec capabilities).
    async fn quiet(&mut self) {
        settle().await;
        let event = loop {
            match self.events.try_recv().ok() {
                Some(VoiceEvent::CodecCapabilities { .. }) => {}
                other => break other,
            }
        };
        assert_eq!(event, None, "unexpected event");
    }

    /// A connected rig, with the `Connected` event and the codec capabilities that follow
    /// it consumed.
    async fn connected() -> Self {
        let mut rig = rig();
        rig.handle.send(connect());
        assert_eq!(rig.next().await, VoiceEvent::Connected);
        assert!(matches!(
            rig.events.recv().await,
            Some(VoiceEvent::CodecCapabilities { .. })
        ));
        rig
    }

    /// Alice publishes a microphone track `TR_alice`; the two events are consumed.
    async fn alice_publishes(&mut self) {
        self.control
            .publish_track(ALICE, "TR_alice", TrackSource::Microphone);
        assert_eq!(
            self.next().await,
            VoiceEvent::ParticipantJoined {
                identity: ALICE.to_owned()
            }
        );
        assert_eq!(
            self.next().await,
            VoiceEvent::TrackPublished {
                identity: ALICE.to_owned(),
                sid: "TR_alice".to_owned(),
                source: TrackSource::Microphone,
            }
        );
    }
}

/// Runs the session until it has nothing left to do (the paused clock only moves once every
/// task is idle).
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

fn drain(audio: &mut mpsc::Receiver<RemoteAudio>) -> Vec<RemoteAudio> {
    let mut frames = Vec::new();
    while let Ok(frame) = audio.try_recv() {
        frames.push(frame);
    }
    frames
}

fn mic_frame(value: i16) -> Vec<i16> {
    vec![value; FRAME_LEN]
}

#[tokio::test(start_paused = true)]
async fn connect_emits_connected_and_publishes_muted_mic() {
    let mut rig = rig();
    rig.handle.send(connect());

    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert_eq!(
        rig.control.calls(),
        [FakeCall::Connect {
            url: Url::parse("wss://voice.example/livekit").expect("test URL"),
            e2ee: false,
            max_bitrate: DEFAULT_MAX_BITRATE,
            stereo: false,
        }],
        "the endpoint keeps its path, and nothing else is asked of a fresh room"
    );
    assert_eq!(
        rig.control.last_token().expect("a token").expose_secret(),
        "token-one"
    );
    assert_eq!(rig.control.mic_muted(), Some(true), "published and muted");

    // Nothing reaches the room from a muted microphone.
    rig.handle.push_microphone(&mic_frame(7), 1);
    rig.quiet().await;
    assert_eq!(rig.control.mic_frames(), []);
}

#[tokio::test(start_paused = true)]
async fn connect_passes_the_e2ee_key_to_the_room() {
    let mut rig = rig();
    rig.handle.send(VoiceCommand::Connect {
        url: Url::parse("wss://voice.example/livekit").expect("test URL"),
        token: SecretString::from("token-one"),
        e2ee_key: Some(SecretString::from("shared-key")),
        max_bitrate: 64_000,
        stereo: false,
    });
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert!(matches!(
        rig.control.calls()[..],
        [FakeCall::Connect { e2ee: true, .. }]
    ));
}

#[tokio::test(start_paused = true)]
async fn connect_failure_reports_error() {
    let mut rig = rig();
    rig.control.fail_next_connect("signal refused");
    rig.handle.send(connect());

    assert_eq!(
        rig.next().await,
        VoiceEvent::ConnectFailed {
            error: "signal refused".to_owned()
        }
    );
    assert!(!rig.control.is_connected());
    rig.quiet().await;

    // The session is usable afterwards.
    rig.handle.send(connect());
    assert_eq!(rig.next().await, VoiceEvent::Connected);
}

/// How many times the session asked the room to start its audio device again (#931).
fn audio_device_restarts(control: &FakeRoomControl) -> usize {
    control
        .calls()
        .iter()
        .filter(|call| **call == FakeCall::RestartAudioDevice)
        .count()
}

/// #931: when no subscribed track delivers any more, the session starts the room's audio
/// device again, in the call, once per stall; never while a track delivers.
#[tokio::test(start_paused = true)]
async fn no_voice_delivered_restarts_the_audio_device_in_the_call() {
    let mut rig = Rig::connected().await;
    let mut audio = rig.handle.remote_audio();
    rig.alice_publishes().await;
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    rig.quiet().await;

    // Delivering for 8 s: no restart.
    for _ in 0..80 {
        assert_eq!(rig.control.play_tone(ALICE, "TR_alice", 440.0, 10), 10);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    drain(&mut audio);
    assert_eq!(audio_device_restarts(&rig.control), 0);

    // Nothing for 8 s (stalled after 5 s, checked every 2 s): one restart, and no second
    // one for the same stall.
    tokio::time::sleep(Duration::from_secs(8)).await;
    settle().await;
    assert_eq!(audio_device_restarts(&rig.control), 1);
    tokio::time::sleep(Duration::from_secs(10)).await;
    settle().await;
    assert_eq!(audio_device_restarts(&rig.control), 1);
    assert!(rig.control.is_connected(), "the call is not left");

    // It delivers again, then stops again: a new stall, a new restart.
    assert_eq!(rig.control.play_tone(ALICE, "TR_alice", 440.0, 10), 10);
    tokio::time::sleep(Duration::from_secs(1)).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    settle().await;
    assert_eq!(audio_device_restarts(&rig.control), 2);
}

/// #931: everyone silent or muted is no reason to start the audio device again. A silent
/// participant's track still delivers (WebRTC hands out silence every 10 ms); a muted one
/// is allowed to deliver nothing.
#[tokio::test(start_paused = true)]
async fn silent_or_muted_voices_do_not_restart_the_audio_device() {
    let mut rig = Rig::connected().await;
    let mut audio = rig.handle.remote_audio();
    rig.alice_publishes().await;
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    rig.quiet().await;

    // Alice says nothing for 30 s: her track delivers silence.
    for _ in 0..300 {
        for _ in 0..10 {
            rig.control.push_audio(
                ALICE,
                "TR_alice",
                Frame10ms {
                    samples: vec![0; FRAME_LEN],
                    channels: 1,
                },
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        drain(&mut audio);
    }
    assert_eq!(audio_device_restarts(&rig.control), 0, "silence");

    // Alice mutes: her track delivers nothing for a minute.
    rig.control.set_track_muted(ALICE, "TR_alice", true);
    settle().await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    settle().await;
    assert_eq!(audio_device_restarts(&rig.control), 0, "muted");
    assert!(rig.control.is_connected(), "the call is not left");
}

#[tokio::test(start_paused = true)]
async fn subscribe_unsubscribe_gates_audio() {
    let mut rig = Rig::connected().await;
    let mut audio = rig.handle.remote_audio();
    rig.alice_publishes().await;

    // Not subscribed: the room delivers nothing, and what arrives anyway is not passed on.
    assert_eq!(rig.control.play_tone(ALICE, "TR_alice", 440.0, 3), 0);
    rig.control
        .push_audio(ALICE, "TR_alice", tone_frame(440.0, 0));
    rig.quiet().await;
    assert_eq!(drain(&mut audio), []);

    // Subscribing resolves identity + source to the publication.
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    rig.quiet().await;
    assert!(rig.control.is_subscribed(ALICE, "TR_alice"));
    assert_eq!(rig.control.play_tone(ALICE, "TR_alice", 440.0, 3), 3);
    rig.quiet().await;
    let frames = drain(&mut audio);
    assert_eq!(frames.len(), 3);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame.identity, ALICE);
        assert_eq!(frame.channels, 1);
        assert_eq!(frame.samples, tone_frame(440.0, index).samples);
    }

    // Unsubscribing (deafen) stops receiving: the room is told, and frames still in flight
    // are not passed on.
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, false));
    rig.quiet().await;
    assert!(!rig.control.is_subscribed(ALICE, "TR_alice"));
    assert_eq!(
        rig.control.calls().last(),
        Some(&FakeCall::SetSubscribed {
            identity: ALICE.to_owned(),
            sid: "TR_alice".to_owned(),
            subscribed: false,
        })
    );
    assert_eq!(rig.control.play_tone(ALICE, "TR_alice", 440.0, 3), 0);
    rig.control
        .push_audio(ALICE, "TR_alice", tone_frame(440.0, 0));
    rig.quiet().await;
    assert_eq!(drain(&mut audio), []);
}

#[tokio::test(start_paused = true)]
async fn subscription_is_per_source_and_per_identity() {
    let mut rig = Rig::connected().await;
    rig.alice_publishes().await;
    rig.control
        .publish_track(ALICE, "TR_alice_screen", TrackSource::ScreenShareAudio);
    rig.control
        .publish_track(BOB, "TR_bob", TrackSource::Microphone);
    settle().await;

    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    settle().await;

    assert!(rig.control.is_subscribed(ALICE, "TR_alice"));
    assert!(!rig.control.is_subscribed(ALICE, "TR_alice_screen"));
    assert!(!rig.control.is_subscribed(BOB, "TR_bob"));
}

#[tokio::test(start_paused = true)]
async fn subscription_wanted_before_the_track_applies_when_it_is_published() {
    let rig = Rig::connected().await;
    let mut audio = rig.handle.remote_audio();
    rig.control.add_participant(ALICE);
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    settle().await;
    assert!(!rig.control.is_subscribed(ALICE, "TR_alice"));

    rig.control
        .publish_track(ALICE, "TR_alice", TrackSource::Microphone);
    settle().await;
    assert!(rig.control.is_subscribed(ALICE, "TR_alice"));
    assert_eq!(rig.control.play_tone(ALICE, "TR_alice", 440.0, 1), 1);
    settle().await;
    assert_eq!(drain(&mut audio).len(), 1);

    // Leaving forgets what was wanted for the participant.
    rig.control.remove_participant(ALICE);
    rig.control
        .publish_track(ALICE, "TR_alice_2", TrackSource::Microphone);
    settle().await;
    assert!(!rig.control.is_subscribed(ALICE, "TR_alice_2"));
}

#[tokio::test(start_paused = true)]
async fn reconnect_events_pass_through() {
    let mut rig = Rig::connected().await;

    rig.control.start_reconnect();
    assert_eq!(rig.next().await, VoiceEvent::Reconnecting);
    rig.control.finish_reconnect();
    assert_eq!(rig.next().await, VoiceEvent::Reconnected);
    assert!(rig.control.is_connected());

    // A full failure surfaces as `Disconnected`; the core decides what to do.
    rig.control
        .drop_connection(DisconnectReason::ConnectionLost);
    assert_eq!(
        rig.next().await,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ConnectionLost
        }
    );
    rig.quiet().await;

    // The session is idle again: a later disconnect has nothing to report.
    rig.handle.send(VoiceCommand::Disconnect);
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn room_events_pass_through() {
    let mut rig = Rig::connected().await;
    rig.alice_publishes().await;

    rig.control.set_track_muted(ALICE, "TR_alice", true);
    assert_eq!(
        rig.next().await,
        VoiceEvent::TrackMuted {
            identity: ALICE.to_owned(),
            sid: "TR_alice".to_owned(),
            muted: true,
        }
    );
    rig.control.set_active_speakers(&[ALICE]);
    assert_eq!(
        rig.next().await,
        VoiceEvent::ActiveSpeakers(vec![ALICE.to_owned()])
    );
    rig.control.set_e2ee_state(ALICE, false);
    assert_eq!(
        rig.next().await,
        VoiceEvent::E2eeState {
            identity: ALICE.to_owned(),
            ok: false,
        }
    );
    rig.control.unpublish_track(ALICE, "TR_alice");
    assert_eq!(
        rig.next().await,
        VoiceEvent::TrackUnpublished {
            identity: ALICE.to_owned(),
            sid: "TR_alice".to_owned(),
        }
    );
    rig.control.remove_participant(ALICE);
    assert_eq!(
        rig.next().await,
        VoiceEvent::ParticipantLeft {
            identity: ALICE.to_owned()
        }
    );
}

#[tokio::test(start_paused = true)]
async fn participants_already_in_the_room_are_reported_after_connected() {
    let mut rig = rig();
    rig.control
        .publish_track(ALICE, "TR_alice", TrackSource::Microphone);
    rig.handle.send(connect());

    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert_eq!(
        rig.next().await,
        VoiceEvent::ParticipantJoined {
            identity: ALICE.to_owned()
        }
    );
    assert_eq!(
        rig.next().await,
        VoiceEvent::TrackPublished {
            identity: ALICE.to_owned(),
            sid: "TR_alice".to_owned(),
            source: TrackSource::Microphone,
        }
    );
}

#[tokio::test(start_paused = true)]
async fn second_connect_swaps_room_silently() {
    let mut rig = Rig::connected().await;
    let mut audio = rig.handle.remote_audio();
    rig.alice_publishes().await;
    rig.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    settle().await;

    // A token refresh or a move: the core sends a second `Connect`.
    rig.handle.send(connect_to("wss://other.example/livekit"));

    // The only news is the new room: no `Disconnected` in between.
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert_eq!(
        rig.next().await,
        VoiceEvent::ParticipantJoined {
            identity: ALICE.to_owned()
        }
    );
    assert!(matches!(
        rig.next().await,
        VoiceEvent::TrackPublished { .. }
    ));
    rig.quiet().await;

    // The old room was left before the new one was joined.
    let calls = rig.control.calls();
    let left = calls
        .iter()
        .position(|call| *call == FakeCall::Disconnect)
        .expect("the old room was left");
    assert!(matches!(
        &calls[left + 1],
        FakeCall::Connect { url, .. } if url.as_str() == "wss://other.example/livekit"
    ));
    assert_eq!(
        calls
            .iter()
            .filter(|call| **call == FakeCall::Disconnect)
            .count(),
        1
    );

    // The microphone and the subscriptions are as they were, in the new room.
    assert_eq!(rig.control.mic_muted(), Some(false));
    assert!(rig.control.is_subscribed(ALICE, "TR_alice"));
    assert_eq!(rig.control.play_tone(ALICE, "TR_alice", 440.0, 2), 2);
    settle().await;
    assert_eq!(drain(&mut audio).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn failed_swap_reports_connect_failed_and_goes_idle() {
    let mut rig = Rig::connected().await;
    rig.control.fail_next_connect("no route");
    rig.handle.send(connect_to("wss://other.example/livekit"));

    assert_eq!(
        rig.next().await,
        VoiceEvent::ConnectFailed {
            error: "no route".to_owned()
        }
    );
    assert!(!rig.control.is_connected());
    rig.handle.send(VoiceCommand::Disconnect);
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn disconnect_is_idempotent() {
    let mut rig = rig();

    // Nothing to leave yet.
    rig.handle.send(VoiceCommand::Disconnect);
    rig.quiet().await;
    assert_eq!(rig.control.calls(), []);

    rig.handle.send(connect());
    assert_eq!(rig.next().await, VoiceEvent::Connected);

    rig.handle.send(VoiceCommand::Disconnect);
    rig.handle.send(VoiceCommand::Disconnect);
    assert_eq!(
        rig.next().await,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ClientInitiated
        }
    );
    rig.quiet().await;
    assert!(!rig.control.is_connected());
    assert_eq!(
        rig.control
            .calls()
            .iter()
            .filter(|call| **call == FakeCall::Disconnect)
            .count(),
        1
    );
}

/// `VoiceHandle::close` resolves only once the room is left: the runtime awaits it at
/// shutdown, so that the room's peer connections are closed before the tokio runtime can end
/// under the leave (dropped unclosed, libwebrtc called into their freed observers: SIGSEGV
/// in CI run 628).
#[tokio::test(start_paused = true)]
async fn close_returns_once_the_room_is_left() {
    let mut rig = Rig::connected().await;
    rig.control
        .set_disconnect_delay(Some(Duration::from_secs(2)));
    let started = Instant::now();

    rig.handle.close().await;

    assert!(started.elapsed() >= Duration::from_secs(2));
    assert!(!rig.control.is_connected());
    assert_eq!(rig.control.calls().last(), Some(&FakeCall::Disconnect));
    // The session has ended: its events close, a later command is dropped, and closing
    // again returns at once.
    assert_eq!(rig.events.recv().await, None);
    rig.handle.send(connect());
    let again = Instant::now();
    rig.handle.close().await;
    assert_eq!(again.elapsed(), Duration::ZERO);
    assert!(!rig.control.is_connected());
}

/// Closed while joining: the attempt is given up and `close` still returns (the join in
/// flight is dropped as it is, see `VoiceHandle::close`).
#[tokio::test(start_paused = true)]
async fn close_while_connecting_returns() {
    let mut rig = rig();
    rig.control.set_connect_delay(Some(Duration::from_secs(5)));
    rig.handle.send(connect());
    settle().await;

    rig.handle.close().await;

    assert_eq!(rig.events.recv().await, None);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(!rig.control.is_connected());
}

#[tokio::test(start_paused = true)]
async fn disconnect_while_connecting_cancels_the_attempt() {
    let mut rig = rig();
    rig.control.set_connect_delay(Some(Duration::from_secs(5)));
    rig.handle.send(connect());
    settle().await;
    rig.handle.send(VoiceCommand::Disconnect);

    assert_eq!(
        rig.next().await,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ClientInitiated
        }
    );
    // Well past the delay: the abandoned attempt never completes.
    tokio::time::sleep(Duration::from_secs(10)).await;
    rig.quiet().await;
    assert!(!rig.control.is_connected());
}

#[tokio::test(start_paused = true)]
async fn connect_while_connecting_replaces_the_attempt() {
    let mut rig = rig();
    rig.control.set_connect_delay(Some(Duration::from_secs(5)));
    rig.handle.send(connect());
    settle().await;
    rig.handle.send(connect_to("wss://other.example/livekit"));

    assert_eq!(rig.next().await, VoiceEvent::Connected);
    tokio::time::sleep(Duration::from_secs(10)).await;
    rig.quiet().await;
    let connects: Vec<String> = rig
        .control
        .calls()
        .iter()
        .filter_map(|call| match call {
            FakeCall::Connect { url, .. } => Some(url.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(
        connects,
        ["wss://voice.example/livekit", "wss://other.example/livekit"]
    );
}

#[tokio::test(start_paused = true)]
async fn commands_before_connected_are_queued_or_rejected() {
    let mut rig = rig();
    rig.control
        .publish_track(ALICE, "TR_alice", TrackSource::Microphone);

    // Idle: everything but `Connect` is rejected.
    rig.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    rig.handle
        .send(subscribe(BOB, TrackSource::Microphone, true));
    rig.handle.send(VoiceCommand::PublishData {
        topic: TOPIC.to_owned(),
        payload: b"early".to_vec(),
        reliable: true,
    });
    rig.quiet().await;
    assert_eq!(rig.control.calls(), []);

    // Connecting: the microphone state and the subscriptions are queued, data is rejected.
    rig.control.set_connect_delay(Some(Duration::from_secs(1)));
    rig.handle.send(connect());
    settle().await;
    rig.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    rig.handle.send(VoiceCommand::PublishData {
        topic: TOPIC.to_owned(),
        payload: b"during".to_vec(),
        reliable: true,
    });
    rig.quiet().await;
    assert!(matches!(
        rig.control.calls()[..],
        [FakeCall::Connect { .. }]
    ));

    assert_eq!(rig.next().await, VoiceEvent::Connected);
    settle().await;
    assert_eq!(rig.control.mic_muted(), Some(false));
    assert!(rig.control.is_subscribed(ALICE, "TR_alice"));
    assert!(!rig.control.is_subscribed(BOB, "TR_bob"));
    assert_eq!(rig.control.published_data(), []);
}

#[tokio::test(start_paused = true)]
async fn a_new_session_after_leaving_starts_muted_and_unsubscribed() {
    let mut rig = Rig::connected().await;
    rig.alice_publishes().await;
    rig.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    rig.handle.send(VoiceCommand::Disconnect);
    assert_eq!(
        rig.next().await,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ClientInitiated
        }
    );

    rig.handle.send(connect());
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    settle().await;
    assert_eq!(rig.control.mic_muted(), Some(true));
    assert!(!rig.control.is_subscribed(ALICE, "TR_alice"));
}

#[tokio::test(start_paused = true)]
async fn microphone_frames_reach_the_room_only_while_unmuted() {
    let mut rig = Rig::connected().await;

    rig.handle.send(VoiceCommand::SetMicrophoneMuted(false));
    settle().await;
    assert_eq!(rig.control.mic_muted(), Some(false));
    rig.handle.push_microphone(&mic_frame(1), 1);
    rig.handle.push_microphone(&vec![2; FRAME_LEN * 2], 2);
    // Not 10 ms, or not a channel count the room takes: dropped.
    rig.handle.push_microphone(&[3; 100], 1);
    rig.handle.push_microphone(&mic_frame(3), 0);
    settle().await;
    assert_eq!(
        rig.control.mic_frames(),
        [
            Frame10ms {
                samples: mic_frame(1),
                channels: 1
            },
            Frame10ms {
                samples: vec![2; FRAME_LEN * 2],
                channels: 2
            },
        ]
    );

    // Muting (deafen mutes too) tells the room and stops feeding it.
    rig.handle.send(VoiceCommand::SetMicrophoneMuted(true));
    settle().await;
    assert_eq!(rig.control.mic_muted(), Some(true));
    assert_eq!(
        rig.control.calls().last(),
        Some(&FakeCall::SetMicMuted(true))
    );
    rig.handle.push_microphone(&mic_frame(4), 1);
    settle().await;
    assert_eq!(rig.control.mic_frames().len(), 2);
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn rtt_reported_every_2s() {
    let mut rig = Rig::connected().await;
    let connected_at = Instant::now();

    // No measurement yet: nothing to report.
    tokio::time::sleep(Duration::from_secs(5)).await;
    rig.quiet().await;

    rig.control.set_rtt(Duration::from_millis(40));
    assert_eq!(rig.next().await, VoiceEvent::Rtt(Duration::from_millis(40)));
    let first = Instant::now();
    assert_eq!(
        (first - connected_at).as_millis() % 2000,
        0,
        "on the 2 s grid"
    );

    // The last measurement is reported again, 2 s later; a newer one replaces it.
    assert_eq!(rig.next().await, VoiceEvent::Rtt(Duration::from_millis(40)));
    assert_eq!(Instant::now() - first, Duration::from_secs(2));
    rig.control.set_rtt(Duration::from_millis(55));
    rig.control.set_rtt(Duration::from_millis(60));
    assert_eq!(rig.next().await, VoiceEvent::Rtt(Duration::from_millis(60)));
    assert_eq!(Instant::now() - first, Duration::from_secs(4));

    // Only while connected.
    rig.handle.send(VoiceCommand::Disconnect);
    assert_eq!(
        rig.next().await,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ClientInitiated
        }
    );
    tokio::time::sleep(Duration::from_secs(10)).await;
    rig.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn data_messages_round_trip() {
    let mut rig = Rig::connected().await;
    rig.control.add_participant(ALICE);
    assert!(matches!(
        rig.next().await,
        VoiceEvent::ParticipantJoined { .. }
    ));

    rig.handle.send(VoiceCommand::PublishData {
        topic: TOPIC.to_owned(),
        payload: br#"{"op":1}"#.to_vec(),
        reliable: true,
    });
    rig.handle.send(VoiceCommand::PublishData {
        topic: "other".to_owned(),
        payload: vec![0, 255],
        reliable: false,
    });
    settle().await;
    assert_eq!(
        rig.control.published_data(),
        [
            (TOPIC.to_owned(), br#"{"op":1}"#.to_vec(), true),
            ("other".to_owned(), vec![0, 255], false),
        ]
    );

    rig.control.send_data(ALICE, TOPIC, br#"{"op":1,"d":{}}"#);
    assert_eq!(
        rig.next().await,
        VoiceEvent::Data {
            identity: ALICE.to_owned(),
            topic: TOPIC.to_owned(),
            payload: br#"{"op":1,"d":{}}"#.to_vec(),
        }
    );
}

#[tokio::test(start_paused = true)]
async fn remote_audio_goes_to_the_latest_receiver() {
    let mut rig = Rig::connected().await;
    rig.alice_publishes().await;
    rig.handle
        .send(subscribe(ALICE, TrackSource::Microphone, true));
    let mut first = rig.handle.remote_audio();
    let mut second = rig.handle.remote_audio();
    settle().await;

    assert_eq!(rig.control.play_tone(ALICE, "TR_alice", 440.0, 1), 1);
    settle().await;
    assert_eq!(drain(&mut second).len(), 1);
    assert_eq!(first.recv().await, None, "replaced, so closed");
}

#[tokio::test(start_paused = true)]
async fn dropping_the_handle_leaves_the_room() {
    let rig = Rig::connected().await;
    let Rig {
        handle,
        control,
        mut events,
    } = rig;

    drop(handle);
    settle().await;

    assert!(!control.is_connected());
    assert_eq!(control.calls().last(), Some(&FakeCall::Disconnect));
    assert_eq!(events.recv().await, None, "the session ended");
}

#[tokio::test(start_paused = true)]
async fn dropping_the_event_receiver_ends_the_session() {
    let rig = Rig::connected().await;
    let Rig {
        handle,
        control,
        events,
    } = rig;

    drop(events);
    control.start_reconnect();
    settle().await;

    assert!(!control.is_connected());
    // The handle outlives the session without panicking.
    handle.send(connect());
    handle.push_microphone(&mic_frame(1), 1);
    settle().await;
    assert!(!control.is_connected());
}

#[test]
fn commands_and_room_options_do_not_print_secrets() {
    let options = flaxative_voice::RoomOptions {
        e2ee_key: Some(SecretString::from("shared-key")),
        max_bitrate: DEFAULT_MAX_BITRATE,
        stereo: false,
    };
    assert!(!format!("{options:?}").contains("shared-key"));
}

/// The `SetMicBitrate`s the room was asked for.
fn mic_bitrate_calls(control: &FakeRoomControl) -> Vec<u32> {
    control
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            FakeCall::SetMicBitrate(bits) => Some(bits),
            _ => None,
        })
        .collect()
}

fn connects(control: &FakeRoomControl) -> usize {
    control
        .calls()
        .iter()
        .filter(|call| matches!(call, FakeCall::Connect { .. }))
        .count()
}

/// #1561: the room is joined at the channel's bitrate, and a new one is applied to the
/// published microphone in place, without joining or publishing again.
#[tokio::test(start_paused = true)]
async fn the_microphone_bitrate_changes_in_place() {
    let mut rig = rig();
    rig.handle.send(VoiceCommand::Connect {
        url: Url::parse("wss://voice.example/livekit").expect("test URL"),
        token: SecretString::from("token-one"),
        e2ee_key: None,
        max_bitrate: 96_000,
        stereo: false,
    });
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert_eq!(rig.control.mic_bitrate(), Some(96_000));
    assert!(matches!(
        rig.control.calls()[0],
        FakeCall::Connect {
            max_bitrate: 96_000,
            ..
        }
    ));

    rig.handle.send(VoiceCommand::SetMicrophoneBitrate(32_000));
    rig.quiet().await;
    assert_eq!(rig.control.mic_bitrate(), Some(32_000));
    // The same again asks nothing of the room.
    rig.handle.send(VoiceCommand::SetMicrophoneBitrate(32_000));
    rig.quiet().await;
    assert_eq!(mic_bitrate_calls(&rig.control), [32_000]);
    assert_eq!(connects(&rig.control), 1);

    // A full reconnect publishes the microphone with the join's options: the channel's
    // bitrate is applied again.
    rig.control.start_reconnect();
    assert_eq!(rig.next().await, VoiceEvent::Reconnecting);
    rig.control.finish_full_reconnect();
    assert_eq!(rig.next().await, VoiceEvent::Reconnected);
    rig.quiet().await;
    assert_eq!(rig.control.mic_bitrate(), Some(32_000));
    assert_eq!(mic_bitrate_calls(&rig.control), [32_000, 32_000]);
    assert_eq!(connects(&rig.control), 1);
}

/// #1561: a bitrate that arrives while the room is being joined is applied once it is.
#[tokio::test(start_paused = true)]
async fn a_microphone_bitrate_asked_while_joining_is_applied_once_joined() {
    let mut rig = rig();
    rig.control.set_connect_delay(Some(Duration::from_secs(1)));
    rig.handle.send(connect());
    settle().await;
    rig.handle.send(VoiceCommand::SetMicrophoneBitrate(128_000));
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    rig.quiet().await;
    assert_eq!(rig.control.mic_bitrate(), Some(128_000));
    assert_eq!(mic_bitrate_calls(&rig.control), [128_000]);

    // Without a room there is nothing to change; the next room is joined with the
    // bitrate its `Connect` carries.
    rig.handle.send(VoiceCommand::Disconnect);
    assert!(matches!(rig.next().await, VoiceEvent::Disconnected { .. }));
    rig.handle.send(VoiceCommand::SetMicrophoneBitrate(24_000));
    rig.quiet().await;
    assert_eq!(mic_bitrate_calls(&rig.control), [128_000]);
    rig.control.set_connect_delay(None);
    rig.handle.send(connect());
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert_eq!(rig.control.mic_bitrate(), Some(64_000));
}

/// The `SetMicStereo`s the room was asked for.
fn mic_stereo_calls(control: &FakeRoomControl) -> Vec<bool> {
    control
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            FakeCall::SetMicStereo(stereo) => Some(stereo),
            _ => None,
        })
        .collect()
}

/// #1562: the room is joined with the microphone in two channels when asked, publishes it
/// again in the other count when that changes (keeping its mute), and a count asked while
/// joining is applied once joined.
#[tokio::test(start_paused = true)]
async fn the_microphone_is_published_again_in_the_channel_count_asked() {
    let mut rig = rig();
    rig.handle.send(VoiceCommand::Connect {
        url: Url::parse("wss://voice.example/livekit").expect("test URL"),
        token: SecretString::from("token-one"),
        e2ee_key: None,
        max_bitrate: 96_000,
        stereo: true,
    });
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    assert_eq!(rig.control.mic_stereo(), Some(true));
    assert!(matches!(
        rig.control.calls()[0],
        FakeCall::Connect { stereo: true, .. }
    ));
    rig.handle.send(VoiceCommand::SetMicrophoneMuted(false));

    rig.handle.send(VoiceCommand::SetMicrophoneStereo(false));
    rig.quiet().await;
    assert_eq!(rig.control.mic_stereo(), Some(false));
    // The same again asks nothing of the room.
    rig.handle.send(VoiceCommand::SetMicrophoneStereo(false));
    rig.quiet().await;
    assert_eq!(mic_stereo_calls(&rig.control), [false]);
    assert_eq!(rig.control.mic_muted(), Some(false));
    assert_eq!(connects(&rig.control), 1);

    // A new bitrate, then stereo: a full reconnect publishes the microphone with what its
    // last publication carried, and nothing needs to be applied again.
    rig.handle.send(VoiceCommand::SetMicrophoneBitrate(128_000));
    rig.handle.send(VoiceCommand::SetMicrophoneStereo(true));
    rig.quiet().await;
    rig.control.start_reconnect();
    assert_eq!(rig.next().await, VoiceEvent::Reconnecting);
    rig.control.finish_full_reconnect();
    assert_eq!(rig.next().await, VoiceEvent::Reconnected);
    rig.quiet().await;
    assert_eq!(mic_bitrate_calls(&rig.control), [128_000]);
    assert_eq!(mic_stereo_calls(&rig.control), [false, true]);

    // While joining another room: kept for it, then applied.
    rig.control.set_connect_delay(Some(Duration::from_secs(1)));
    rig.handle.send(connect());
    settle().await;
    rig.handle.send(VoiceCommand::SetMicrophoneStereo(true));
    assert_eq!(rig.next().await, VoiceEvent::Connected);
    rig.quiet().await;
    assert_eq!(rig.control.mic_stereo(), Some(true));
    assert_eq!(mic_stereo_calls(&rig.control), [false, true, true]);
}
