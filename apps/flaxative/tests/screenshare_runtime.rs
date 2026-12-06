//! The screen-share runtime (Screen share 21) against an in-process `DevServer` playing
//! `fixtures/scenarios/screenshare.toml`, with the scripted `FakeRoom`, the virtual
//! `NullHost` and the fake capture backends (a test pattern and a tone). No display, no
//! capture source, no sound card, no LiveKit server.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use flaxative::debug_info::MediaInfo;
use flaxative::{AppSnapshot, CaptureBackend, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::{NullControl, NullHost};
use flaxative_capture::EndReason;
use flaxative_capture::fake::{FakeCaptureControl, FakeScreenCapturer};
use flaxative_core::shell::notif_prefs::sound_volume;
use flaxative_core::shell::{NotificationPrefsAction, NotificationSound, ShellAction};
use flaxative_core::voice::stream::{GoLive, REPUBLISH_GRACE, stream_gain};
use flaxative_core::voice::{
    RefusalModal, SourceChoice, TrackSource, VoiceConnection, voice_refusal,
};
use flaxative_core::{ApiResult, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_video::VideoKey;
use flaxative_video::pattern::read_counter;
use flaxative_voice::{FakeCall, FakeRoom, FakeRoomControl, Room};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use serde_json::Value;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/screenshare_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where ada streams.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// ada, streaming in Hangout on the connection `amber-kestrel`.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ADA_CONNECTION: &str = "amber-kestrel";
const ADA_IDENTITY: &str = "user_1554240000000000002_amber-kestrel";
const ADA_SCREEN: &str = "TR_ada_screen";
const ADA_SCREEN_AUDIO: &str = "TR_ada_screen_audio";
/// The demo account's token (`fixtures/rest/login_ok.json`).
const DEMO_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    audio: NullControl,
    capture: FakeCaptureControl,
    _dir: tempfile::TempDir,
}

fn start(record: Option<PathBuf>) -> Rig {
    let capture = FakeCaptureControl::new();
    let backend = CaptureBackend::fake(capture.clone());
    start_with(record, capture, backend)
}

/// [`start`] with `backend` for the capture (`capture` scripts its fake parts).
fn start_with(
    record: Option<PathBuf>,
    capture: FakeCaptureControl,
    backend: CaptureBackend,
) -> Rig {
    let (room, room_control) = FakeRoom::new();
    start_on(record, capture, backend, room, room_control)
}

/// [`start_with`] on `room`, scripted by `room_control`.
fn start_on(
    record: Option<PathBuf>,
    capture: FakeCaptureControl,
    backend: CaptureBackend,
    room: FakeRoom,
    room_control: FakeRoomControl,
) -> Rig {
    let dir = tempfile::tempdir().expect("temp dir");
    let (host, audio) = NullHost::new();
    let voice = VoiceBackend::paced_null(room, host, audio.clone());
    let config = Config {
        devserver: Some("screenshare".to_owned()),
        record,
        ..Config::default()
    };
    let (events, applied, handle) = Runtime::new(config, Paths::under(&dir.path().join("home")))
        .with_voice_backend(voice)
        .with_capture_backend(backend)
        .start();
    Rig {
        events,
        applied,
        handle,
        room: room_control,
        audio,
        capture,
        _dir: dir,
    }
}

async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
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

/// Waits for an applied event that `matches`.
async fn applied(rig: &mut Rig, what: &str, matches: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
    tokio::time::timeout(STEP, async {
        loop {
            let event = rig.applied.recv().await.expect("the runtime is running");
            if matches(&event) {
                return event;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
}

async fn send(rig: &Rig, action: UserAction) {
    rig.events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

fn connected(app: &App) -> bool {
    matches!(app.voice.connection, VoiceConnection::Connected { .. })
}

fn live(app: &App) -> bool {
    matches!(
        app.voice.streams.outgoing,
        GoLive::Live {
            video_sid: Some(_),
            ..
        }
    )
}

/// Logs in and joins Hangout; returns once the room is joined.
async fn join_hangout(rig: &mut Rig) {
    wait_for(&rig.handle, "login and READY", logged_in).await;
    send(
        rig,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    )
    .await;
    wait_for(&rig.handle, "connected to Hangout", connected).await;
}

/// Opens the picker, shares the first fake screen and waits until the share is published.
async fn go_live(rig: &mut Rig) {
    send(rig, UserAction::OpenScreenSharePicker { switch: false }).await;
    wait_for(&rig.handle, "the sources are listed", |app| {
        app.voice.streams.capture_sources.is_some()
    })
    .await;
    send(
        rig,
        UserAction::StartScreenShare(SourceChoice::Source("screen:0".to_owned())),
    )
    .await;
    wait_for(&rig.handle, "the share is published", live).await;
}

/// ada's screen share and its sound are in the room.
fn ada_streams(rig: &Rig) {
    rig.room.add_participant(ADA_IDENTITY);
    rig.room
        .publish_track(ADA_IDENTITY, ADA_SCREEN, TrackSource::ScreenShare);
    rig.room.publish_track(
        ADA_IDENTITY,
        ADA_SCREEN_AUDIO,
        TrackSource::ScreenShareAudio,
    );
}

fn ada_key() -> StreamKey {
    StreamKey::new(Some(GUILD), Some(HANGOUT), ADA_CONNECTION)
}

/// Every op 4 the client sent, from a `--record` directory, in order.
fn sent_op4s(record_dir: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(record_dir.join("gateway.jsonl")).expect("gateway.jsonl");
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["dir"] == "send" && line["frame"]["op"] == 4)
        .map(|line| line["frame"]["d"].clone())
        .collect()
}

fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        for entry in std::fs::read_dir(&next).expect("read the record directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("read a recorded file");
                files.push((path, bytes));
            }
        }
    }
    files
}

fn peak(samples: &[i16]) -> f32 {
    samples
        .iter()
        .map(|sample| f32::from(*sample).abs())
        .fold(0.0, f32::max)
}

/// Switches the bundled sounds off ("Disable all notification sounds"): the chimes of
/// joining, of ada and of her stream then never play, and the loudspeaker plays only the
/// stream's sound.
async fn no_chimes(rig: &Rig) {
    send(
        rig,
        UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetAllSoundsDisabled(true),
        )),
    )
    .await;
    wait_for(&rig.handle, "the bundled sounds are off", |app| {
        sound_volume(&app.machine, NotificationSound::UserJoin).is_none()
    })
    .await;
}

