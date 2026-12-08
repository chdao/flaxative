//! Camera backgrounds in the store (camera backgrounds plan, Task 6; spec §5.3, §5.5, §8.3,
//! D8): when the effect is configured and in what order, the gallery's rules (the limit,
//! replacing, the messages and toasts), and the notice when the effect cannot run. Driven
//! through `App::apply` with the scrubbed fixtures in `fixtures/`.

use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::persist::{LocalSettings, PersistOp, PersistResult};
use flaxative_core::voice::camera::backgrounds::{
    ADD_FAILED, BackgroundAction, BackgroundEntry, BackgroundId, CameraFxCommand, CameraFxEvent,
    FxConfig, FxMode, FxState, GalleryNotice, ImportFailure, MediaKind, REMOVE_FAILED, REMOVED,
    REPLACED, TOO_LARGE, UNAVAILABLE, UNSUPPORTED, UPLOADED, max_backgrounds, maximum_reached,
    preview_line,
};
use flaxative_core::voice::camera::{
    CameraAction, CameraCommand, CameraDeviceInfo, CameraEvent, CameraNotice, NoticeView,
};
use flaxative_core::voice::settings::CameraBackground;
use flaxative_core::voice::{DeviceId, VoiceConnection, VoiceEvent, VoiceSettingChange};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";

const WEBCAM_ID: &str = "/dev/v4l/by-id/usb-Acme_Webcam_SN0123456789-video-index0";

const OLD: &str = "00000000000000aa";
const MIDDLE: &str = "00000000000000bb";
const NEW: &str = "00000000000000cc";

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn act(app: &mut App, action: CameraAction) -> Vec<Effect> {
    user(app, UserAction::Camera(action))
}

fn gallery(app: &mut App, action: BackgroundAction) -> Vec<Effect> {
    user(app, UserAction::CameraBackground(action))
}

fn fx(app: &mut App, event: CameraFxEvent) -> Vec<Effect> {
    app.apply(CoreEvent::CameraFx(event))
}

fn set(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

fn id(text: &str) -> BackgroundId {
    BackgroundId(text.to_owned())
}

fn entry(text: &str, created_at_ms: u64) -> BackgroundEntry {
    BackgroundEntry {
        id: id(text),
        created_at_ms,
        kind: MediaKind::Static,
    }
}

fn file(n: u64) -> FileRef {
    FileRef {
        id: n,
        source: FileSource::Path(format!("/fixtures/backgrounds/{n}.png").into()),
        name: format!("{n}.png"),
        size: 4096,
        content_type: "image/png".to_owned(),
    }
}

/// The background commands among `effects`, in order.
fn fx_commands(effects: &[Effect]) -> Vec<CameraFxCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::CameraFx(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

/// The configurations among `effects`, in order.
fn configures(effects: &[Effect]) -> Vec<FxConfig> {
    fx_commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            CameraFxCommand::Configure(config) => Some(config),
            _ => None,
        })
        .collect()
}

fn position(effects: &[Effect], wanted: impl Fn(&Effect) -> bool) -> Option<usize> {
    effects.iter().position(wanted)
}

fn is_configure(effect: &Effect) -> bool {
    matches!(effect, Effect::CameraFx(CameraFxCommand::Configure(_)))
}

fn is_start(effect: &Effect) -> bool {
    matches!(effect, Effect::Camera(CameraCommand::Start { .. }))
}

/// Asserts that the effects start the capture, and configure the effect before that.
fn assert_configured_before_start(effects: &[Effect]) {
    let start = position(effects, is_start).expect("the capture starts");
    let configure = position(effects, is_configure).expect("the effect is configured");
    assert!(configure < start, "{effects:#?}");
}

fn blur(strength: u8) -> FxConfig {
    FxConfig {
        mode: FxMode::Blur,
        strength,
        image: None,
    }
}

fn none(strength: u8) -> FxConfig {
    FxConfig {
        mode: FxMode::None,
        strength,
        image: None,
    }
}

fn custom(text: &str) -> FxConfig {
    FxConfig {
        mode: FxMode::Custom,
        strength: 50,
        image: Some(id(text)),
    }
}

/// A store with its settings loaded and an account logged in; the effects of the `READY`.
fn log_in_with(app: &mut App) -> Vec<Effect> {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    user(
        app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let effects = dispatch(app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    effects
}

fn logged_in_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    log_in_with(&mut app);
    app
}

/// `d` of an own `VOICE_STATE_UPDATE` in "Hangout".
fn own_state() -> Value {
    json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": CHARLIE.0.to_string(),
        "connection_id": MINE,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    })
}

