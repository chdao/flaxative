//! Screen-share acceptance (Screen share plan, Task 31): one session of the whole client, end
//! to end, on the in-process `DevServer` playing `fixtures/scenarios/screenshare.toml`, with
//! the scripted `FakeRoom` in place of LiveKit, the virtual `NullHost` in place of the sound
//! card and the fake capture backends (a test pattern and a tone) in place of the screen.
//!
//! login → join → go live (fake capture) → op 4 sequence and publication → preview upload →
//! a viewer joins and leaves (viewer count) → change the quality live → stop; then watch the
//! fake streamer → frames on the bus → stream volume → stop watching (the sharer's viewer
//! count goes up and down); then go live again and lose STREAM mid-share → the share stops.
//! Every step is asserted on the published snapshots (the selectors the views render), on
//! the fake room and capture, on the devserver's view of the streams and on the op 4s the
//! client sent (`--record`).
//!
//! What this cannot cover (a real capture source, a real LiveKit server, an Electron peer,
//! the live instance) is in `docs/acceptance/screenshare.md`.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use flaxative::{AppSnapshot, CaptureBackend, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::{NullControl, NullHost};
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::selectors::{StreamRow, is_streaming, spectators, streams_in_channel};
use flaxative_core::voice::stream::{GoLive, can_stream, stream_gain};
use flaxative_core::voice::{
    ScreenshareResolution, SourceChoice, StreamingMode, TrackSource, VoiceConnection,
    VoiceSettingChange,
};
use flaxative_core::{ApiResult, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_video::VideoKey;
use flaxative_video::pattern::read_counter;
use flaxative_voice::{FakeRoom, FakeRoomControl};
use fluxer_devserver::VoiceStep;
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use serde_json::Value;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/screenshare_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where ada streams and grace and hedy watch her.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The signed-in user.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// ada, streaming in Hangout on the connection `amber-kestrel`.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ADA_CONNECTION: &str = "amber-kestrel";
const ADA_IDENTITY: &str = "user_1554240000000000002_amber-kestrel";
const ADA_SCREEN: &str = "TR_ada_screen";
const ADA_SCREEN_AUDIO: &str = "TR_ada_screen_audio";
/// relay, the guild's owner, who joins Hangout with the scenario's `relay-joins`.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// grace and hedy, who watch ada in READY.
const ADA_VIEWERS_IN_READY: usize = 2;
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    audio: NullControl,
    capture: FakeCaptureControl,
    record_dir: PathBuf,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let record_dir = dir.path().join("record");
        let (room, room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let backend = VoiceBackend::paced_null(room, host, audio.clone());
        let capture = FakeCaptureControl::new();
        let config = Config {
            devserver: Some("screenshare".to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let (events, applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(backend)
                .with_capture_backend(CaptureBackend::fake(capture.clone()))
                .start();
        Self {
            events,
            applied,
            handle,
            room: room_control,
            audio,
            capture,
            record_dir,
            _dir: dir,
        }
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// Waits for an applied event that `matches`; the ones before it are passed over.
    async fn applied(&mut self, what: &str, matches: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
        tokio::time::timeout(STEP, async {
            loop {
                let event = self.applied.recv().await.expect("the runtime is running");
                if matches(&event) {
                    return event;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
    }

    /// Forgets the events applied so far (the queue drops events once it is full).
    fn drain_applied(&mut self) {
        while self.applied.try_recv().is_ok() {}
    }

    /// Every op 4 the client sent so far, in order.
    fn op4s(&self) -> Vec<Value> {
        sent_op4s(&self.record_dir)
    }

    fn script(&self) -> fluxer_devserver::VoiceScript {
        self.handle.voice_script().expect("a devserver")
    }

    /// How many connections the devserver counts as watching the stream of `user`.
    fn server_viewers(&self, user: Snowflake) -> Option<usize> {
        self.script()
            .streams()
            .into_iter()
            .find(|stream| stream.user_id == user)
            .map(|stream| stream.viewers)
    }

    /// Opens the picker, shares the first fake screen and waits until the room confirmed
    /// the publication.
    async fn go_live(&self) -> AppSnapshot {
        self.act(UserAction::OpenScreenSharePicker { switch: false })
            .await;
        self.wait_for("the in-app picker is open and lists the sources", |app| {
            app.voice.streams.outgoing == GoLive::Picking { switch: false }
                && app.voice.streams.capture_sources.is_some()
        })
        .await;
        self.act(UserAction::StartScreenShare(SourceChoice::Source(
            "screen:0".to_owned(),
        )))
        .await;
        self.wait_for("the share is published", live).await
    }

    /// Plays ada's stream tone for 100 ms; the peak of what the loudspeaker played.
    async fn ada_stream_peak(&self) -> f32 {
        self.room
            .play_screen_audio(ADA_IDENTITY, ADA_SCREEN_AUDIO, 440.0, 10);
        tokio::time::sleep(Duration::from_millis(600)).await;
        peak(&self.audio.take_output())
    }
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

fn connected(app: &App) -> bool {
    matches!(app.voice.connection, VoiceConnection::Connected { .. })
}

fn live(app: &App) -> bool {
    app.voice.streams.outgoing.is_published()
}

fn idle(app: &App) -> bool {
    app.voice.streams.outgoing == GoLive::Idle
}

/// This client's own row among Hangout's streams.
fn own_stream(app: &App) -> Option<StreamRow> {
    streams_in_channel(app, HANGOUT)
        .into_iter()
        .find(|row| row.own)
}

fn ada_key() -> StreamKey {
    StreamKey::new(Some(GUILD), Some(HANGOUT), ADA_CONNECTION)
}

/// Every op 4 the client sent, from a `--record` directory, in order.
fn sent_op4s(record_dir: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(record_dir.join("gateway.jsonl")) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["dir"] == "send" && line["frame"]["op"] == 4)
        .map(|line| line["frame"]["d"].clone())
        .collect()
}

fn lists_key(op4: &Value, key: &str) -> bool {
    op4["viewer_stream_keys"]
        .as_array()
        .is_some_and(|keys| keys.iter().any(|listed| listed.as_str() == Some(key)))
}

fn peak(samples: &[i16]) -> f32 {
    samples
        .iter()
        .map(|sample| f32::from(*sample).abs())
        .fold(0.0, f32::max)
}

/// Polls `condition` (something outside the store) until it holds.
async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)] // One session, in order, as the acceptance list reads.
async fn screenshare_session_end_to_end() {
    let mut rig = Rig::start();

    // ---- Login and join ------------------------------------------------------------------
    let ready = rig
        .wait_for("login, READY and ada LIVE", |app| {
            logged_in(app) && is_streaming(app, ADA)
        })
        .await;
    assert!(
        can_stream(&ready).is_err(),
        "nobody may go live outside a voice channel"
    );
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    let joined = rig.wait_for("connected to Hangout", connected).await;
    assert!(can_stream(&joined).is_ok(), "Hangout allows STREAM");
    let connection_id = joined
        .voice
        .connection
        .connection_id()
        .expect("a connection id")
        .to_owned();
    let own_key = StreamKey::new(Some(GUILD), Some(HANGOUT), &connection_id).to_string();

    // ---- Go live: publication, then op 4 ----------------------------------------------------
    rig.drain_applied();
    let streaming = rig.go_live().await;
    let screen = rig
        .room
        .screen()
        .expect("the share is published in the room");
    assert!(screen.audio_sid.is_some(), "with its sound (the default)");
    let GoLive::Live {
        video_sid, codec, ..
    } = &streaming.voice.streams.outgoing
    else {
        panic!("live: {:?}", streaming.voice.streams.outgoing);
    };
    assert_eq!(video_sid.as_deref(), Some(screen.video_sid.as_str()));
    assert_eq!(*codec, screen.codec, "the store knows the room's codec");
    assert!(rig.capture.is_running(), "the capture runs");
    assert!(rig.capture.audio_running(), "and the stream audio");
    assert_eq!(
        rig.capture.excluded_pid(),
        Some(std::process::id()),
        "the client's own sound is left out of the stream audio"
    );

    // `self_stream: true` only after the publication, then the own key; the server agrees.
    poll("an op 4 lists the own key", || {
        rig.op4s().iter().any(|op4| lists_key(op4, &own_key))
    })
    .await;
    let op4s = rig.op4s();
    let first_streaming = op4s
        .iter()
        .position(|op4| op4["self_stream"] == true)
        .expect("an op 4 with self_stream: true");
    assert!(
        op4s[first_streaming..]
            .iter()
            .all(|op4| op4["self_stream"] == true),
        "every later op 4 says streaming"
    );
    let first_keyed = op4s
        .iter()
        .position(|op4| lists_key(op4, &own_key))
        .expect("the own key");
    assert!(
        first_streaming <= first_keyed,
        "self_stream first, then the own key"
    );
    poll("the devserver lists the own stream", || {
        rig.server_viewers(CHARLIE).is_some()
    })
    .await;
    let snapshot = rig
        .wait_for("the own stream is LIVE in the sidebar", |app| {
            own_stream(app).is_some() && is_streaming(app, CHARLIE)
        })
        .await;
    let own = own_stream(&snapshot).expect("the own row");
    assert!(own.viewers.is_empty(), "nobody watches yet");

    // The own tile shows the capture, and the room gets frames.
    let bus = rig.handle.frame_bus();
    poll("the own tile has a frame", || {
        bus.get(&VideoKey::LocalCapture).is_some()
    })
    .await;
    poll("frames reach the room", || {
        !rig.room.video_frames().is_empty()
    })
    .await;
    let (_, local) = bus.get(&VideoKey::LocalCapture).expect("a frame");
    assert!(read_counter(&local).is_some(), "the fake's test pattern");

    // ---- Preview upload --------------------------------------------------------------------
    rig.applied("the own preview is uploaded", |event| {
        matches!(event, CoreEvent::Api(ApiResult::StreamPreviewUploaded))
    })
    .await;

    // ---- A viewer joins and leaves ---------------------------------------------------------
    let script = rig.script();
    script.trigger("relay-joins").expect("relay joins Hangout");
    script
        .run(&VoiceStep::ViewerJoin {
            user_id: RELAY,
            connection_id: None,
            streamer_id: CHARLIE,
            streamer_connection_id: None,
        })
        .expect("relay watches the own stream");
    let watched = rig
        .wait_for("relay is counted as a viewer", |app| {
            own_stream(app).is_some_and(|row| row.viewers == [RELAY])
        })
        .await;
    let key = StreamKey::new(Some(GUILD), Some(HANGOUT), &connection_id);
    let spectators_now = spectators(&watched, &key);
    assert_eq!(spectators_now.len(), 1, "{spectators_now:?}");
    assert_eq!(spectators_now[0].user_id, RELAY);
    assert_eq!(rig.server_viewers(CHARLIE), Some(1));
    assert!(live(&watched), "a viewer joining does not break the share");
    script
        .run(&VoiceStep::ViewerLeave {
            user_id: RELAY,
            connection_id: None,
            streamer_id: CHARLIE,
            streamer_connection_id: None,
        })
        .expect("relay stops watching");
    rig.wait_for("the viewer count is back to zero", |app| {
        own_stream(app).is_some_and(|row| row.viewers.is_empty())
    })
    .await;

    // ---- Change the quality live: 480p at 15 fps ---------------------------------------------
    let published_sid = screen.video_sid.clone();
    for change in [
        VoiceSettingChange::StreamingMode(StreamingMode::Custom),
        VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::Low480p),
        VoiceSettingChange::VideoFrameRate(15),
    ] {
        rig.act(UserAction::SetVoiceSetting(change)).await;
    }
    poll("the capture runs at 15 fps", || {
        rig.capture.target().is_some_and(|target| target.fps == 15)
    })
    .await;
    let target = rig.capture.target().expect("a capture target");
    assert!(target.max_height <= 480, "{target:?}");
    poll("the encoder runs at 15 fps", || {
        rig.room
            .screen()
            .is_some_and(|screen| screen.params.fps == 15 && screen.params.height <= 480)
    })
    .await;
    assert_eq!(
        rig.room.screen().map(|screen| screen.video_sid),
        Some(published_sid),
        "changed in place, not republished"
    );
    assert!(rig.capture.is_running());

    // ---- Stop --------------------------------------------------------------------------------
    rig.act(UserAction::StopScreenShare).await;
    rig.wait_for("the share is over", idle).await;
    // The LIVE row follows the server's echo of the op 4.
    rig.wait_for("no LIVE row any more", |app| {
        own_stream(app).is_none() && !is_streaming(app, CHARLIE)
    })
    .await;
    poll("the share is unpublished", || rig.room.screen().is_none()).await;
    poll("the capture stopped", || {
        !rig.capture.is_running() && !rig.capture.audio_running()
    })
    .await;
    poll("the own tile is gone", || {
        bus.get(&VideoKey::LocalCapture).is_none()
    })
    .await;
    poll("the devserver no longer lists the own stream", || {
        rig.server_viewers(CHARLIE).is_none()
    })
    .await;
    // `self_stream: false` first, then (after the unpublication) the own key leaves.
    poll("an op 4 without the own key", || {
        rig.op4s()
            .last()
            .is_some_and(|op4| !lists_key(op4, &own_key))
    })
    .await;
    let last = rig.op4s().pop().expect("op 4s");
    assert_eq!(last["self_stream"], false, "{last}");

    // ---- Watch ada ---------------------------------------------------------------------------
    rig.room.add_participant(ADA_IDENTITY);
    rig.room
        .publish_track(ADA_IDENTITY, ADA_SCREEN, TrackSource::ScreenShare);
    rig.room.publish_track(
        ADA_IDENTITY,
        ADA_SCREEN_AUDIO,
        TrackSource::ScreenShareAudio,
    );
    assert_eq!(rig.server_viewers(ADA), Some(ADA_VIEWERS_IN_READY));
    rig.act(UserAction::WatchStream(ada_key())).await;
    let watching = rig
        .wait_for("watching ada", |app| {
            app.voice.streams.is_watching(&ada_key())
        })
        .await;
    let ada_row = streams_in_channel(&watching, HANGOUT)
        .into_iter()
        .find(|row| row.user_id == ADA)
        .expect("ada's row");
    assert!(ada_row.watching);
    poll("ada's screen and sound are subscribed", || {
        rig.room.is_subscribed(ADA_IDENTITY, ADA_SCREEN)
            && rig.room.is_subscribed(ADA_IDENTITY, ADA_SCREEN_AUDIO)
    })
    .await;
    poll("ada's viewer count went up", || {
        rig.server_viewers(ADA) == Some(ADA_VIEWERS_IN_READY + 1)
    })
    .await;
    assert!(
        rig.op4s()
            .last()
            .is_some_and(|op4| lists_key(op4, &ada_key().to_string())),
        "the watch went out in an op 4"
    );

    // Frames on the bus.
    let ada_video = VideoKey::Remote {
        sid: ADA_SCREEN.to_owned(),
    };
    rig.room.play_video(ADA_IDENTITY, ADA_SCREEN, 640, 360, 3);
    poll("ada's frames are on the bus", || {
        bus.get(&ada_video).is_some()
    })
    .await;
    let (_, frame) = bus.get(&ada_video).expect("a frame");
    assert_eq!((frame.width, frame.height), (640, 360));
    assert!(read_counter(&frame).is_some(), "the test pattern");

    // Stream volume: ada's microphone volume is not her stream's.
    rig.act(UserAction::SetUserVolume {
        user_id: ADA,
        percent: 0,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    rig.audio.take_output();
    let full = rig.ada_stream_peak().await;
    assert!(full > 4000.0, "the stream is heard: peak {full}");
    rig.act(UserAction::SetStreamVolume {
        key: ada_key(),
        percent: 50,
    })
    .await;
    rig.wait_for("the stream volume is stored", |app| {
        app.voice.streams.audio_prefs.volume(&ada_key()) == 50
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    rig.audio.take_output();
    let half = rig.ada_stream_peak().await;
    let expected = stream_gain(50, false, 100) / stream_gain(100, false, 100);
    assert!(
        (half / full - expected).abs() < 0.05,
        "{half} of {full}, expected a ratio of {expected}"
    );

    // Stop watching ends the picture and the sound, and the count goes down.
    rig.act(UserAction::StopWatching(ada_key())).await;
    rig.wait_for("no longer watching ada", |app| {
        !app.voice.streams.is_watching(&ada_key())
    })
    .await;
    poll("ada's frames are gone from the bus", || {
        bus.get(&ada_video).is_none()
    })
    .await;
    poll("ada's screen and sound are unsubscribed", || {
        !rig.room.is_subscribed(ADA_IDENTITY, ADA_SCREEN)
            && !rig.room.is_subscribed(ADA_IDENTITY, ADA_SCREEN_AUDIO)
    })
    .await;
    poll("ada's viewer count went down", || {
        rig.server_viewers(ADA) == Some(ADA_VIEWERS_IN_READY)
    })
    .await;
    // The viewer-leave chime plays for this client; let it end first.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    rig.audio.take_output();
    let after = rig.ada_stream_peak().await;
    assert!(after < 1.0, "ada's stream is no longer heard: peak {after}");

    // ---- STREAM revoked mid-share --------------------------------------------------------------
    rig.drain_applied();
    rig.go_live().await;
    poll("the devserver lists the own stream again", || {
        rig.server_viewers(CHARLIE).is_some()
    })
    .await;
    rig.script()
        .trigger("hangout-loses-stream")
        .expect("Hangout loses STREAM");
    let revoked = rig.wait_for("the share stopped", idle).await;
    assert!(
        can_stream(&revoked).is_err(),
        "no STREAM in Hangout any more"
    );
    assert!(
        connected(&revoked),
        "the voice connection stays: only the share ends"
    );
    rig.wait_for("no LIVE row any more", |app| !is_streaming(app, CHARLIE))
        .await;
    poll("the share is unpublished", || rig.room.screen().is_none()).await;
    poll("the capture stopped", || {
        !rig.capture.is_running() && !rig.capture.audio_running()
    })
    .await;
    poll("the devserver no longer lists the own stream", || {
        rig.server_viewers(CHARLIE).is_none()
    })
    .await;
    poll("an op 4 without the own key", || {
        rig.op4s()
            .last()
            .is_some_and(|op4| !lists_key(op4, &own_key))
    })
    .await;
    let last = rig.op4s().pop().expect("op 4s");
    assert_ne!(last["self_stream"], true, "{last}");

    rig.handle.shutdown().await;
}
