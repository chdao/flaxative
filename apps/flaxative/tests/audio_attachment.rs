//! Audio attachments through the media player (Daily use 25, spec §17 Q5) against an
//! in-process `DevServer` playing `fixtures/scenarios/textchat.toml`, whose media route serves
//! `fixtures/media/three_minutes.ogg` (a 440 Hz tone, Ogg Opus) with byte ranges for an
//! attachment of that name. Sound goes to a `NullHost` whose virtual clock the test advances:
//! no display, no sound card, nothing beyond the loopback interface.

#![cfg(feature = "devserver")]

use std::sync::Arc;
use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::{NullControl, NullHost};
use flaxative_core::selectors::audio_player;
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::FakeRoom;
use fluxer_proto::{GatewayEvent, Snowflake};
use tokio::sync::mpsc;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The message of `fixtures/textchat/history.json` with the video attachment `composer.mp4`;
/// its copy carries the audio file instead.
const VIDEO_MESSAGE: Snowflake = Snowflake(1_554_253_271_554_588_672);
const AUDIO_MESSAGE: Snowflake = Snowflake(1_554_262_500_000_000_001);
const AUDIO_ATTACHMENT: Snowflake = Snowflake(1_554_262_500_000_000_002);
const FILE: &str = "three_minutes.ogg";
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    audio: NullControl,
    _applied: mpsc::Receiver<CoreEvent>,
    _dir: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        // Not paced: the test is the clock.
        let backend = VoiceBackend::new(room, Arc::new(host));
        let config = Config {
            devserver: Some("textchat".to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(backend)
                .start();
        let rig = Self {
            events,
            handle,
            audio,
            _applied: applied,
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

    /// A copy of the video message whose one attachment is the three-minute Ogg file on the
    /// devserver's media route, as a gateway `MESSAGE_CREATE`.
    fn audio_message(&self) -> CoreEvent {
        let app = self.handle.snapshot();
        let mut message = app.messages.by_channel[&GENERAL].items[&VIDEO_MESSAGE]
            .message
            .clone();
        message.id = AUDIO_MESSAGE;
        let attachment = &mut message.attachments[0];
        let video_name = attachment.filename.clone();
        let swap = |url: &str| {
            let base = url.split('?').next().unwrap_or(url);
            let base = base.strip_suffix(&video_name).unwrap_or(base);
            let base = base.trim_end_matches('/');
            let (folder, _) = base.rsplit_once('/').expect("an attachment URL");
            format!("{folder}/{AUDIO_ATTACHMENT}/{FILE}")
        };
        attachment.id = AUDIO_ATTACHMENT;
        attachment.url = swap(&attachment.url);
        attachment.proxy_url = swap(&attachment.proxy_url);
        attachment.filename = FILE.to_owned();
        attachment.content_type = Some("audio/ogg".to_owned());
        attachment.width = None;
        attachment.height = None;
        attachment.duration = Some(180.0);
        CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(message)))
    }

    /// Lets `by` of virtual time pass on the sound devices, in steps the decoder keeps up
    /// with, and returns the loudest sample played.
    async fn play_for(&self, by: Duration) -> i16 {
        let step = Duration::from_millis(100);
        let mut left = by;
        let mut peak = 0;
        while !left.is_zero() {
            let now = step.min(left);
            self.audio.advance(now);
            left = left.saturating_sub(now);
            peak = peak.max(self.peak());
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        peak
    }

    fn peak(&self) -> i16 {
        self.audio
            .take_output()
            .iter()
            .map(|sample| sample.saturating_abs())
            .max()
            .unwrap_or(0)
    }

    fn position(&self) -> Duration {
        audio_player(&self.handle.snapshot(), AUDIO_MESSAGE, AUDIO_ATTACHMENT).position
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_minute_ogg_plays_past_30s() {
    let rig = Rig::start().await;
    rig.events
        .send(rig.audio_message())
        .await
        .expect("the runtime is running");
    rig.wait("the audio message", |app| {
        app.messages.by_channel[&GENERAL]
            .items
            .contains_key(&AUDIO_MESSAGE)
    })
    .await;

    rig.send(UserAction::PlayAttachment {
        message_id: AUDIO_MESSAGE,
        attachment_id: AUDIO_ATTACHMENT,
    })
    .await;
    // Opened: the player knows the file's own length (the old clip path capped at 30 s).
    let app = rig
        .wait("the player opened", |app| {
            app.chat
                .media
                .playing
                .as_ref()
                .is_some_and(|playing| playing.opened)
        })
        .await;
    let model = audio_player(&app, AUDIO_MESSAGE, AUDIO_ATTACHMENT);
    assert!(model.playing);
    assert!(
        model
            .duration
            .is_some_and(|duration| duration >= Duration::from_secs(179)),
        "{model:?}"
    );

    // Play on past 35 s of virtual time.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    while rig.position() < Duration::from_secs(35) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "stuck at {:?}",
            rig.position()
        );
        rig.play_for(Duration::from_millis(500)).await;
    }
    let model = audio_player(&rig.handle.snapshot(), AUDIO_MESSAGE, AUDIO_ATTACHMENT);
    assert!(model.playing, "still playing at {:?}", model.position);
    // And it is not silent there.
    rig.peak();
    assert!(
        rig.play_for(Duration::from_secs(1)).await >= 1000,
        "the 440 Hz tone plays at {:?}",
        rig.position()
    );

    // Seek to near the end, past the old cap by far.
    rig.send(UserAction::SeekAttachment {
        message_id: AUDIO_MESSAGE,
        attachment_id: AUDIO_ATTACHMENT,
        fraction: 0.9,
    })
    .await;
    rig.play_for(Duration::from_millis(500)).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while rig.position() < Duration::from_secs(160) {
        assert!(tokio::time::Instant::now() < deadline, "the seek lands");
        rig.play_for(Duration::from_millis(200)).await;
    }
    assert!(rig.play_for(Duration::from_secs(1)).await >= 1000);

    // Stop releases the player: its sound leaves the mixer (#352).
    rig.send(UserAction::StopAttachment).await;
    rig.wait("stopped", |app| app.chat.media.playing.is_none())
        .await;
    // What was queued drains; then nothing.
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.play_for(Duration::from_secs(3)).await;
    assert_eq!(rig.play_for(Duration::from_secs(1)).await, 0);
}