/// A logged-in app in the room of "Hangout".
fn connected_app() -> App {
    let mut app = logged_in_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(&mut app, "VOICE_STATE_UPDATE", own_state());
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app
}

fn started(app: &mut App) -> Vec<Effect> {
    app.apply(CoreEvent::Camera(CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }))
}

/// A store with the limit `max` for every account.
fn with_limit(app: &mut App, max: u32) {
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": { "max_custom_backgrounds": max } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
}

fn saves_machine_settings(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Persist(PersistOp::SaveMachineSettings(_))))
}

#[test]
fn configure_is_emitted_on_every_change_of_the_two_settings() {
    let mut app = logged_in_app();
    act(&mut app, CameraAction::OpenPreview);
    started(&mut app);

    let effects = set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
    );
    assert_eq!(configures(&effects), [blur(50)]);
    let effects = set(&mut app, VoiceSettingChange::BackgroundBlurStrength(80));
    assert_eq!(configures(&effects), [blur(80)]);
    // The slider's value while dragging: each value once; the same value again is nothing.
    let effects = set(&mut app, VoiceSettingChange::BackgroundBlurStrength(80));
    assert!(configures(&effects).is_empty(), "{effects:#?}");
    // Another setting is not the effect's.
    let effects = set(&mut app, VoiceSettingChange::MirrorCamera(false));
    assert!(configures(&effects).is_empty(), "{effects:#?}");
    let effects = set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::None),
    );
    assert_eq!(configures(&effects), [none(80)]);

    // While the camera is on with the preview closed, too.
    let mut app = connected_app();
    act(&mut app, CameraAction::Toggle);
    started(&mut app);
    assert!(app.voice.camera.is_on());
    assert!(!app.voice.camera.preview_open());
    let effects = set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
    );
    assert_eq!(configures(&effects), [blur(50)]);
    let effects = set(&mut app, VoiceSettingChange::BackgroundBlurStrength(10));
    assert_eq!(configures(&effects), [blur(10)]);
}

#[test]
fn configure_precedes_start() {
    // Opening the preview.
    let mut app = logged_in_app();
    set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
    );
    let effects = act(&mut app, CameraAction::OpenPreview);
    assert_configured_before_start(&effects);
    assert_eq!(configures(&effects), [blur(50)]);
    // The capture's first frame configures nothing again.
    let effects = started(&mut app);
    assert!(configures(&effects).is_empty(), "{effects:#?}");

    // "No background" is configured too: the stage must be told before the first frame.
    let mut app = logged_in_app();
    let effects = act(&mut app, CameraAction::OpenPreview);
    assert_configured_before_start(&effects);
    assert_eq!(configures(&effects), [none(50)]);

    // Turning on from the shortcut.
    let mut app = connected_app();
    set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
    );
    let effects = act(&mut app, CameraAction::Toggle);
    assert_configured_before_start(&effects);

    // A device change restarts the capture: configured again before the new start.
    let mut app = logged_in_app();
    set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
    );
    app.apply(CoreEvent::Camera(CameraEvent::Devices(vec![
        CameraDeviceInfo {
            id: DeviceId(WEBCAM_ID.to_owned()),
            name: "Acme Webcam".to_owned(),
        },
    ])));
    act(&mut app, CameraAction::OpenPreview);
    started(&mut app);
    let effects = act(
        &mut app,
        CameraAction::SelectDevice(DeviceId(WEBCAM_ID.to_owned())),
    );
    let stop = position(&effects, |effect| {
        matches!(effect, Effect::Camera(CameraCommand::Stop))
    })
    .expect("the capture stops");
    let start = position(&effects, is_start).expect("and starts again");
    let configure = position(&effects, is_configure).expect("the effect is configured");
    assert!(stop < configure && configure < start, "{effects:#?}");
}

