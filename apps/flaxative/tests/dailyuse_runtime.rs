//! The daily-use runtime (Daily use 28) against an in-process `DevServer` playing
//! `fixtures/scenarios/dailyuse.toml` (and `dailyuse_legacy_ack.toml`): the requests of
//! Daily use 4 and 5 reach the server and their answers the store, the idle time comes from
//! a fake probe or the fake window input, and notifications, their clicks, the window and the
//! clipboard go through fakes. Nothing here needs a display, a clipboard, a notification
//! service or anything beyond the loopback interface.

#![cfg(feature = "devserver")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative::desktop_rt::{Desktop, TextClipboard, WindowControl};
use flaxative::{
    AppSnapshot, Config, Handle, IdleProbe, InputClock, Runtime, UtcOffsetSource, VoiceBackend,
};
use flaxative_audio::NullHost;
use flaxative_core::chat::{FileRef, FileSource};
use flaxative_core::voice::moderation_failure;
use flaxative_core::{
    ApiResult, App, Auth, CoreEvent, FriendAction, FriendSurface, IdKind, InviteAction, MediaItem,
    MuteDuration, MuteTarget, Notification, UserAction, WindowCommand, notif_settings, social,
};
use flaxative_platform::{NotificationIcon, Notifier, OnClick, Paths};
use flaxative_ui::files::{ClipboardImages, FileError, PngBytes};
use flaxative_ui::images::{ImageError, ImageLoader, LoadedImage};
use flaxative_voice::FakeRoom;
use fluxer_proto::models::RelationshipType;
use fluxer_proto::{Snowflake, UserStatus};
use futures_util::future::BoxFuture;
use tokio::sync::mpsc;

const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_005);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);
/// "Forked", where the user moderates voice.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The voice channel with grace and linus in it, and another one of Forked.
const SMALL_ROOM: Snowflake = Snowflake(1_554_245_923_565_993_997);
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
/// The group DM "Weekend plans".
const GROUP_DM: Snowflake = Snowflake(1_554_246_065_299_914_760);
/// "Lounge", which the invite `lounge` joins, and its #welcome.
const LOUNGE: Snowflake = Snowflake(1_554_245_914_976_059_410);
const LOUNGE_WELCOME: Snowflake = Snowflake(1_554_245_923_565_994_010);
/// A message of #general with a JPEG attachment (`textchat/history.json`).
const PHOTO_MESSAGE: Snowflake = Snowflake(1_554_250_754_972_188_672);
const PHOTO: Snowflake = Snowflake(1_554_250_750_777_884_672);
const STEP: Duration = Duration::from_secs(30);
const TEN_MINUTES: Duration = Duration::from_secs(600);

/// Shared state of the fakes a test reads.
#[derive(Default)]
struct Fakes {
    /// What the system probe answers (`None`: the OS does not say).
    probe: Mutex<Option<Duration>>,
    /// Time since the last input in the windows.
    input: Mutex<Duration>,
    /// The system's UTC offset, in minutes east.
    utc_offset: Mutex<i32>,
    /// Notifications shown, with whether they had an icon.
    shown: Mutex<Vec<(Notification, bool)>>,
    on_click: Mutex<Option<OnClick>>,
    window: Mutex<Vec<WindowCommand>>,
    png: Mutex<Vec<PngBytes>>,
    text: Mutex<Vec<String>>,
}

struct FakeNotifier(Arc<Fakes>);

impl Notifier for FakeNotifier {
    fn notify(&self, notification: &Notification) -> flaxative_platform::notify::Result<()> {
        self.notify_with_icon(notification, None)
    }

    fn notify_with_icon(
        &self,
        notification: &Notification,
        icon: Option<&NotificationIcon>,
    ) -> flaxative_platform::notify::Result<()> {
        self.0
            .shown
            .lock()
            .unwrap()
            .push((notification.clone(), icon.is_some()));
        Ok(())
    }
}

struct FakeWindow(Arc<Fakes>);

impl WindowControl for FakeWindow {
    fn command(&self, command: WindowCommand) {
        self.0.window.lock().unwrap().push(command);
    }
}

struct FakeClipboard(Arc<Fakes>);

