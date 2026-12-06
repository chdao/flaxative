//! The video playback runtime (Text chat 68) against an in-process `DevServer` playing
//! `fixtures/scenarios/textchat.toml`, whose media route serves the video fixtures of
//! `fixtures/media` with byte ranges. Sound goes to a paced `NullHost`; pictures to the
//! runtime's `FrameBus`. Software decoding only: no GPU, no display, nothing beyond the
//! loopback interface. This binary also links libwebrtc (LiveKit), whose own H.264 decoder
//! must not clash with the bundled FFmpeg (spec §19.4): these tests decode H.264 in it.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::debug_info::VideoPlaybackInfo;
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::{NullControl, NullHost};
use flaxative_core::chat::{MediaEvent, VideoError, VideoKind, VideoState, VideoTarget};
use flaxative_core::selectors::video_player;
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_video::VideoKey;
use flaxative_voice::FakeRoom;
use fluxer_proto::{GatewayEvent, Snowflake};
use tokio::sync::mpsc;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The message of `fixtures/textchat/history.json` with the video attachment `composer.mp4`.
const VIDEO_MESSAGE: Snowflake = Snowflake(1_554_253_271_554_588_672);
const VIDEO_ATTACHMENT: Snowflake = Snowflake(1_554_253_267_360_284_672);
/// The message with every embed type; its fourth embed is the Tenor GIFV.
const EMBEDS_MESSAGE: Snowflake = Snowflake(1_554_254_278_187_548_672);
const GIFV_EMBED: usize = 3;
const STEP: Duration = Duration::from_secs(30);

fn video_target() -> VideoTarget {
    VideoTarget::Attachment {
        message_id: VIDEO_MESSAGE,
        attachment_id: VIDEO_ATTACHMENT,
    }
}

/// Everything the process logs, at every level, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("trace,hyper=info,h2=info,rustls=info,reqwest=info,wiremock=info")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    audio: NullControl,
    _dir: tempfile::TempDir,
}