#[test]
fn nothing_is_configured_while_the_camera_is_closed() {
    let mut app = logged_in_app();
    for change in [
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
        VoiceSettingChange::BackgroundBlurStrength(70),
        VoiceSettingChange::CameraBackground(CameraBackground::Image(id(NEW))),
    ] {
        let effects = set(&mut app, change);
        assert!(configures(&effects).is_empty(), "{effects:#?}");
    }
    // After the preview closed, nothing again.
    act(&mut app, CameraAction::OpenPreview);
    started(&mut app);
    let effects = act(&mut app, CameraAction::ClosePreview);
    assert!(configures(&effects).is_empty(), "{effects:#?}");
    let effects = set(&mut app, VoiceSettingChange::BackgroundBlurStrength(20));
    assert!(configures(&effects).is_empty(), "{effects:#?}");
    // A gallery's answer changes nothing either.
    let effects = fx(&mut app, CameraFxEvent::Listed(vec![entry(NEW, 1)]));
    assert!(configures(&effects).is_empty(), "{effects:#?}");
}

#[test]
fn list_is_asked_at_login_and_when_the_gallery_opens() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let effects = log_in_with(&mut app);
    assert_eq!(fx_commands(&effects), [CameraFxCommand::List]);

    let effects = gallery(&mut app, BackgroundAction::OpenGallery);
    assert!(app.machine.voice.backgrounds.gallery_open);
    assert_eq!(fx_commands(&effects), [CameraFxCommand::List]);

    let effects = gallery(&mut app, BackgroundAction::CloseGallery);
    assert!(!app.machine.voice.backgrounds.gallery_open);
    assert!(fx_commands(&effects).is_empty());
}

#[test]
fn select_stores_the_id_and_closes_the_gallery() {
    let mut app = logged_in_app();
    fx(&mut app, CameraFxEvent::Listed(vec![entry(NEW, 1)]));
    gallery(&mut app, BackgroundAction::OpenGallery);

    let effects = gallery(
        &mut app,
        BackgroundAction::Select(CameraBackground::Image(id(NEW))),
    );
    assert_eq!(
        app.machine.voice.settings.video.background,
        CameraBackground::Image(id(NEW))
    );
    assert!(!app.machine.voice.backgrounds.gallery_open);
    assert!(saves_machine_settings(&effects), "{effects:#?}");

    gallery(&mut app, BackgroundAction::OpenGallery);
    gallery(&mut app, BackgroundAction::Select(CameraBackground::Blur));
    assert_eq!(
        app.machine.voice.settings.video.background,
        CameraBackground::Blur
    );
    assert!(!app.machine.voice.backgrounds.gallery_open);

    // While the preview runs, the choice reaches the effect at once.
    act(&mut app, CameraAction::OpenPreview);
    started(&mut app);
    gallery(&mut app, BackgroundAction::OpenGallery);
    let effects = gallery(
        &mut app,
        BackgroundAction::Select(CameraBackground::Image(id(NEW))),
    );
    assert_eq!(configures(&effects), [custom(NEW)]);
}

#[test]
fn add_under_the_limit_imports() {
    let mut app = logged_in_app();
    fx(&mut app, CameraFxEvent::Listed(Vec::new()));
    gallery(&mut app, BackgroundAction::OpenGallery);
    let effects = gallery(&mut app, BackgroundAction::Add(file(1)));
    assert_eq!(
        fx_commands(&effects),
        [CameraFxCommand::Import { file: file(1) }]
    );
    assert_eq!(app.machine.voice.backgrounds.notice, None);

    let mut app = logged_in_app();
    with_limit(&mut app, 3);
    fx(
        &mut app,
        CameraFxEvent::Listed(vec![entry(OLD, 1), entry(MIDDLE, 2)]),
    );
    let effects = gallery(&mut app, BackgroundAction::Add(file(2)));
    assert_eq!(
        fx_commands(&effects),
        [CameraFxCommand::Import { file: file(2) }]
    );
}