impl ClipboardImages for FakeClipboard {
    fn read_image(&self) -> BoxFuture<'static, Option<PngBytes>> {
        Box::pin(async { None })
    }

    fn write_image(&self, png: Vec<u8>) -> BoxFuture<'static, Result<(), FileError>> {
        self.0.png.lock().unwrap().push(png);
        Box::pin(async { Ok(()) })
    }
}

impl TextClipboard for FakeClipboard {
    fn write_text(&self, text: String) {
        self.0.text.lock().unwrap().push(text);
    }
}

/// An image cache that answers every URL with a 2 × 2 picture.
struct FakeImages;

impl ImageLoader for FakeImages {
    fn load(&self, _url: url::Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(async {
            Ok(LoadedImage::Still(image::RgbaImage::from_pixel(
                2,
                2,
                image::Rgba([1, 2, 3, 255]),
            )))
        })
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    fakes: Arc<Fakes>,
    dir: tempfile::TempDir,
}

impl Rig {
    fn start(scenario: &str) -> Rig {
        let dir = tempfile::tempdir().expect("temp dir");
        let fakes = Arc::new(Fakes::default());
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let probe: IdleProbe = {
            let fakes = Arc::clone(&fakes);
            Arc::new(move || *fakes.probe.lock().unwrap())
        };
        let input: InputClock = {
            let fakes = Arc::clone(&fakes);
            Arc::new(move || *fakes.input.lock().unwrap())
        };
        let utc_offset: UtcOffsetSource = {
            let fakes = Arc::clone(&fakes);
            Arc::new(move || *fakes.utc_offset.lock().unwrap())
        };
        let desktop = Desktop::new()
            .with_window(Arc::new(FakeWindow(Arc::clone(&fakes))))
            .with_clipboard_images(Arc::new(FakeClipboard(Arc::clone(&fakes))))
            .with_text_clipboard(Arc::new(FakeClipboard(Arc::clone(&fakes))));
        let notifier_fakes = Arc::clone(&fakes);
        let config = Config {
            devserver: Some(scenario.to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .with_desktop(desktop)
                .with_images(Arc::new(FakeImages))
                .with_notifier(move |on_click| {
                    *notifier_fakes.on_click.lock().unwrap() = Some(on_click);
                    Box::new(FakeNotifier(notifier_fakes))
                })
                .with_idle(Some(probe), input)
                .with_idle_every(Duration::from_millis(100))
                .with_utc_offset(utc_offset)
                .start();
        Rig {
            events,
            applied,
            handle,
            fakes,
            dir,
        }
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// Forgets the applied events so far: the channel is advisory and drops events once
    /// full, so a test empties it before the action whose events it waits for.
    fn drain(&mut self) {
        while self.applied.try_recv().is_ok() {}
    }

    /// Waits for an applied event that `matches`.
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

    /// Waits until `condition` holds of the fakes.
    async fn until(&self, what: &str, condition: impl Fn(&Fakes) -> bool) {
        tokio::time::timeout(STEP, async {
            while !condition(&self.fakes) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn logged_in(&self) -> AppSnapshot {
        self.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await
    }

    /// The op 3s the devserver received, as `{status, afk, …}`.
    async fn ops(&self) -> Vec<serde_json::Value> {
        tokio::time::timeout(STEP, async {
            loop {
                if let Some(presence) = self.handle.devserver_presence() {
                    return presence.ops();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the devserver runs")
    }

    /// Waits until the devserver received an op 3 with `status`.
    async fn op3_with_status(&self, status: &str) {
        tokio::time::timeout(STEP, async {
            loop {
                if self.ops().await.iter().any(|op| op["status"] == status) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no op 3 with status {status}"));
    }
}

/// Grace's voice state in the snapshot: `(channel, mute, deaf)`.
fn voice_of(app: &App, user: Snowflake) -> Option<(Option<Snowflake>, bool, bool)> {
    app.voice
        .states
        .of_user(user)
        .next()
        .map(|state| (state.channel_id, state.mute, state.deaf))
}

#[tokio::test(flavor = "multi_thread")]
async fn server_mute_deafen_move_disconnect_reach_devserver() {
    let rig = Rig::start("dailyuse");
    let app = rig.logged_in().await;
    assert_eq!(
        voice_of(&app, GRACE),
        Some((Some(SMALL_ROOM), false, false))
    );
    assert!(voice_of(&app, LINUS).is_some());

    rig.send(UserAction::ServerMute {
        guild_id: FORKED,
        user_id: GRACE,
        muted: true,
    })
    .await;
    rig.wait_for("grace community-muted", |app| {
        voice_of(app, GRACE).is_some_and(|(_, mute, _)| mute)
    })
    .await;

    rig.send(UserAction::ServerDeafen {
        guild_id: FORKED,
        user_id: GRACE,
        deafened: true,
    })
    .await;
    rig.wait_for("grace community-deafened", |app| {
        voice_of(app, GRACE).is_some_and(|(_, _, deaf)| deaf)
    })
    .await;

    rig.send(UserAction::MoveUser {
        guild_id: FORKED,
        user_id: GRACE,
        connection_id: Some("small-room-grace".to_owned()),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("grace moved to the hangout", |app| {
        voice_of(app, GRACE).is_some_and(|(channel, _, _)| channel == Some(HANGOUT))
    })
    .await;

    rig.send(UserAction::DisconnectUser {
        guild_id: FORKED,
        user_id: LINUS,
        connection_id: Some("small-room-linus".to_owned()),
    })
    .await;
    let app = rig
        .wait_for("linus disconnected", |app| voice_of(app, LINUS).is_none())
        .await;
    assert!(moderation_failure(&app).is_none());
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn member_patch_failure_surfaces_modal() {
    let rig = Rig::start("dailyuse");
    rig.logged_in().await;
    // Ada is in Forked but in no voice channel: `USER_NOT_IN_VOICE`.
    rig.send(UserAction::ServerMute {
        guild_id: FORKED,
        user_id: ADA,
        muted: true,
    })
    .await;
    let app = rig
        .wait_for("the moderation failure modal", |app| {
            moderation_failure(app).is_some()
        })
        .await;
    let modal = moderation_failure(&app).expect("shown");
    assert!(
        !modal.title.is_empty() && !modal.body.is_empty(),
        "{modal:?}"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn group_icon_patch_sent() {
    let mut rig = Rig::start("dailyuse");
    let app = rig.logged_in().await;
    assert!(
        app.channels
            .by_id
            .get(&GROUP_DM)
            .is_some_and(|group| group.icon.is_none())
    );
    // A real PNG on disk, picked as the group's icon.
    let path = rig.dir.path().join("icon.png");
    image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255]))
        .save(&path)
        .expect("write the icon");
    let size = std::fs::metadata(&path).expect("icon").len();
    let icon = FileRef {
        id: 1,
        source: FileSource::Path(path),
        name: "icon.png".to_owned(),
        size,
        content_type: "image/png".to_owned(),
    };
    rig.drain();
    rig.send(UserAction::EditGroupDm {
        channel_id: GROUP_DM,
        name: None,
        icon: Some(Some(icon)),
    })
    .await;
    rig.applied("the group's PATCH answered", |event| {
        matches!(event, CoreEvent::Api(ApiResult::ChannelEdited(channel)) if channel.id == GROUP_DM)
    })
    .await;
    rig.wait_for("the group has an icon", |app| {
        app.channels
            .by_id
            .get(&GROUP_DM)
            .is_some_and(|group| group.icon.is_some())
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mute_round_trip_through_gateway() {
    let mut rig = Rig::start("dailyuse");
    let app = rig.logged_in().await;
    assert!(!notif_settings::is_muted(&app, GENERAL));

    rig.drain();
    rig.send(UserAction::Mute(
        MuteTarget::Channel(GENERAL),
        MuteDuration::Forever,
    ))
    .await;
    // The REST answer and the gateway's echo, in whichever order they come.
    tokio::time::timeout(STEP, async {
        let (mut answered, mut echoed) = (false, false);
        while !(answered && echoed) {
            match rig.applied.recv().await.expect("the runtime is running") {
                CoreEvent::Api(ApiResult::GuildSettingsPatched(_)) => answered = true,
                CoreEvent::Gateway(fluxer_proto::GatewayEvent::UserGuildSettingsUpdate(_)) => {
                    echoed = true;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("the settings PATCH answered and USER_GUILD_SETTINGS_UPDATE came");
    rig.wait_for("#general muted", |app| {
        notif_settings::is_muted(app, GENERAL)
    })
    .await;

    rig.send(UserAction::Unmute(MuteTarget::Channel(GENERAL)))
        .await;
    rig.wait_for("#general unmuted", |app| {
        !notif_settings::is_muted(app, GENERAL)
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn status_change_sends_op3() {
    let rig = Rig::start("dailyuse");
    rig.logged_in().await;
    rig.send(UserAction::SetStatus {
        status: UserStatus::Dnd,
        duration: None,
    })
    .await;
    rig.op3_with_status("dnd").await;
    rig.wait_for("do not disturb", |app| {
        app.presence.me.chosen == UserStatus::Dnd
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn idle_after_10_min_fake_clock() {
    let rig = Rig::start("dailyuse");
    *rig.fakes.probe.lock().unwrap() = Some(Duration::from_secs(5));
    // The window says the user is away: the system's answer wins while it has one.
    *rig.fakes.input.lock().unwrap() = TEN_MINUTES * 2;
    rig.logged_in().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!rig.handle.snapshot().presence.me.idle);

    *rig.fakes.probe.lock().unwrap() = Some(TEN_MINUTES + Duration::from_secs(1));
    rig.wait_for("idle", |app| app.presence.me.idle).await;
    rig.op3_with_status("idle").await;

    // Back at the keyboard.
    *rig.fakes.probe.lock().unwrap() = Some(Duration::ZERO);
    rig.wait_for("online again", |app| !app.presence.me.idle)
        .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn idle_falls_back_to_window_input_without_probe() {
    let rig = Rig::start("dailyuse");
    // No D-Bus idle API on this session.
    *rig.fakes.probe.lock().unwrap() = None;
    rig.logged_in().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!rig.handle.snapshot().presence.me.idle);

    *rig.fakes.input.lock().unwrap() = TEN_MINUTES + Duration::from_secs(1);
    rig.wait_for("idle from the window's input", |app| app.presence.me.idle)
        .await;
    rig.op3_with_status("idle").await;

    *rig.fakes.input.lock().unwrap() = Duration::ZERO;
    rig.wait_for("online again", |app| !app.presence.me.idle)
        .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn system_utc_offset_followed_while_running() {
    // The fake system is an hour east of UTC, whatever this machine's zone is.
    let rig = Rig::start("dailyuse");
    *rig.fakes.utc_offset.lock().unwrap() = 60;
    rig.logged_in().await;
    rig.wait_for("the system's offset", |app| {
        app.utc_offset().whole_minutes() == 60
    })
    .await;

    // Daylight saving time ends, or the user picks another zone: no restart needed (#1001).
    *rig.fakes.utc_offset.lock().unwrap() = -300;
    let app = rig
        .wait_for("the new offset", |app| {
            app.utc_offset().whole_minutes() == -300
        })
        .await;
    // Search dates follow it too (#315).
    assert_eq!(app.chat.search.utc_offset.whole_minutes(), -300);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn relationship_accept_round_trip() {
    let mut rig = Rig::start("dailyuse");
    let app = rig.logged_in().await;
    assert_eq!(
        social::relationship(&app, HEDY).map(|relationship| relationship.r#type),
        Some(RelationshipType::IncomingRequest)
    );
    rig.drain();
    rig.send(UserAction::Friend {
        action: FriendAction::Accept(HEDY),
        surface: FriendSurface::FriendsRow,
        confirmed: true,
    })
    .await;
    rig.applied("the accept answered", |event| {
        matches!(
            event,
            CoreEvent::Api(ApiResult::FriendRequestAccepted { user_id }) if *user_id == HEDY
        )
    })
    .await;
    rig.wait_for("hedy is a friend", |app| {
        social::relationship(app, HEDY)
            .is_some_and(|relationship| relationship.r#type == RelationshipType::Friend)
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn invite_accept_selects_channel() {
    let rig = Rig::start("dailyuse");
    let app = rig.logged_in().await;
    assert!(!app.guilds.by_id.contains_key(&LOUNGE));
    rig.send(UserAction::Invite(InviteAction::Accept(
        "lounge".to_owned(),
    )))
    .await;
    let app = rig
        .wait_for("Lounge joined and its #welcome open", |app| {
            app.guilds.by_id.contains_key(&LOUNGE)
                && app.ui.selected_guild == Some(LOUNGE)
                && app.ui.selected_channel == Some(LOUNGE_WELCOME)
        })
        .await;
    assert!(app.channels.by_id.contains_key(&LOUNGE_WELCOME));
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn legacy_ack_fallback() {
    let mut rig = Rig::start("dailyuse_legacy_ack");
    rig.logged_in().await;
    // `POST /read-states/ack` answers 404 on this instance: each channel is acked alone.
    rig.drain();
    rig.send(UserAction::MarkGuildRead(FORKED)).await;
    let event = rig
        .applied("the acks answered", |event| {
            matches!(
                event,
                CoreEvent::Api(ApiResult::ReadStatesAcked(_)) | CoreEvent::EffectFailed { .. }
            )
        })
        .await;
    match event {
        CoreEvent::Api(ApiResult::ReadStatesAcked(entries)) => {
            assert!(!entries.is_empty());
            assert!(entries.iter().any(|entry| entry.channel_id == GENERAL));
        }
        other => panic!("the fallback failed: {other:?}"),
    }
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn legacy_ack_fallback_sends_automatic_acks_in_one_request() {
    use flaxative_core::ApiRequest;
    use fluxer_proto::models::{ReadStateAckEntry, ReadStatesAck};
    use fluxer_proto::{LoginRequest, LoginResponse};

    // `postLegacyAckEntries` (#623): on an instance without `POST /read-states/ack`, the
    // automatic entries ("mark community as read") go in one `POST /read-states/ack-bulk`
    // and only a manual entry is acked by itself.
    let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let server = fluxer_devserver::DevServer::spawn(&fixtures, "dailyuse_legacy_ack");
    let api = fluxer_api::ApiClient::new(server.instance_url.clone(), uuid::Uuid::nil());
    let LoginResponse::Ok(session) = api
        .login(&LoginRequest {
            login: fluxer_devserver::DEMO_LOGIN.to_owned(),
            password: fluxer_devserver::DEMO_PASSWORD.to_owned(),
        })
        .await
        .expect("the demo login")
    else {
        panic!("the demo login asked for MFA");
    };
    let client = api.with_token(secrecy::SecretString::from(session.token));
    server.request_log().clear();
    let entry = |channel_id, manual: bool| ReadStateAckEntry {
        channel_id,
        message_id: PHOTO_MESSAGE,
        mention_count: manual.then_some(1),
        manual,
    };
    let acks = ReadStatesAck {
        read_states: vec![
            entry(HANGOUT, false),
            entry(SMALL_ROOM, false),
            entry(GENERAL, true),
        ],
    };
    let answer = flaxative::dailyuse_rt::perform(
        &client,
        &flaxative::upload_rt::FileReader::default(),
        ApiRequest::AckReadStates(acks.clone()),
    )
    .await
    .expect("the fallback succeeds");
    assert!(
        matches!(&answer, ApiResult::ReadStatesAcked(entries) if *entries == acks.read_states),
        "{answer:?}"
    );
    let posts: Vec<String> = server
        .request_log()
        .entries()
        .into_iter()
        .filter(|request| request.method == "POST")
        .map(|request| request.path)
        .collect();
    assert_eq!(
        posts,
        [
            "/api/v1/read-states/ack".to_owned(),
            "/api/v1/read-states/ack-bulk".to_owned(),
            format!("/api/v1/channels/{GENERAL}/messages/{PHOTO_MESSAGE}/ack"),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn notification_click_raises_and_selects() {
    let rig = Rig::start("dailyuse");
    rig.logged_in().await;
    // Looking at the DM list, not #general.
    rig.send(UserAction::SelectGuild(None)).await;
    rig.wait_for("the DM list", |app| app.ui.selected_guild.is_none())
        .await;

    // Ada mentions the user in #general: a notification, with ada's avatar as its icon.
    let script = rig.handle.chat_script().expect("the devserver runs");
    script.trigger("ada-says-hi").expect("ada says hi");
    rig.until("the notification", |fakes| {
        !fakes.shown.lock().unwrap().is_empty()
    })
    .await;
    let (notification, with_icon) = rig.fakes.shown.lock().unwrap()[0].clone();
    assert_eq!(notification.channel_id, GENERAL);
    assert!(with_icon, "the notification has its icon");
    assert!(rig.fakes.window.lock().unwrap().is_empty());

    // The click: the window comes up and the message's channel opens.
    let on_click = rig
        .fakes
        .on_click
        .lock()
        .unwrap()
        .clone()
        .expect("the notifier got its click handler");
    on_click(&flaxative_platform::notify::Clicked {
        notification: notification.clone(),
        activation_token: None,
    });
    rig.until("the window raised", |fakes| {
        fakes.window.lock().unwrap().as_slice() == [WindowCommand::Raise]
    })
    .await;
    rig.wait_for("#general open", |app| {
        app.ui.selected_guild == Some(FORKED) && app.ui.selected_channel == Some(GENERAL)
    })
    .await;
    // A click with the notification server's activation token raises the window with it
    // (#941).
    on_click(&flaxative_platform::notify::Clicked {
        notification: notification.clone(),
        activation_token: Some(flaxative_core::shell::ActivationToken::new("plasma-token")),
    });
    rig.until("the window activated with the click's token", |fakes| {
        fakes.window.lock().unwrap().as_slice()
            == [
                WindowCommand::Raise,
                WindowCommand::Activate(flaxative_core::shell::ActivationToken::new(
                    "plasma-token",
                )),
            ]
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn copy_image_writes_png() {
    let rig = Rig::start("dailyuse");
    rig.logged_in().await;
    rig.send(UserAction::SelectChannel(GENERAL)).await;
    let app = rig
        .wait_for("the photo in #general", |app| {
            app.messages
                .by_channel
                .get(&GENERAL)
                .is_some_and(|channel| channel.items.contains_key(&PHOTO_MESSAGE))
        })
        .await;
    // Never the live instance: the attachment is served by the devserver.
    let host = app.session.instance.host_str().map(str::to_owned);
    assert_eq!(host.as_deref(), Some("127.0.0.1"));

    rig.send(UserAction::CopyAttachmentImage {
        channel_id: GENERAL,
        message_id: PHOTO_MESSAGE,
        media: MediaItem::Attachment(PHOTO),
    })
    .await;
    rig.until("a PNG on the clipboard", |fakes| {
        !fakes.png.lock().unwrap().is_empty()
    })
    .await;
    let png = rig.fakes.png.lock().unwrap()[0].clone();
    // The JPEG attachment, converted.
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .expect("a PNG that decodes");
    assert!(decoded.width() > 0 && decoded.height() > 0);
    assert!(rig.fakes.text.lock().unwrap().is_empty());
    rig.handle.shutdown().await;
}

/// "Copy user ID" (the status popout, the user, member and DM menus), "Copy channel ID" and
/// "Copy community ID" put the id on the window's clipboard (#597).
#[tokio::test(flavor = "multi_thread")]
async fn copy_ids_reach_text_clipboard() {
    let rig = Rig::start("dailyuse");
    let app = rig.logged_in().await;
    let me = app.session.user().expect("logged in").id;
    let copies = [
        (IdKind::User, me),
        (IdKind::User, ADA),
        (IdKind::Channel, GROUP_DM),
        (IdKind::Channel, GENERAL),
        (IdKind::Guild, FORKED),
    ];
    for (kind, id) in copies {
        rig.send(UserAction::CopyId(kind, id)).await;
    }
    let expected: Vec<String> = copies.iter().map(|(_, id)| id.to_string()).collect();
    rig.until("the ids on the clipboard", |fakes| {
        fakes.text.lock().unwrap().len() >= expected.len()
    })
    .await;
    assert_eq!(*rig.fakes.text.lock().unwrap(), expected);
    rig.handle.shutdown().await;
}