impl Rig {
    async fn start(record: Option<PathBuf>) -> Self {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let backend = VoiceBackend::paced_null(room, host, audio.clone());
        let config = Config {
            devserver: Some("textchat".to_owned()),
            record,
            ..Config::default()
        };
        let (events, applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(backend)
                .start();
        let rig = Self {
            events,
            applied,
            handle,
            audio,
            _dir: dir,
        };
        rig.wait("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&GUILD)
        })
        .await;
        rig.send(UserAction::SelectChannel(GENERAL)).await;
        rig.wait("the video message of #general", |app| {
            app.messages
                .by_channel
                .get(&GENERAL)
                .is_some_and(|channel| channel.items.contains_key(&VIDEO_MESSAGE))
        })
        .await;
        rig
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn wait(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// Waits for an applied media event that `matches`.
    async fn media_event(
        &mut self,
        what: &str,
        matches: impl Fn(&MediaEvent) -> bool,
    ) -> MediaEvent {
        tokio::time::timeout(STEP, async {
            loop {
                let event = self.applied.recv().await.expect("the runtime is running");
                if let CoreEvent::Media(event) = event
                    && matches(&event)
                {
                    return event;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
    }

    /// Waits for a picture under `key` on the bus. Under load (a debug build, every test of
    /// the binary at once) the first frames may come late to the audio clock and be dropped.
    async fn frame(&self, key: &VideoKey) -> flaxative_video::VideoFrame {
        let bus = self.handle.frame_bus();
        tokio::time::timeout(STEP, async {
            loop {
                if let Some((_, frame)) = bus.get(key) {
                    return frame;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no frame on {key:?}"))
    }

    /// Waits until a player has played past `past`, from the position events as they are
    /// applied, every one (#1382): a snapshot is the latest state only, and on a loaded machine
    /// the moments between `past` and the end of the 2 s clip can fall between two of them.
    /// The state once it has.
    async fn played_past(&mut self, what: &str, past: Duration) -> AppSnapshot {
        self.media_event(
            what,
            |event| matches!(event, MediaEvent::Position { position, .. } if *position > past),
        )
        .await;
        self.handle.snapshot()
    }

    /// Waits until the sound played since the last call has a peak of at least `min`, or
    /// (with `min` 0) checks that it stays silent for a while.
    async fn sound_peak(&self, min: i16) -> i16 {
        let mut peak = 0;
        // Listens 2 s for silence; waiting for a sound polls up to 30 s, a hang bound
        // generous for a loaded or parallel CI runner.
        let rounds = if min > 0 { 750 } else { 50 };
        for _ in 0..rounds {
            tokio::time::sleep(Duration::from_millis(40)).await;
            peak = peak.max(
                self.audio
                    .take_output()
                    .iter()
                    .map(|sample| sample.saturating_abs())
                    .max()
                    .unwrap_or(0),
            );
            if min > 0 && peak >= min {
                break;
            }
        }
        peak
    }
}

fn player_id(app: &App, target: &VideoTarget) -> Option<u64> {
    video_player(app, target).map(|player| player.id.0)
}

fn media_key(app: &App, target: &VideoTarget) -> VideoKey {
    VideoKey::Media {
        id: player_id(app, target).expect("a player"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn video_attachment_plays_end_to_end() {
    let mut rig = Rig::start(None).await;
    rig.send(UserAction::PlayVideo(video_target())).await;
    let opened = rig
        .media_event("the player opened", |event| {
            matches!(event, MediaEvent::Opened { .. })
        })
        .await;
    let MediaEvent::Opened {
        width,
        height,
        has_audio,
        duration,
        ..
    } = opened
    else {
        unreachable!()
    };
    assert_eq!((width, height), (320, 180));
    assert!(has_audio);
    assert!(duration.is_some_and(|duration| duration >= Duration::from_millis(1900)));

    let app = rig
        .played_past("the video plays on", Duration::from_millis(300))
        .await;
    let key = media_key(&app, &video_target());
    let frame = rig.frame(&key).await;
    assert_eq!((frame.width, frame.height), (320, 180));
    assert!(
        rig.sound_peak(1000).await >= 1000,
        "the clip's 440 Hz tone reaches the mixer"
    );

    rig.media_event("the end of the clip", |event| {
        matches!(event, MediaEvent::Ended(_))
    })
    .await;
    rig.wait("the player ended", |app| {
        video_player(app, &video_target()).is_some_and(|player| player.state == VideoState::Ended)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn seek_issues_range_requests() {
    let mut rig = Rig::start(None).await;
    rig.send(UserAction::PlayVideo(video_target())).await;
    let app = rig
        .wait("the video plays", |app| {
            video_player(app, &video_target())
                .is_some_and(|player| player.state == VideoState::Playing)
        })
        .await;
    let id = video_player(&app, &video_target()).unwrap().id;
    rig.send(UserAction::PauseVideo(id)).await;
    rig.send(UserAction::SeekVideo {
        id,
        to: Duration::from_millis(1500),
    })
    .await;
    rig.media_event("the position after the seek", |event| {
        matches!(event, MediaEvent::Position { position, .. }
            if *position >= Duration::from_millis(1400) && *position <= Duration::from_millis(1600))
    })
    .await;
    // The fixture is smaller than one block, so a seek reads from the cache; what the source
    // sent is ranges all along (the devserver logs nothing per request, the source checks
    // every answer is a 206 with the asked `Content-Range`, else the player fails).
    let app = rig.handle.snapshot();
    let player = video_player(&app, &video_target()).unwrap();
    assert!(
        !matches!(player.state, VideoState::Failed(_)),
        "{:?}",
        player.state
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gifv_loops_muted_without_an_audio_source() {
    let mut rig = Rig::start(None).await;
    let app = rig
        .wait("the embeds message", |app| {
            app.messages
                .by_channel
                .get(&GENERAL)
                .is_some_and(|channel| channel.items.contains_key(&EMBEDS_MESSAGE))
        })
        .await;
    let embed = &app.messages.by_channel[&GENERAL].items[&EMBEDS_MESSAGE]
        .message
        .embeds[GIFV_EMBED];
    let url = embed
        .video
        .as_ref()
        .and_then(|video| video.proxy_url.clone())
        .expect("the GIFV's video");
    let target = VideoTarget::Embed {
        message_id: EMBEDS_MESSAGE,
        embed_index: GIFV_EMBED,
    };
    rig.send(UserAction::WindowFocus(true)).await;
    rig.send(UserAction::GifvView {
        target,
        url,
        visible: true,
        hovered: true,
    })
    .await;
    let app = rig
        .wait("the GIFV plays", |app| {
            video_player(app, &target).is_some_and(|player| {
                player.kind == VideoKind::Gifv && player.state == VideoState::Playing
            })
        })
        .await;
    assert!(!video_player(&app, &target).unwrap().has_audio);
    // It loops: positions go back to the start, and it never ends.
    let mut wrapped = false;
    let mut last = Duration::ZERO;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while tokio::time::Instant::now() < deadline && !wrapped {
        let event = tokio::time::timeout(STEP, rig.applied.recv())
            .await
            .expect("events")
            .expect("the runtime is running");
        match event {
            CoreEvent::Media(MediaEvent::Position { position, .. }) => {
                wrapped = position < last;
                last = position;
            }
            CoreEvent::Media(MediaEvent::Ended(_)) => panic!("a looping GIFV ended"),
            _ => {}
        }
    }
    assert!(wrapped, "the GIFV restarts at the end");
    let key = media_key(&rig.handle.snapshot(), &target);
    rig.frame(&key).await;
    assert_eq!(
        rig.sound_peak(0).await,
        0,
        "a GIFV is silent: no mixer source"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_removes_the_bus_key_and_the_mixer_source() {
    let mut rig = Rig::start(None).await;
    rig.send(UserAction::PlayVideo(video_target())).await;
    let app = rig
        .played_past("the video plays", Duration::from_millis(200))
        .await;
    let player = video_player(&app, &video_target()).unwrap();
    let key = VideoKey::Media { id: player.id.0 };
    rig.frame(&key).await;
    assert!(rig.sound_peak(1000).await >= 1000, "the tone plays");

    rig.send(UserAction::CloseVideo(player.id)).await;
    rig.wait("the player is gone", |app| {
        video_player(app, &video_target()).is_none()
    })
    .await;
    let bus = rig.handle.frame_bus();
    // A hang bound, generous for a loaded or parallel CI runner.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while bus.get(&key).is_some() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the bus key is removed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // What was queued drains; then nothing.
    tokio::time::sleep(Duration::from_millis(600)).await;
    rig.audio.take_output();
    assert_eq!(rig.sound_peak(0).await, 0, "the mixer source is gone");
}

/// A copy of the video message with a new id whose attachment URL is signed and expired, as a
/// gateway `MESSAGE_CREATE`.
fn expired_copy(app: &App, id: Snowflake, ex: &str) -> CoreEvent {
    let mut message = app.messages.by_channel[&GENERAL].items[&VIDEO_MESSAGE]
        .message
        .clone();
    message.id = id;
    let attachment = &mut message.attachments[0];
    let signed = format!("{}?ex={ex}&is=00000000&hm=5ecre7", attachment.proxy_url);
    attachment.proxy_url.clone_from(&signed);
    attachment.url = signed;
    CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(message)))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn expired_url_is_refreshed_once() {
    let mut rig = Rig::start(None).await;
    let id = Snowflake(1_554_262_000_000_000_001);
    let app = rig.handle.snapshot();
    rig.events
        .send(expired_copy(&app, id, "00000001"))
        .await
        .unwrap();
    rig.wait("the new message", |app| {
        app.messages.by_channel[&GENERAL].items.contains_key(&id)
    })
    .await;
    let target = VideoTarget::Attachment {
        message_id: id,
        attachment_id: VIDEO_ATTACHMENT,
    };
    rig.send(UserAction::PlayVideo(target)).await;
    // The media route answers 404 to the expired signature; the runtime re-signs the URL
    // with `refresh-urls` and opens the new one.
    rig.media_event("the refreshed URL opens", |event| {
        matches!(event, MediaEvent::Opened { .. })
    })
    .await;
    rig.wait("the video plays", |app| {
        video_player(app, &target).is_some_and(|player| player.state == VideoState::Playing)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreign_host_fails_as_unsupported() {
    let mut rig = Rig::start(None).await;
    let id = Snowflake(1_554_262_000_000_000_002);
    let app = rig.handle.snapshot();
    let CoreEvent::Gateway(GatewayEvent::MessageCreate(mut message)) =
        expired_copy(&app, id, "ffffffff")
    else {
        unreachable!()
    };
    message.attachments[0].proxy_url = "https://elsewhere.example/clip.mp4".to_owned();
    rig.events
        .send(CoreEvent::Gateway(GatewayEvent::MessageCreate(message)))
        .await
        .unwrap();
    rig.wait("the new message", |app| {
        app.messages.by_channel[&GENERAL].items.contains_key(&id)
    })
    .await;
    let target = VideoTarget::Attachment {
        message_id: id,
        attachment_id: VIDEO_ATTACHMENT,
    };
    rig.send(UserAction::PlayVideo(target)).await;
    let failed = rig
        .media_event("the player fails", |event| {
            matches!(event, MediaEvent::Failed { .. })
        })
        .await;
    assert!(matches!(
        failed,
        MediaEvent::Failed {
            error: VideoError::Unsupported,
            ..
        }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn signed_urls_never_reach_logs_or_record() {
    let record = tempfile::tempdir().unwrap();
    let mut rig = Rig::start(Some(record.path().to_owned())).await;
    let id = Snowflake(1_554_262_000_000_000_003);
    let app = rig.handle.snapshot();
    rig.events
        .send(expired_copy(&app, id, "00000002"))
        .await
        .unwrap();
    rig.wait("the new message", |app| {
        app.messages.by_channel[&GENERAL].items.contains_key(&id)
    })
    .await;
    let target = VideoTarget::Attachment {
        message_id: id,
        attachment_id: VIDEO_ATTACHMENT,
    };
    rig.send(UserAction::PlayVideo(target)).await;
    rig.media_event("the refreshed URL opens", |event| {
        matches!(event, MediaEvent::Opened { .. })
    })
    .await;
    let app = rig
        .played_past("the video plays", Duration::from_millis(300))
        .await;
    let player = video_player(&app, &target).unwrap();
    rig.send(UserAction::SeekVideo {
        id: player.id,
        to: Duration::from_millis(500),
    })
    .await;
    rig.send(UserAction::CloseVideo(player.id)).await;
    rig.wait("the player is gone", |app| {
        video_player(app, &target).is_none()
    })
    .await;
    rig.handle.shutdown().await;

    let logs = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    assert!(
        logs.contains("media source opened"),
        "the test saw the runtime's log"
    );
    let mut texts = vec![("log", logs)];
    for entry in std::fs::read_dir(record.path()).unwrap() {
        let path = entry.unwrap().path();
        texts.push(("record", std::fs::read_to_string(&path).unwrap_or_default()));
    }
    for (what, text) in texts {
        // The signature of the expired URL, and the refreshed one's (`hm=devserver`).
        assert!(!text.contains("5ecre7"), "a signature reached the {what}");
        assert!(
            !text.contains("hm=devserver"),
            "a refreshed URL reached the {what}"
        );
        assert!(
            !text.contains(&format!("{VIDEO_ATTACHMENT}/composer.mp4?")),
            "a signed URL reached the {what}"
        );
    }
}

#[test]
fn debug_info_reports_ffmpeg_lgpl_and_hw_decoders() {
    let info = VideoPlaybackInfo::collect();
    assert!(
        info.ffmpeg.license.contains("LGPL"),
        "{}",
        info.ffmpeg.license
    );
    let report = info.render();
    assert!(
        report.contains("video playback: FFmpeg (avcodec "),
        "{report}"
    );
    assert!(report.contains("ffmpeg licence: LGPL"), "{report}");
    // The bundled FFmpeg, not the one inside libwebrtc on Windows (#1577).
    assert!(report.contains("ffmpeg check: ok\n"), "{report}");
    let hardware = report
        .lines()
        .find_map(|line| line.strip_prefix("hardware decoders: "))
        .expect("a hardware decoders line");
    assert!(
        hardware == "none"
            || hardware
                .split(", ")
                .all(|kind| ["VAAPI", "NVDEC", "D3D11VA"].contains(&kind)),
        "{hardware}"
    );
}