#[test]
fn add_at_limit_one_asks_to_replace_then_replaces() {
    let mut app = logged_in_app();
    fx(&mut app, CameraFxEvent::Listed(vec![entry(OLD, 1)]));
    gallery(&mut app, BackgroundAction::OpenGallery);

    // Asked first; nothing is imported yet.
    let effects = gallery(&mut app, BackgroundAction::Add(file(1)));
    assert!(fx_commands(&effects).is_empty(), "{effects:#?}");
    assert_eq!(
        app.machine.voice.backgrounds.notice,
        Some(GalleryNotice::ConfirmReplace)
    );
    // "Cancel": nothing happens.
    let effects = gallery(&mut app, BackgroundAction::CancelReplace);
    assert!(fx_commands(&effects).is_empty(), "{effects:#?}");
    assert_eq!(app.machine.voice.backgrounds.notice, None);
    let effects = gallery(&mut app, BackgroundAction::ConfirmReplace);
    assert!(
        fx_commands(&effects).is_empty(),
        "no file waits: {effects:#?}"
    );

    // "Replace": the stored one goes, the new one comes.
    gallery(&mut app, BackgroundAction::Add(file(2)));
    let effects = gallery(&mut app, BackgroundAction::ConfirmReplace);
    assert_eq!(
        fx_commands(&effects),
        [CameraFxCommand::Replace {
            old: id(OLD),
            file: file(2),
        }]
    );
    assert_eq!(app.machine.voice.backgrounds.notice, None);
    fx(
        &mut app,
        CameraFxEvent::Imported {
            entry: entry(NEW, 5),
            replaced: true,
        },
    );
    assert_eq!(app.machine.voice.backgrounds.entries, [entry(NEW, 5)]);
    assert_eq!(
        app.machine.voice.settings.video.background,
        CameraBackground::Image(id(NEW))
    );
    assert_eq!(
        app.machine.voice.backgrounds.notice,
        Some(GalleryNotice::Toast(REPLACED))
    );
}

#[test]
fn add_at_a_higher_limit_shows_the_maximum_message() {
    let mut app = logged_in_app();
    with_limit(&mut app, 3);
    fx(
        &mut app,
        CameraFxEvent::Listed(vec![entry(OLD, 1), entry(MIDDLE, 2), entry(NEW, 3)]),
    );
    gallery(&mut app, BackgroundAction::OpenGallery);
    let effects = gallery(&mut app, BackgroundAction::Add(file(1)));
    assert!(fx_commands(&effects).is_empty(), "{effects:#?}");
    let message =
        "You've reached the maximum of 3 backgrounds. Remove one to add a new background.";
    assert_eq!(maximum_reached(3), message);
    assert_eq!(
        app.machine.voice.backgrounds.notice,
        Some(GalleryNotice::Error(message.to_owned()))
    );
    gallery(&mut app, BackgroundAction::DismissNotice);
    assert_eq!(app.machine.voice.backgrounds.notice, None);
}

#[test]
fn imported_selects_the_new_background_and_toasts() {
    let mut app = logged_in_app();
    fx(&mut app, CameraFxEvent::Listed(Vec::new()));
    act(&mut app, CameraAction::OpenPreview);
    started(&mut app);
    gallery(&mut app, BackgroundAction::OpenGallery);
    gallery(&mut app, BackgroundAction::Add(file(1)));

    let effects = fx(
        &mut app,
        CameraFxEvent::Imported {
            entry: entry(NEW, 9),
            replaced: false,
        },
    );
    assert_eq!(app.machine.voice.backgrounds.entries, [entry(NEW, 9)]);
    assert_eq!(
        app.machine.voice.settings.video.background,
        CameraBackground::Image(id(NEW))
    );
    assert!(!app.machine.voice.backgrounds.gallery_open);
    assert_eq!(
        app.machine.voice.backgrounds.notice,
        Some(GalleryNotice::Toast(UPLOADED))
    );
    assert_eq!(configures(&effects), [custom(NEW)]);
    assert!(saves_machine_settings(&effects), "{effects:#?}");
    assert_eq!(UPLOADED, "Background image uploaded successfully.");
    assert_eq!(REPLACED, "Background image replaced successfully.");
}

#[test]
fn import_failures_show_their_messages() {
    for (failure, message) in [
        (ImportFailure::Unsupported, "Unsupported file format."),
        (
            ImportFailure::TooLarge,
            "Background image is too large. Choose a file smaller than 10 MB.",
        ),
        (
            ImportFailure::Failed,
            "Failed to upload background image. Try again.",
        ),
    ] {
        let mut app = logged_in_app();
        gallery(&mut app, BackgroundAction::OpenGallery);
        gallery(&mut app, BackgroundAction::Add(file(1)));
        let effects = fx(&mut app, CameraFxEvent::ImportFailed(failure));
        assert_eq!(
            app.machine.voice.backgrounds.notice,
            Some(GalleryNotice::Error(message.to_owned())),
            "{failure:?}"
        );
        assert!(app.machine.voice.backgrounds.gallery_open);
        assert_eq!(
            app.machine.voice.settings.video.background,
            CameraBackground::None
        );
        assert!(!saves_machine_settings(&effects), "{effects:#?}");
    }
    assert_eq!(UNSUPPORTED, "Unsupported file format.");
    assert_eq!(
        TOO_LARGE,
        "Background image is too large. Choose a file smaller than 10 MB."
    );
    assert_eq!(ADD_FAILED, "Failed to upload background image. Try again.");
}