/// 100 ms of the loudspeaker's output (48 kHz, stereo, interleaved).
const SILENCE_AFTER_TONE: usize = 48_000 * 2 / 10;

/// Plays ada's stream tone for 100 ms and returns the peak of what the loudspeaker played of
/// it. Reads the output until the tone was heard and 100 ms of silence followed it, however
/// long the tone takes through the session, the playback task, the engine and the device
/// (#1169: a fixed 600 ms read nothing on a loaded runner, "peak 0").
async fn ada_stream_peak(rig: &Rig) -> f32 {
    let emitted = rig
        .room
        .play_screen_audio(ADA_IDENTITY, ADA_SCREEN_AUDIO, 440.0, 10);
    assert_eq!(emitted, 10, "the room sends ada's stream sound");
    let deadline = tokio::time::Instant::now() + STEP;
    let mut heard: Vec<i16> = Vec::new();
    loop {
        let played = rig.audio.take_output();
        if heard.is_empty() {
            if let Some(first) = played.iter().position(|sample| *sample != 0) {
                heard.extend_from_slice(&played[first..]);
            }
        } else {
            heard.extend_from_slice(&played);
        }
        let quiet_since = heard
            .iter()
            .rposition(|sample| *sample != 0)
            .map(|last| heard.len() - 1 - last);
        if quiet_since.is_some_and(|quiet| quiet >= SILENCE_AFTER_TONE) {
            return peak(&heard);
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the tone was {}",
            if heard.is_empty() {
                "never heard"
            } else {
                "heard but never ended"
            }
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn go_live_publishes_and_sends_op4_sequence() {
    let dir = tempfile::tempdir().expect("temp dir");
    let record_dir = dir.path().join("record");
    let mut rig = start(Some(record_dir.clone()));
    join_hangout(&mut rig).await;
    go_live(&mut rig).await;

    let screen = rig
        .room
        .screen()
        .expect("the share is published in the room");
    assert!(screen.audio_sid.is_some(), "with its sound (the default)");
    assert!(rig.capture.is_running(), "the capture runs");
    assert!(rig.capture.audio_running(), "and the stream audio");
    assert_eq!(
        rig.capture.excluded_pid(),
        Some(std::process::id()),
        "the client's own sound is left out"
    );

    // `self_stream: true` once the publication is confirmed, then the own key.
    let mut op4s = Vec::new();
    poll("the own key went out", || {
        op4s = sent_op4s(&record_dir);
        op4s.iter().any(|d| {
            d["viewer_stream_keys"]
                .as_array()
                .is_some_and(|keys| !keys.is_empty())
        })
    })
    .await;
    let streaming = op4s
        .iter()
        .position(|d| d["self_stream"] == true)
        .expect("an op 4 with self_stream: true");
    assert!(
        op4s[..streaming].iter().all(|d| d["self_stream"] != true),
        "nothing said streaming before"
    );
    let connection_id = op4s[streaming]["connection_id"]
        .as_str()
        .expect("the connection id")
        .to_owned();
    let keyed = op4s
        .iter()
        .position(|d| {
            d["viewer_stream_keys"].as_array().is_some_and(|keys| {
                keys.iter().any(|key| {
                    key.as_str()
                        .is_some_and(|key| key.ends_with(&format!(":{connection_id}")))
                })
            })
        })
        .expect("an op 4 listing the own key");
    assert!(streaming <= keyed, "self_stream first, then the own key");
    assert!(
        op4s[keyed..].iter().all(|d| d["self_stream"] == true),
        "every later op 4 says streaming"
    );

    // The devserver agrees.
    let script = rig.handle.voice_script().expect("a devserver");
    poll("the server lists the own stream", || {
        script
            .streams()
            .iter()
            .any(|stream| stream.connection_id == connection_id)
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn local_frames_reach_room_and_bus() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    go_live(&mut rig).await;
    let bus = rig.handle.frame_bus();
    poll("the own tile has a frame", || {
        bus.get(&VideoKey::LocalCapture).is_some()
    })
    .await;
    let room = rig.room.clone();
    poll("frames reach the room", move || {
        !room.video_frames().is_empty()
    })
    .await;

    // At most the encode rate: the stream settings' frame rate, with some slack.
    let fps = rig.capture.target().expect("a capture target").fps;
    let before = rig.room.video_frames().len();
    let first = bus.generation(&VideoKey::LocalCapture).expect("a frame");
    let started = Instant::now();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let elapsed = started.elapsed().as_secs_f64();
    let pushed = rig.room.video_frames().len() - before;
    let published = bus.generation(&VideoKey::LocalCapture).expect("a frame") - first;
    let ceiling = (f64::from(fps) * elapsed * 1.25 + 2.0) as usize;
    assert!(pushed > 0, "frames keep coming");
    assert!(
        pushed <= ceiling,
        "{pushed} frames in {elapsed:.2} s at {fps} fps"
    );
    // Generations are shared by all keys, so this is an upper bound on the bus's writes.
    assert!(published > 0, "the own tile keeps changing");

    let frame = rig.room.video_frames().pop().expect("a frame");
    let (_, local) = bus.get(&VideoKey::LocalCapture).expect("a frame");
    assert_eq!((frame.width, frame.height), (local.width, local.height));
    assert!(read_counter(&local).is_some(), "the fake's test pattern");

    send(&rig, UserAction::StopScreenShare).await;
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    poll("the own tile is gone", || {
        bus.get(&VideoKey::LocalCapture).is_none()
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn watching_fake_streamer_puts_frames_on_bus() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    ada_streams(&rig);
    send(&rig, UserAction::WatchStream(ada_key())).await;
    let room = rig.room.clone();
    poll("ada's screen is subscribed", move || {
        room.is_subscribed(ADA_IDENTITY, ADA_SCREEN)
    })
    .await;

    let bus = rig.handle.frame_bus();
    let key = VideoKey::Remote {
        sid: ADA_SCREEN.to_owned(),
    };
    rig.room.play_video(ADA_IDENTITY, ADA_SCREEN, 640, 360, 3);
    poll("ada's frames are on the bus", || bus.get(&key).is_some()).await;
    let (_, frame) = bus.get(&key).expect("a frame");
    assert_eq!((frame.width, frame.height), (640, 360));
    assert!(read_counter(&frame).is_some(), "the test pattern");

    send(&rig, UserAction::StopWatching(ada_key())).await;
    poll("ada's frames are gone from the bus", || {
        bus.get(&key).is_none()
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_audio_reaches_mixer_with_stream_gain() {
    let mut rig = start(None);
    wait_for(&rig.handle, "login and READY", logged_in).await;
    no_chimes(&rig).await;
    join_hangout(&mut rig).await;
    ada_streams(&rig);
    send(&rig, UserAction::WatchStream(ada_key())).await;
    let room = rig.room.clone();
    poll("ada's stream sound is subscribed", move || {
        room.is_subscribed(ADA_IDENTITY, ADA_SCREEN_AUDIO)
    })
    .await;
    // ada's microphone volume is not her stream's.
    send(
        &rig,
        UserAction::SetUserVolume {
            user_id: ADA,
            percent: 0,
        },
    )
    .await;
    wait_for(&rig.handle, "ada's volume is 0", |app| {
        app.voice.volumes.volume(ADA) == 0
    })
    .await;
    let full = ada_stream_peak(&rig).await;
    assert!(full > 4000.0, "the stream is heard: peak {full}");

    send(
        &rig,
        UserAction::SetStreamVolume {
            key: ada_key(),
            percent: 50,
        },
    )
    .await;
    wait_for(&rig.handle, "the stream's volume is 50", |app| {
        app.voice.streams.audio_prefs.volume(&ada_key()) == 50
    })
    .await;
    // The volume curve of the store: 50 % is a quarter of the amplitude.
    let expected = stream_gain(50, false, 100) / stream_gain(100, false, 100);
    // The store has the volume; the engine applies it once the runtime has passed it on,
    // on another thread than the stream's sound. Until then the tone plays at the old gain:
    // every tone is at one gain or the other, and the new one comes. ada's microphone gain
    // (0) went the same way before it, so the new gain also shows that her microphone's
    // volume does not reach her stream.
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        let half = ada_stream_peak(&rig).await;
        let ratio = half / full;
        if (ratio - expected).abs() < 0.05 {
            break;
        }
        assert!(
            (ratio - 1.0).abs() < 0.05,
            "{half} of {full}: neither the old gain nor the new, expected a ratio of {expected}"
        );
        assert!(
            tokio::time::Instant::now() < deadline,
            "the stream's volume never reached the mixer: {half} of {full}"
        );
    }
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_uploaded_after_go_live() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    go_live(&mut rig).await;
    applied(&mut rig, "a preview upload", |event| {
        matches!(event, CoreEvent::Api(ApiResult::StreamPreviewUploaded))
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn record_mode_never_contains_upload_url_or_token() {
    let dir = tempfile::tempdir().expect("temp dir");
    let record_dir = dir.path().join("record");
    let mut rig = start(Some(record_dir.clone()));
    join_hangout(&mut rig).await;
    go_live(&mut rig).await;
    applied(&mut rig, "a preview upload", |event| {
        matches!(event, CoreEvent::Api(ApiResult::StreamPreviewUploaded))
    })
    .await;
    // A preview of somebody else's stream, fetched too.
    send(&rig, UserAction::RequestStreamPreview(ada_key())).await;
    applied(&mut rig, "ada's preview", |event| {
        matches!(
            event,
            CoreEvent::Api(ApiResult::StreamPreview { found: true, .. })
        )
    })
    .await;
    let bus = rig.handle.frame_bus();
    assert!(
        bus.get(&VideoKey::Preview {
            stream_key: ada_key().to_string(),
        })
        .is_some(),
        "the fetched preview is on the bus"
    );
    rig.handle.shutdown().await;

    let files = files_under(&record_dir);
    assert!(!files.is_empty());
    for (path, bytes) in files {
        let text = String::from_utf8_lossy(&bytes);
        for secret in [DEMO_TOKEN, "stream-previews", "upload_url", "thumbnail"] {
            assert!(
                !text.contains(secret),
                "{} contains {secret}",
                path.display()
            );
        }
        assert!(
            !bytes.windows(3).any(|w| w == [0xFF, 0xD8, 0xFF]),
            "{} contains a JPEG",
            path.display()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn capture_end_stops_share() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    go_live(&mut rig).await;
    rig.capture.end(EndReason::SourceClosed);
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    let room = rig.room.clone();
    poll("the share is unpublished", move || room.screen().is_none()).await;
    let capture = rig.capture.clone();
    poll("the stream audio stopped", move || !capture.audio_running()).await;
    assert!(!rig.capture.is_running());
    rig.handle.shutdown().await;
}

/// #751: the stream audio of a share cannot start (here: no PipeWire daemon). The share
/// does not go on silently: it ends, nothing stays published, and the sharer sees the
/// original's "Screen share audio couldn't start".
#[tokio::test(flavor = "multi_thread")]
async fn stream_audio_that_cannot_start_ends_the_share_and_says_so() {
    let capture = FakeCaptureControl::new();
    let backend = CaptureBackend::new(
        Box::new(FakeScreenCapturer::new(capture.clone())),
        Box::new(flaxative_capture::Unsupported::new(
            "no PipeWire daemon (cannot connect)",
        )),
        "fake (test pattern)",
        "unavailable: no PipeWire daemon (cannot connect)",
    );
    let mut rig = start_with(None, capture, backend);
    join_hangout(&mut rig).await;
    send(&rig, UserAction::OpenScreenSharePicker { switch: false }).await;
    wait_for(&rig.handle, "the sources are listed", |app| {
        app.voice.streams.capture_sources.is_some()
    })
    .await;
    send(
        &rig,
        UserAction::StartScreenShare(SourceChoice::Source("screen:0".to_owned())),
    )
    .await;
    let app = wait_for(&rig.handle, "the sharer is told", |app| {
        voice_refusal(app).is_some()
    })
    .await;
    assert_eq!(voice_refusal(&app), Some(RefusalModal::STREAM_AUDIO));
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    let control = rig.capture.clone();
    poll("the capture stopped", move || !control.is_running()).await;
    // #921: when the capture started before its sound failed, the share's publication went
    // out first. The store ends the share at once, and the session carries out the
    // unpublication right after the publication, which may land after the capture stopped:
    // wait for the room to have heard both.
    let room = rig.room.clone();
    poll("the session answered the share", move || {
        matches!(screen_calls(&room).last(), None | Some(&"unpublish"))
    })
    .await;
    assert!(rig.room.screen().is_none(), "nothing is published");
    send(&rig, UserAction::DismissVoiceError).await;
    wait_for(&rig.handle, "the notice is closed", |app| {
        voice_refusal(app).is_none()
    })
    .await;
    rig.handle.shutdown().await;
}

/// #225.4: the stream audio of a running share ends by itself (its PipeWire sink was
/// removed): the backend says so through `on_lost`, and the share is treated as one whose
/// sound could not start: it ends and the sharer is told. A loss reported after the share
/// ended changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn stream_audio_lost_mid_share_ends_the_share_and_says_so() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    go_live(&mut rig).await;
    let capture = rig.capture.clone();
    poll("the stream audio runs", move || capture.audio_running()).await;
    assert!(rig.capture.lose_audio("the capture sink was removed"));
    let app = wait_for(&rig.handle, "the sharer is told", |app| {
        voice_refusal(app).is_some()
    })
    .await;
    assert_eq!(voice_refusal(&app), Some(RefusalModal::STREAM_AUDIO));
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    let control = rig.capture.clone();
    poll("the capture stopped", move || !control.is_running()).await;
    assert!(!rig.capture.lose_audio("again"), "nothing runs any more");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn debug_info_lists_capture_and_codecs() {
    let capture = CaptureBackend::fake(FakeCaptureControl::new());
    let (mut room, _control) = FakeRoom::new();
    let codecs = room.codec_capabilities().await;
    let info = MediaInfo::new(capture.info(), codecs.encode, codecs.decode);
    let text = info.render();
    assert!(text.contains("screen capture: fake"), "{text}");
    assert!(text.contains("stream audio: fake"), "{text}");
    assert!(text.contains("in-app picker: yes"), "{text}");
    assert!(text.contains("encode: AV1, VP9, VP8"), "{text}");
    assert!(text.contains("decode: AV1, VP9, VP8"), "{text}");
    assert!(text.contains("hardware encoders: none"), "{text}");
}

/// #867: the watched stream ending ends the watch by itself. A brief interruption (the
/// share unpublished and published again within the grace) keeps it; a share that does not
/// come back stops being watched once the grace is over, and its frames leave the bus.
#[tokio::test(flavor = "multi_thread")]
async fn watched_stream_ending_stops_watching_by_itself() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    ada_streams(&rig);
    send(&rig, UserAction::WatchStream(ada_key())).await;
    let room = rig.room.clone();
    poll("ada's screen is subscribed", move || {
        room.is_subscribed(ADA_IDENTITY, ADA_SCREEN)
    })
    .await;
    let bus = rig.handle.frame_bus();
    let key = VideoKey::Remote {
        sid: ADA_SCREEN.to_owned(),
    };
    rig.room.play_video(ADA_IDENTITY, ADA_SCREEN, 640, 360, 3);
    poll("ada's frames are on the bus", || bus.get(&key).is_some()).await;

    // Unpublished and at once published again: still watched, the new one received.
    rig.room.unpublish_track(ADA_IDENTITY, ADA_SCREEN);
    rig.room
        .publish_track(ADA_IDENTITY, "TR_ada_screen_2", TrackSource::ScreenShare);
    let room = rig.room.clone();
    poll("ada's new screen is subscribed", move || {
        room.is_subscribed(ADA_IDENTITY, "TR_ada_screen_2")
    })
    .await;
    let app = rig.handle.snapshot();
    assert_eq!(app.voice.streams.watching, vec![ada_key()]);
    // The runtime takes a track off the bus before the store hears that it went, and a
    // frame of it that comes late does not put it back (#908).
    assert!(
        bus.get(&key).is_none(),
        "the old track's frames left the bus"
    );

    // Unpublished for good: the watch ends after the grace, not before.
    let gone = Instant::now();
    rig.room.unpublish_track(ADA_IDENTITY, "TR_ada_screen_2");
    rig.room.unpublish_track(ADA_IDENTITY, ADA_SCREEN_AUDIO);
    wait_for(
        &rig.handle,
        "the ended stream is no longer watched",
        |app| app.voice.streams.watching.is_empty() && app.voice.streams.remote.is_empty(),
    )
    .await;
    assert!(
        gone.elapsed() >= REPUBLISH_GRACE,
        "ended after {:?}",
        gone.elapsed()
    );
    // Already off the bus when the store drops the watch: no wall-clock wait.
    let remote = |key: &VideoKey| matches!(key, VideoKey::Remote { .. });
    let left: Vec<VideoKey> = bus.keys().into_iter().filter(remote).collect();
    assert!(left.is_empty(), "frames left on the bus: {left:?}");
    rig.handle.shutdown().await;
}

/// #867: the streamer's voice state saying the share stopped, with nothing published,
/// ends the watch at once.
#[tokio::test(flavor = "multi_thread")]
async fn streamer_voice_state_not_sharing_stops_watching_at_once() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    ada_streams(&rig);
    send(&rig, UserAction::WatchStream(ada_key())).await;
    let room = rig.room.clone();
    poll("ada's screen is subscribed", move || {
        room.is_subscribed(ADA_IDENTITY, ADA_SCREEN)
    })
    .await;
    rig.room.unpublish_track(ADA_IDENTITY, ADA_SCREEN);
    rig.room.unpublish_track(ADA_IDENTITY, ADA_SCREEN_AUDIO);
    let state = serde_json::json!({
        "guild_id": GUILD.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": ADA.0.to_string(),
        "connection_id": ADA_CONNECTION,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    });
    let event = fluxer_proto::GatewayEvent::from_dispatch("VOICE_STATE_UPDATE", state)
        .expect("a voice state update");
    let sent = Instant::now();
    rig.events
        .send(CoreEvent::Gateway(event))
        .await
        .expect("the runtime is running");
    wait_for(
        &rig.handle,
        "the ended stream is no longer watched",
        |app| app.voice.streams.watching.is_empty(),
    )
    .await;
    assert!(sent.elapsed() < REPUBLISH_GRACE, "{:?}", sent.elapsed());
    rig.handle.shutdown().await;
}

/// Stream audio that cannot start, failing only once the share's publication is on its way
/// (the room recorded `PublishScreen`): the order in which #921 was seen, where the capture
/// reported `Started` before the audio failed.
struct AudioFailsWhilePublishing {
    room: FakeRoomControl,
}

impl flaxative_capture::StreamAudioCapturer for AudioFailsWhilePublishing {
    fn start(
        &mut self,
        _rule: &flaxative_capture::AudioRule,
        _exclude_pid_tree: u32,
        _sink: flaxative_capture::AudioSink,
    ) -> Result<(), flaxative_capture::CaptureError> {
        let deadline = Instant::now() + STEP;
        while !self.room.calls().iter().any(is_publish_call) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(flaxative_capture::CaptureError::Unsupported(
            "no PipeWire daemon (cannot connect)".to_owned(),
        ))
    }

    fn set_rule(
        &mut self,
        _rule: &flaxative_capture::AudioRule,
    ) -> Result<(), flaxative_capture::CaptureError> {
        Err(flaxative_capture::CaptureError::Unsupported(
            "no PipeWire daemon (cannot connect)".to_owned(),
        ))
    }

    fn stop(&mut self) {}
}

fn is_publish_call(call: &FakeCall) -> bool {
    matches!(call, FakeCall::PublishScreen { .. })
}

/// The share's publication and unpublication, in the order the session asked the room.
fn screen_calls(room: &FakeRoomControl) -> Vec<&'static str> {
    room.calls()
        .iter()
        .filter_map(|call| match call {
            FakeCall::PublishScreen { .. } => Some("publish"),
            FakeCall::UnpublishScreen => Some("unpublish"),
            _ => None,
        })
        .collect()
}

/// How a share is torn down while its publication is still on its way.
#[derive(Clone, Copy, Debug)]
enum Teardown {
    StreamAudioFailed,
    StoppedByUser,
    SourceClosed,
    RoomLost,
}

/// #921: a share torn down while its publication is still on its way. The store ends the
/// share at once (it never told the gateway), and the session carries out the store's
/// commands in order, so the unpublication follows the publication: once the room has
/// answered, nothing of the share is published, and nothing is announced.
async fn teardown_while_publishing(teardown: Teardown) {
    let capture = FakeCaptureControl::new();
    let (room, room_control) = FakeRoom::new();
    let audio: Box<dyn flaxative_capture::StreamAudioCapturer> = match teardown {
        Teardown::StreamAudioFailed => Box::new(AudioFailsWhilePublishing {
            room: room_control.clone(),
        }),
        _ => Box::new(flaxative_capture::fake::FakeAudioCapturer::new(
            capture.clone(),
        )),
    };
    let backend = CaptureBackend::new(
        Box::new(FakeScreenCapturer::new(capture.clone())),
        audio,
        "fake (test pattern)",
        "fake (tone)",
    );
    let mut rig = start_on(None, capture, backend, room, room_control);
    join_hangout(&mut rig).await;
    rig.room.hold_screen_publish();
    send(&rig, UserAction::OpenScreenSharePicker { switch: false }).await;
    wait_for(&rig.handle, "the sources are listed", |app| {
        app.voice.streams.capture_sources.is_some()
    })
    .await;
    send(
        &rig,
        UserAction::StartScreenShare(SourceChoice::Source("screen:0".to_owned())),
    )
    .await;
    let room = rig.room.clone();
    poll("the publication is on its way", move || {
        room.calls().iter().any(is_publish_call)
    })
    .await;
    if !matches!(teardown, Teardown::StreamAudioFailed) {
        // Until the room answers, the share stays unconfirmed.
        wait_for(&rig.handle, "the share waits for the room", |app| {
            matches!(
                app.voice.streams.outgoing,
                GoLive::Live {
                    video_sid: None,
                    ..
                }
            )
        })
        .await;
    }

    match teardown {
        // Already on its way: the audio capturer fails once the publication started.
        Teardown::StreamAudioFailed => {}
        Teardown::StoppedByUser => send(&rig, UserAction::StopScreenShare).await,
        Teardown::SourceClosed => rig.capture.end(EndReason::SourceClosed),
        // The session hears of the loss once the room answered the publication (here:
        // that it failed, as there is no room any more).
        Teardown::RoomLost => {
            rig.room
                .drop_connection(flaxative_core::voice::DisconnectReason::ConnectionLost);
            rig.room.release_screen_publish();
        }
    }
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    let control = rig.capture.clone();
    poll("the capture stopped", move || !control.is_running()).await;
    assert!(
        rig.room.screen().is_none(),
        "{teardown:?}: the publication has not landed yet"
    );

    // The room answers the publication now; the unpublication the store asked for follows.
    rig.room.release_screen_publish();
    let room = rig.room.clone();
    poll("the share's publication is answered", move || {
        let calls = screen_calls(&room);
        calls.last() == Some(&"unpublish") || (calls == ["publish"] && room.screen().is_none())
    })
    .await;
    // Room lost: the publication fails, so there is nothing to take down.
    let room = rig.room.clone();
    poll("nothing is published", move || room.screen().is_none()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(rig.room.screen().is_none(), "{teardown:?}: still nothing");
    let app = rig.handle.snapshot();
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle, "{teardown:?}");
    assert!(!rig.capture.is_running(), "{teardown:?}");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_audio_failing_while_publishing_leaves_nothing_published() {
    teardown_while_publishing(Teardown::StreamAudioFailed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_while_publishing_leaves_nothing_published() {
    teardown_while_publishing(Teardown::StoppedByUser).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn source_closed_while_publishing_leaves_nothing_published() {
    teardown_while_publishing(Teardown::SourceClosed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn room_lost_while_publishing_leaves_nothing_published() {
    teardown_while_publishing(Teardown::RoomLost).await;
}

/// Opens the picker and asks for the first fake screen.
async fn start_share(rig: &Rig) {
    send(rig, UserAction::OpenScreenSharePicker { switch: false }).await;
    wait_for(&rig.handle, "the sources are listed", |app| {
        app.voice.streams.capture_sources.is_some()
    })
    .await;
    send(
        rig,
        UserAction::StartScreenShare(SourceChoice::Source("screen:0".to_owned())),
    )
    .await;
}

fn waits_for_the_room(app: &App) -> bool {
    matches!(
        app.voice.streams.outgoing,
        GoLive::Live {
            video_sid: None,
            ..
        }
    )
}

/// #923: a share stopped while its publication is on its way, and a new share started at
/// once, whose capture starts before the old publication lands. The late publication (and
/// its unpublication) belongs to the stopped share: the new share does not take it, and goes
/// live only under its own publication.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_publication_of_a_stopped_share_is_not_taken_by_the_next_share() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    rig.room.hold_screen_publish();
    start_share(&rig).await;
    wait_for(
        &rig.handle,
        "the first share waits for the room",
        waits_for_the_room,
    )
    .await;
    let room = rig.room.clone();
    poll("the first publication is on its way", move || {
        screen_calls(&room) == ["publish"]
    })
    .await;
    send(&rig, UserAction::StopScreenShare).await;
    wait_for(&rig.handle, "the first share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    start_share(&rig).await;
    wait_for(
        &rig.handle,
        "the next share waits for the room",
        waits_for_the_room,
    )
    .await;

    // The first publication lands; the session takes it down and starts the next one, which
    // stays on its way.
    while rig.applied.try_recv().is_ok() {}
    rig.room.release_one_screen_publish();
    let room = rig.room.clone();
    poll("the first publication is answered", move || {
        screen_calls(&room) == ["publish", "unpublish", "publish"]
    })
    .await;
    applied(&mut rig, "the late unpublication", |event| {
        matches!(
            event,
            CoreEvent::Voice(flaxative_core::voice::VoiceEvent::LocalTrackUnpublished { sid })
                if sid == "TR_screen_1"
        )
    })
    .await;
    // Whatever the runtime takes in after that comes after the late events.
    let muted = rig.handle.snapshot().machine.voice.local.self_mute;
    send(&rig, UserAction::ToggleSelfMute).await;
    let app = wait_for(&rig.handle, "the barrier", |app| {
        app.machine.voice.local.self_mute != muted
    })
    .await;
    assert!(
        waits_for_the_room(&app),
        "the next share took the stopped share's publication: {:?}",
        app.voice.streams.outgoing
    );
    assert!(rig.room.screen().is_none());

    // The next share's own publication makes it live.
    rig.room.release_screen_publish();
    let app = wait_for(&rig.handle, "the next share is published", live).await;
    let GoLive::Live {
        video_sid: Some(video),
        ..
    } = &app.voice.streams.outgoing
    else {
        unreachable!()
    };
    assert_eq!(video, "TR_screen_2");
    assert_eq!(
        rig.room.screen().map(|screen| screen.video_sid).as_deref(),
        Some("TR_screen_2")
    );
    rig.handle.shutdown().await;
}

/// Collects the loudspeaker's output for `within` and returns its peak.
async fn output_peak_within(rig: &Rig, within: Duration) -> f32 {
    let deadline = tokio::time::Instant::now() + within;
    let mut loudest: f32 = 0.0;
    while tokio::time::Instant::now() < deadline {
        loudest = loudest.max(peak(&rig.audio.take_output()));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    loudest
}

/// #1527: in Hangout, ada's stream ending and starting again plays the stream sounds on the
/// loudspeaker, each only while its switch is on. Her stream already live when the client
/// joined made no sound.
#[tokio::test(flavor = "multi_thread")]
async fn others_streams_starting_and_ending_play_their_sounds() {
    let mut rig = start(None);
    join_hangout(&mut rig).await;
    // The own join sound ends; ada's running stream adds none.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    rig.audio.take_output();
    let script = rig.handle.voice_script().expect("the devserver runs");
    let ada_streams = |streaming: bool| {
        move |app: &App| {
            app.voice
                .states
                .by_connection(ADA_CONNECTION)
                .is_some_and(|state| state.self_stream == streaming)
        }
    };

    script.trigger("ada-stops-stream").expect("ada stops");
    wait_for(&rig.handle, "ada no longer streams", ada_streams(false)).await;
    assert!(
        output_peak_within(&rig, Duration::from_millis(1500)).await > 1_000.0,
        "the stop sound plays"
    );

    send(
        &rig,
        UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetSoundEnabled(NotificationSound::UserStreamStart, false),
        )),
    )
    .await;
    wait_for(&rig.handle, "the start sound is off", |app| {
        sound_volume(&app.machine, NotificationSound::UserStreamStart).is_none()
    })
    .await;
    script.trigger("ada-starts-stream").expect("ada starts");
    wait_for(&rig.handle, "ada streams again", ada_streams(true)).await;
    assert!(
        output_peak_within(&rig, Duration::from_millis(1500)).await < 1.0,
        "the start sound is switched off"
    );

    // Its switch on again: the next start plays.
    send(
        &rig,
        UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetSoundEnabled(NotificationSound::UserStreamStart, true),
        )),
    )
    .await;
    wait_for(&rig.handle, "the start sound is on", |app| {
        sound_volume(&app.machine, NotificationSound::UserStreamStart).is_some()
    })
    .await;
    script.trigger("ada-stops-stream").expect("ada stops");
    wait_for(&rig.handle, "ada no longer streams", ada_streams(false)).await;
    rig.audio.take_output();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    rig.audio.take_output();
    script.trigger("ada-starts-stream").expect("ada starts");
    wait_for(&rig.handle, "ada streams again", ada_streams(true)).await;
    assert!(
        output_peak_within(&rig, Duration::from_millis(1500)).await > 1_000.0,
        "the start sound plays"
    );
    rig.handle.shutdown().await;
}