#[test]
fn remove_deletes_and_toasts() {
    let mut app = logged_in_app();
    with_limit(&mut app, 3);
    fx(
        &mut app,
        CameraFxEvent::Listed(vec![entry(OLD, 1), entry(NEW, 2)]),
    );
    gallery(&mut app, BackgroundAction::OpenGallery);
    let effects = gallery(&mut app, BackgroundAction::Remove(id(OLD)));
    assert_eq!(fx_commands(&effects), [CameraFxCommand::Delete(id(OLD))]);
    // Gone only once the store says so.
    assert_eq!(app.machine.voice.backgrounds.entries.len(), 2);

    fx(&mut app, CameraFxEvent::Deleted(id(OLD)));
    assert_eq!(app.machine.voice.backgrounds.entries, [entry(NEW, 2)]);
    assert_eq!(
        app.machine.voice.backgrounds.notice,
        Some(GalleryNotice::Toast(REMOVED))
    );
    assert!(app.machine.voice.backgrounds.gallery_open);
    assert_eq!(REMOVED, "Background image removed.");
}

#[test]
fn removing_the_selected_background_selects_none() {
    let mut app = logged_in_app();
    fx(&mut app, CameraFxEvent::Listed(vec![entry(NEW, 2)]));
    set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::Image(id(NEW))),
    );
    act(&mut app, CameraAction::OpenPreview);
    started(&mut app);
    gallery(&mut app, BackgroundAction::OpenGallery);
    gallery(&mut app, BackgroundAction::Remove(id(NEW)));

    let effects = fx(&mut app, CameraFxEvent::Deleted(id(NEW)));
    assert_eq!(
        app.machine.voice.settings.video.background,
        CameraBackground::None
    );
    assert_eq!(configures(&effects), [none(50)]);
    assert!(saves_machine_settings(&effects), "{effects:#?}");
}

#[test]
fn delete_failed_shows_its_message() {
    let mut app = logged_in_app();
    fx(&mut app, CameraFxEvent::Listed(vec![entry(NEW, 2)]));
    gallery(&mut app, BackgroundAction::OpenGallery);
    gallery(&mut app, BackgroundAction::Remove(id(NEW)));
    fx(&mut app, CameraFxEvent::DeleteFailed);
    assert_eq!(
        app.machine.voice.backgrounds.notice,
        Some(GalleryNotice::Error(REMOVE_FAILED.to_owned()))
    );
    assert_eq!(app.machine.voice.backgrounds.entries, [entry(NEW, 2)]);
    assert_eq!(
        REMOVE_FAILED,
        "Failed to remove background image. Try again."
    );
}

#[test]
fn entries_above_a_lowered_limit_stay_selectable() {
    let mut app = logged_in_app();
    // The default limit is 1; three were stored under a higher one.
    fx(
        &mut app,
        CameraFxEvent::Listed(vec![entry(OLD, 1), entry(MIDDLE, 2), entry(NEW, 3)]),
    );
    assert_eq!(max_backgrounds(&app), 1);
    assert_eq!(app.machine.voice.backgrounds.entries.len(), 3);
    gallery(&mut app, BackgroundAction::OpenGallery);
    gallery(
        &mut app,
        BackgroundAction::Select(CameraBackground::Image(id(OLD))),
    );
    assert_eq!(
        flaxative_core::voice::camera::backgrounds::effective_background(
            &app.machine.voice.settings.video,
            &app.machine.voice.backgrounds.entries,
        ),
        CameraBackground::Image(id(OLD))
    );
    // Adding asks to replace the one the gallery shows: the newest.
    gallery(&mut app, BackgroundAction::Add(file(4)));
    let effects = gallery(&mut app, BackgroundAction::ConfirmReplace);
    assert_eq!(
        fx_commands(&effects),
        [CameraFxCommand::Replace {
            old: id(NEW),
            file: file(4),
        }]
    );
}

#[test]
fn listed_entries_are_newest_first() {
    let mut app = logged_in_app();
    fx(
        &mut app,
        CameraFxEvent::Listed(vec![entry(MIDDLE, 2), entry(OLD, 1), entry(NEW, 3)]),
    );
    assert_eq!(
        app.machine.voice.backgrounds.entries,
        [entry(NEW, 3), entry(MIDDLE, 2), entry(OLD, 1)]
    );
    with_limit(&mut app, 5);
    fx(
        &mut app,
        CameraFxEvent::Imported {
            entry: entry("00000000000000dd", 4),
            replaced: false,
        },
    );
    assert_eq!(
        app.machine.voice.backgrounds.entries[0],
        entry("00000000000000dd", 4)
    );
}

#[test]
fn unavailable_is_noticed_once_per_camera_session() {
    assert_eq!(
        UNAVAILABLE,
        "Background effects aren't available right now. Your camera is fully blurred until \
         you choose \"No background\"."
    );
    // In the preview: the line under the Background row, no toast.
    let mut app = logged_in_app();
    set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
    );
    act(&mut app, CameraAction::OpenPreview);
    started(&mut app);
    assert_eq!(preview_line(&app), None);
    fx(&mut app, CameraFxEvent::State(FxState::Unavailable));
    assert_eq!(app.machine.voice.backgrounds.fx, FxState::Unavailable);
    assert_eq!(preview_line(&app), Some(UNAVAILABLE));
    assert_eq!(app.voice.camera.notice, None);
    fx(&mut app, CameraFxEvent::State(FxState::Ready));
    assert_eq!(preview_line(&app), None);

    // Live with the preview closed: a toast, once.
    let mut app = connected_app();
    set(
        &mut app,
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
    );
    act(&mut app, CameraAction::Toggle);
    started(&mut app);
    fx(&mut app, CameraFxEvent::State(FxState::Unavailable));
    assert_eq!(
        app.voice.camera.notice,
        Some(CameraNotice::BackgroundUnavailable)
    );
    assert_eq!(
        CameraNotice::BackgroundUnavailable.view(),
        NoticeView::Toast(UNAVAILABLE.to_owned())
    );
    user(&mut app, UserAction::DismissVoiceError);
    assert_eq!(app.voice.camera.notice, None);
    fx(&mut app, CameraFxEvent::State(FxState::Ready));
    fx(&mut app, CameraFxEvent::State(FxState::Unavailable));
    assert_eq!(app.voice.camera.notice, None, "once per camera session");

    // The camera closes and opens again: a new session.
    act(&mut app, CameraAction::TurnOff);
    assert_eq!(app.machine.voice.backgrounds.fx, FxState::Off);
    act(&mut app, CameraAction::Toggle);
    started(&mut app);
    fx(&mut app, CameraFxEvent::State(FxState::Unavailable));
    assert_eq!(
        app.voice.camera.notice,
        Some(CameraNotice::BackgroundUnavailable)
    );
}

#[test]
fn the_limit_falls_back_to_one() {
    let mut app = logged_in_app();
    app.session.limits = None;
    assert_eq!(max_backgrounds(&app), 1);
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": { "max_guilds": 100 } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
    assert_eq!(max_backgrounds(&app), 1);
    let negative: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": { "max_custom_backgrounds": -4 } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(negative));
    assert_eq!(max_backgrounds(&app), 1);
    with_limit(&mut app, 15);
    assert_eq!(max_backgrounds(&app), 15);
}

#[test]
fn debug_of_an_id_is_a_hash() {
    let secret = "0123456789abcdef";
    let shown = format!("{:?}", id(secret));
    assert!(!shown.contains(secret), "{shown}");
    assert_eq!(
        shown,
        flaxative_core::voice::camera::device_hash(secret),
        "the same short hash as a camera's id"
    );
    for printed in [
        format!("{:?}", CameraFxCommand::Delete(id(secret))),
        format!("{:?}", CameraFxCommand::Configure(custom(secret))),
        format!("{:?}", CameraFxEvent::Deleted(id(secret))),
        format!("{:?}", CameraFxEvent::Listed(vec![entry(secret, 1)])),
        format!("{:?}", CameraBackground::Image(id(secret))),
        format!(
            "{:?}",
            VoiceSettingChange::CameraBackground(CameraBackground::Image(id(secret)))
        ),
        format!(
            "{:?}",
            CameraFxCommand::Replace {
                old: id(secret),
                file: file(1),
            }
        ),
    ] {
        assert!(!printed.contains(secret), "{printed}");
        assert!(!printed.contains("/fixtures/backgrounds"), "{printed}");
    }
}
