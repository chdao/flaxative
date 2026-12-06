//! Settings → Voice & video, the camera group (Camera plan, Task 15; spec §10.4, rows
//! 13–14, 17–19, 48): the "Camera" dropdown over the listed cameras, "Mirror camera",
//! "Start camera test and configure effects" (the "Camera preview" modal without "Turn on
//! camera", closed with the settings), "Camera quality" under the 1080p entitlement, the "No
//! camera found" notice, the listing when the page opens, and the "Camera on" / "Camera off"
//! sound switches. The store is driven through `App::apply` with the fixtures and camera
//! events a backend would send; no camera is opened. The widgets run through iced's widget
//! protocol with the software renderer.

use flaxative_core::shell::notif_prefs::NotificationSound;
use flaxative_core::voice::camera::{CameraAction, CameraCommand, CameraDeviceInfo, CameraEvent};
use flaxative_core::voice::{CameraResolution, DeviceId, VoiceSettingChange};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, SettingsTab, UserAction};
use flaxative_ui::screens::settings::voice_video::camera::{
    self, CameraModel, DEFAULT_LABEL, FALLBACK_NAME, MIRROR_LABEL, NO_CAMERA_DESCRIPTION,
    NO_CAMERA_TITLE, PREVIEW_TITLE, QUALITY_LABEL, TEST_LABEL,
};
use flaxative_ui::screens::settings::voice_video::screenshare;
use flaxative_ui::screens::settings::{self, Message, Outcome, State};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::{LOGIN_OK, READY, WELL_KNOWN, dispatch, user};
use headless::Harness;

// ---------------------------------------------------------------------------------------
// Helpers

/// The fixture's discovery document with `features` and `limits` changed.
fn well_known(features: Option<Value>, limits: Option<Value>) -> Value {
    let mut document: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    if let Some(features) = features {
        document["features"] = features;
    }
    if let Some(limits) = limits {
        document["limits"] = limits;
    }
    document
}

/// Logged in on an instance that discovered `document`, the settings open on Voice & video.
fn app_with(document: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(document).expect("discovery document"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    app
}

/// The fixture's instance: self-hosted without premium, no limits.
fn self_hosted() -> App {
    app_with(well_known(None, None))
}

/// An instance with premium where this user lacks the entitlement.
fn premium_unentitled() -> App {
    app_with(well_known(Some(json!({"self_hosted": false})), None))
}

/// An instance whose limits give the higher quality.
fn entitled() -> App {
    app_with(well_known(
        None,
        Some(json!({
            "traitDefinitions": [],
            "rules": [{"id": "test", "limits": {"feature_higher_video_quality": 1}}],
        })),
    ))
}

fn device(id: &str, name: &str) -> CameraDeviceInfo {
    CameraDeviceInfo {
        id: DeviceId(id.to_owned()),
        name: name.to_owned(),
    }
}

/// The backend lists `devices`, as after `CameraCommand::List`.
fn list(app: &mut App, devices: Vec<CameraDeviceInfo>) {
    app.apply(CoreEvent::Camera(CameraEvent::Devices(devices)));
}

/// Two cameras, out of name order.
fn two_cameras(app: &mut App) {
    list(
        app,
        vec![
            device(
                "/dev/v4l/by-id/usb-Logi-video-index0",
                "Logitech Webcam C920",
            ),
            device("/dev/v4l/by-id/usb-Int-video-index0", "Integrated Camera"),
        ],
    );
}

/// The actions a message of the video section gives.
fn actions_of(app: &App, message: camera::Message) -> Vec<UserAction> {
    match settings::update(
        Message::ScreenShare(screenshare::Message::Camera(message)),
        app,
    ) {
        Outcome::Action(action) => vec![action],
        Outcome::Actions(actions) => actions,
        Outcome::None => Vec::new(),
        other => panic!("nothing in the camera group asks for {other:?}"),
    }
}

/// Runs a settings message through the screen's state, `update_with` and the store, as the
/// shell does; returns the store's effects.
fn act(app: &mut App, state: &mut State, message: Message) -> Vec<Effect> {
    settings::apply_local(state, &message);
    let actions = match settings::update_with(state, message, app) {
        Outcome::Action(action) => vec![action],
        Outcome::Actions(actions) => actions,
        Outcome::None => Vec::new(),
        other => panic!("unexpected outcome {other:?}"),
    };
    let mut effects = Vec::new();
    for action in actions {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
    effects
}

/// Takes a snapshot in as the shell does: what `sync` asks for goes to the store.
fn sync(app: &mut App, state: &mut State) -> Vec<UserAction> {
    let actions = settings::sync(state, app);
    for action in &actions {
        app.apply(CoreEvent::User(action.clone()));
    }
    actions
}

fn camera_message(message: camera::Message) -> Message {
    Message::ScreenShare(screenshare::Message::Camera(message))
}

fn group(app: &App) -> CameraModel {
    camera::model(app)
}

fn labels(model: &CameraModel) -> Vec<String> {
    model
        .devices
        .as_ref()
        .map(|picker| {
            picker
                .options
                .iter()
                .map(|option| option.label.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The texts the video section draws.
fn section_texts(app: &App) -> Vec<String> {
    let model = screenshare::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(screenshare::view(&model));
    harness.texts(&mut frame)
}

/// The texts the whole settings screen draws, with its own state.
fn screen_texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(app, state));
    harness.texts(&mut frame)
}

/// `UserAction` has no `PartialEq`: compared through `Debug`.
fn same(actual: &[UserAction], expected: &[UserAction]) -> bool {
    format!("{actual:?}") == format!("{expected:?}")
}

fn lists(actions: &[UserAction]) -> bool {
    actions
        .iter()
        .any(|action| matches!(action, UserAction::Camera(CameraAction::ListDevices)))
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

fn camera_effects(effects: &[Effect]) -> Vec<&CameraCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Camera(command) => Some(command),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// The dropdown

#[test]
fn device_options_default_first_then_by_name() {
    let mut app = self_hosted();
    two_cameras(&mut app);
    // A camera the backend could not name shows the original's fallback.
    let mut devices = app.machine.voice.camera_devices.clone();
    devices.push(device("/dev/v4l/by-id/usb-Anon-video-index0", ""));
    list(&mut app, devices);

    let model = group(&app);
    assert_eq!(
        labels(&model),
        [
            DEFAULT_LABEL,
            FALLBACK_NAME,
            "Integrated Camera",
            "Logitech Webcam C920"
        ],
        "the default entry first, then by name (`SettingsDeviceOptions.ts`)"
    );
    let picker = model.devices.as_ref().expect("cameras are listed");
    assert!(picker.options[0].id.is_system_default());
    assert!(picker.selected.is_system_default(), "nothing chosen yet");

    // Picking one stores it through the camera's own action (it restarts a running capture).
    let webcam = DeviceId("/dev/v4l/by-id/usb-Logi-video-index0".to_owned());
    assert!(same(
        &actions_of(&app, camera::Message::Device(webcam.clone())),
        &[UserAction::Camera(CameraAction::SelectDevice(
            webcam.clone()
        ))]
    ));
    act(
        &mut app,
        &mut State::default(),
        camera_message(camera::Message::Device(webcam.clone())),
    );
    assert_eq!(app.machine.voice.settings.video_device, webcam);
    assert_eq!(
        group(&app).devices.expect("listed").selected,
        webcam,
        "the dropdown shows the chosen camera"
    );
    // Picking the one in use again says nothing.
    assert!(actions_of(&app, camera::Message::Device(webcam)).is_empty());
}

#[test]
fn missing_device_shows_fallback_keeps_choice() {
    let mut app = self_hosted();
    two_cameras(&mut app);
    let gone = DeviceId("/dev/v4l/by-id/usb-Gone-video-index0".to_owned());
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::VideoDevice(gone.clone())),
    );

    let model = group(&app);
    let picker = model.devices.expect("cameras are listed");
    assert!(
        picker.selected.is_system_default(),
        "the dropdown shows what is used while the stored camera is gone: the default"
    );
    assert_eq!(
        picker.selected_option().map(|option| option.label.as_str()),
        Some(DEFAULT_LABEL)
    );
    assert!(
        !picker.options.iter().any(|option| option.id == gone),
        "the missing camera is not offered"
    );
    assert_eq!(
        app.machine.voice.settings.video_device, gone,
        "the store keeps the choice (spec §16 D6)"
    );

    // Plugged back in, it shows again.
    let mut devices = app.machine.voice.camera_devices.clone();
    devices.push(device(&gone.0, "Old Webcam"));
    list(&mut app, devices);
    assert_eq!(group(&app).devices.expect("listed").selected, gone);
}

// ---------------------------------------------------------------------------------------
// Quality

#[test]
fn quality_1080p_disabled_without_entitlement() {
    let quality = |app: &App| -> Vec<(CameraResolution, String, bool)> {
        group(app)
            .qualities
            .iter()
            .map(|choice| (choice.value, choice.label.clone(), choice.disabled))
            .collect()
    };
    let low = (CameraResolution::Low, "480p".to_owned(), false);
    let medium = (CameraResolution::Medium, "720p".to_owned(), false);

    // Self-hosted without premium: 1080p is not offered (`shouldShowPremiumFeatures`).
    let mut app = self_hosted();
    two_cameras(&mut app);
    assert_eq!(quality(&app), [low.clone(), medium.clone()]);
    assert_eq!(group(&app).quality, CameraResolution::Medium, "the default");

    // Premium on the instance, not for this user: offered, disabled, and a pick of it is
    // ignored.
    let mut app = premium_unentitled();
    two_cameras(&mut app);
    assert_eq!(
        quality(&app),
        [
            low.clone(),
            medium.clone(),
            (CameraResolution::High, "1080p".to_owned(), true)
        ]
    );
    assert!(actions_of(&app, camera::Message::Quality(CameraResolution::High)).is_empty());
    // A stored 1080p shows what is used: 720p.
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CameraResolution(CameraResolution::High)),
    );
    assert_eq!(group(&app).quality, CameraResolution::Medium);

    // With the entitlement: offered and allowed.
    let mut app = entitled();
    two_cameras(&mut app);
    assert_eq!(
        quality(&app),
        [
            low,
            medium,
            (CameraResolution::High, "1080p".to_owned(), false)
        ]
    );
    assert!(same(
        &actions_of(&app, camera::Message::Quality(CameraResolution::High)),
        &[UserAction::SetVoiceSetting(
            VoiceSettingChange::CameraResolution(CameraResolution::High)
        )]
    ));
    assert!(same(
        &actions_of(&app, camera::Message::Quality(CameraResolution::Low)),
        &[UserAction::SetVoiceSetting(
            VoiceSettingChange::CameraResolution(CameraResolution::Low)
        )]
    ));
    // The quality in use again says nothing.
    assert!(actions_of(&app, camera::Message::Quality(CameraResolution::Medium)).is_empty());
}

#[test]
fn mirror_switch_stores_the_setting() {
    let mut app = self_hosted();
    two_cameras(&mut app);
    assert!(group(&app).mirror, "on by default (`mirrorCamera` true)");
    assert!(same(
        &actions_of(&app, camera::Message::Mirror(false)),
        &[UserAction::SetVoiceSetting(
            VoiceSettingChange::MirrorCamera(false)
        )]
    ));
    act(
        &mut app,
        &mut State::default(),
        camera_message(camera::Message::Mirror(false)),
    );
    assert!(!app.machine.voice.settings.video.mirror_camera);
    assert!(!group(&app).mirror);
}

// ---------------------------------------------------------------------------------------
// No camera

#[test]
fn no_camera_notice_replaces_controls() {
    let mut app = self_hosted();
    list(&mut app, Vec::new());
    let model = group(&app);
    assert!(model.devices.is_none(), "no dropdown without a camera");
    let texts = section_texts(&app);
    assert!(has(&texts, NO_CAMERA_TITLE), "{texts:?}");
    assert!(has(&texts, NO_CAMERA_DESCRIPTION), "{texts:?}");
    assert!(
        !has(&texts, TEST_LABEL),
        "no camera test without a camera: {texts:?}"
    );
    assert!(!has(&texts, camera::CAMERA_LABEL), "{texts:?}");
    // The settings that do not need a camera stay.
    assert!(has(&texts, MIRROR_LABEL), "{texts:?}");
    assert!(has(&texts, QUALITY_LABEL), "{texts:?}");
    // The button's message does nothing without a camera.
    assert!(actions_of(&app, camera::Message::StartTest).is_empty());

    // With one: the dropdown and the button, no notice.
    two_cameras(&mut app);
    let texts = section_texts(&app);
    assert!(!has(&texts, NO_CAMERA_TITLE), "{texts:?}");
    assert!(has(&texts, camera::CAMERA_LABEL), "{texts:?}");
    assert!(has(&texts, TEST_LABEL), "{texts:?}");
    // The group comes before the screen sharing group (`UserVideoTab.tsx` order).
    let camera_at = texts.iter().position(|text| text == QUALITY_LABEL);
    let share_at = texts
        .iter()
        .position(|text| text == screenshare::QUALITY_LABEL);
    assert!(camera_at < share_at, "{texts:?}");
}

// ---------------------------------------------------------------------------------------
// The camera test

#[test]
fn test_button_opens_preview_without_turn_on() {
    let mut app = self_hosted();
    two_cameras(&mut app);
    let mut state = State::default();
    assert!(!has(&screen_texts(&app, &state), PREVIEW_TITLE));

    let effects = act(
        &mut app,
        &mut state,
        camera_message(camera::Message::StartTest),
    );
    assert!(app.voice.camera.preview_open());
    assert!(
        camera_effects(&effects)
            .iter()
            .any(|command| matches!(command, CameraCommand::Start { .. })),
        "the preview opens the capture: {effects:?}"
    );

    let texts = screen_texts(&app, &state);
    assert!(has(&texts, PREVIEW_TITLE), "{texts:?}");
    assert!(has(&texts, camera::INITIALIZING), "{texts:?}");
    assert!(has(&texts, camera::CANCEL), "{texts:?}");
    assert!(
        !has(&texts, "Turn on camera"),
        "the settings' camera test cannot turn the camera on: {texts:?}"
    );

    // The first frame: the picture replaces "Initializing camera...".
    app.apply(CoreEvent::Camera(CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }));
    let texts = screen_texts(&app, &state);
    assert!(has(&texts, PREVIEW_TITLE), "{texts:?}");
    assert!(!has(&texts, camera::INITIALIZING), "{texts:?}");

    // Cancel closes it and the capture.
    let effects = act(
        &mut app,
        &mut state,
        camera_message(camera::Message::CloseTest),
    );
    assert!(!app.voice.camera.preview_open());
    assert_eq!(camera_effects(&effects), [&CameraCommand::Stop]);
    assert!(!has(&screen_texts(&app, &state), PREVIEW_TITLE));
}

/// The camera test is Camera 14's "Camera preview" modal without "Turn on camera" (#991):
/// the same model as the call's (`camera_preview::model(app, false)`), its messages those of
/// this page.
#[test]
fn camera_test_is_the_call_preview_modal() {
    use flaxative_ui::screens::main::camera_preview::{self, Message as Preview, Picture};
    let mut app = self_hosted();
    two_cameras(&mut app);
    let mut state = State::default();
    act(
        &mut app,
        &mut state,
        camera_message(camera::Message::StartTest),
    );
    let test = camera_preview::model(&app, false).expect("the preview is open");
    assert_eq!(test.turn_on, None);
    assert_eq!(test.picture, Picture::Initializing);
    assert_eq!(PREVIEW_TITLE, camera_preview::CAMERA_PREVIEW);
    assert_eq!(camera::INITIALIZING, camera_preview::INITIALIZING);
    assert_eq!(camera::CANCEL, camera_preview::CANCEL);
    // Its rows are this page's messages: the device box, "Mirror camera", Cancel.
    assert_eq!(
        camera::from_preview(Preview::SetMirror(false)),
        camera::Message::Mirror(false)
    );
    assert_eq!(
        camera::from_preview(Preview::Cancel),
        camera::Message::CloseTest
    );
    assert_eq!(
        camera::from_preview(Preview::TurnOn),
        camera::Message::CloseTest
    );
    let device = flaxative_core::voice::DeviceId::system_default();
    assert_eq!(
        camera::from_preview(Preview::SelectDevice(device.clone())),
        camera::Message::Device(device)
    );
    // "Mirror camera" in the modal stores the setting.
    act(
        &mut app,
        &mut state,
        camera_message(camera::from_preview(Preview::SetMirror(false))),
    );
    assert!(!app.machine.voice.settings.video.mirror_camera);
    assert!(!camera_preview::model(&app, false).expect("open").mirror);
}

#[test]
fn test_shows_the_capture_error() {
    use flaxative_core::voice::camera::CameraFailure;
    use flaxative_core::voice::camera::own::{CAMERA_ERROR, CAMERA_IN_USE};
    let mut app = self_hosted();
    two_cameras(&mut app);
    let mut state = State::default();
    act(
        &mut app,
        &mut state,
        camera_message(camera::Message::StartTest),
    );
    app.apply(CoreEvent::Camera(CameraEvent::Failed(CameraFailure::Busy)));
    let texts = screen_texts(&app, &state);
    assert!(has(&texts, CAMERA_ERROR), "{texts:?}");
    assert!(has(&texts, CAMERA_IN_USE), "{texts:?}");
    assert!(!has(&texts, camera::INITIALIZING), "{texts:?}");
}

#[test]
fn leaving_settings_closes_preview() {
    // Closing the settings.
    let mut app = self_hosted();
    two_cameras(&mut app);
    let mut state = State::default();
    act(
        &mut app,
        &mut state,
        camera_message(camera::Message::StartTest),
    );
    sync(&mut app, &mut state);
    assert!(app.voice.camera.preview_open());
    let effects = act(&mut app, &mut state, Message::Close);
    assert!(app.ui.settings.is_none());
    assert!(!app.voice.camera.preview_open(), "closed with the settings");
    assert_eq!(camera_effects(&effects), [&CameraCommand::Stop]);
    assert!(
        sync(&mut app, &mut state).is_empty(),
        "nothing more to close"
    );

    // Another tab.
    let mut app = self_hosted();
    two_cameras(&mut app);
    let mut state = State::default();
    act(
        &mut app,
        &mut state,
        camera_message(camera::Message::StartTest),
    );
    sync(&mut app, &mut state);
    act(
        &mut app,
        &mut state,
        Message::SelectTab(SettingsTab::Appearance),
    );
    assert!(!app.voice.camera.preview_open(), "closed with the page");

    // Settings closed another way (the window's Escape, a shortcut): the next snapshot
    // closes it.
    let mut app = self_hosted();
    two_cameras(&mut app);
    let mut state = State::default();
    act(
        &mut app,
        &mut state,
        camera_message(camera::Message::StartTest),
    );
    sync(&mut app, &mut state);
    user(&mut app, UserAction::CloseSettings);
    assert!(app.voice.camera.preview_open());
    assert!(same(
        &sync(&mut app, &mut state),
        &[UserAction::Camera(CameraAction::ClosePreview)]
    ));
    assert!(!app.voice.camera.preview_open());
    assert!(sync(&mut app, &mut state).is_empty(), "asked once");

    // Staying on the page keeps it open.
    let mut app = self_hosted();
    two_cameras(&mut app);
    let mut state = State::default();
    act(
        &mut app,
        &mut state,
        camera_message(camera::Message::StartTest),
    );
    sync(&mut app, &mut state);
    act(
        &mut app,
        &mut state,
        Message::SelectTab(SettingsTab::VoiceVideo),
    );
    sync(&mut app, &mut state);
    assert!(app.voice.camera.preview_open());
}

// ---------------------------------------------------------------------------------------
// Listing

#[test]
fn opening_page_lists_devices() {
    let mut app = self_hosted();
    let mut state = State::default();
    let asked = settings::sync(&mut state, &app);
    assert!(lists(&asked), "{asked:?}");
    let effects = app.apply(CoreEvent::User(UserAction::Camera(
        CameraAction::ListDevices,
    )));
    assert_eq!(
        camera_effects(&effects),
        [&CameraCommand::List],
        "listing opens nothing: no Start"
    );
    assert!(!app.voice.camera.capture_open());

    // Once per opening of the page.
    assert!(!lists(&settings::sync(&mut state, &app)));
    act(
        &mut app,
        &mut state,
        Message::SelectTab(SettingsTab::Appearance),
    );
    assert!(
        !lists(&settings::sync(&mut state, &app)),
        "another tab lists nothing"
    );
    act(
        &mut app,
        &mut state,
        Message::SelectTab(SettingsTab::VoiceVideo),
    );
    assert!(
        lists(&settings::sync(&mut state, &app)),
        "back on the page: listed again"
    );
    act(&mut app, &mut state, Message::Close);
    assert!(settings::sync(&mut state, &app).is_empty());
}

// ---------------------------------------------------------------------------------------
// Sounds

#[test]
fn sound_rows() {
    use flaxative_core::shell::notif_prefs::notifications_page;
    use flaxative_ui::screens::settings::notifications::{self, NotificationsSection};

    // A store with its local settings loaded, where the sound switches live.
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "a-token".to_owned()),
            cached_ready: None,
        },
    ));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Notifications)),
    );
    let page = notifications_page(&app);
    let camera_rows: Vec<_> = page
        .sounds
        .sounds
        .iter()
        .filter(|row| {
            matches!(
                row.sound,
                NotificationSound::CameraOn | NotificationSound::CameraOff
            )
        })
        .map(|row| (row.label, row.common, row.on))
        .collect();
    assert_eq!(
        camera_rows,
        [("Camera on", false, true), ("Camera off", false, true)]
    );

    // Drawn behind "Show more sound effects", in the original's place: after "Incoming
    // call", before the screen share sounds (`SoundLabels.ts:76-90`).
    let model = notifications::model(&app, NotificationsSection::Sounds).expect("loaded");
    let mut harness = Harness::new();
    let mut frame = harness.frame(notifications::view(&model, false));
    let texts = harness.texts(&mut frame);
    assert!(!has(&texts, "Camera on"), "not a common sound: {texts:?}");
    let mut frame = harness.frame(notifications::view(&model, true));
    let texts = harness.texts(&mut frame);
    let at = |label: &str| {
        texts
            .iter()
            .position(|text| text == label)
            .unwrap_or_else(|| panic!("{label} is drawn: {texts:?}"))
    };
    assert!(at("Incoming call") < at("Camera on"), "{texts:?}");
    assert!(at("Camera on") < at("Camera off"), "{texts:?}");
    assert!(at("Camera off") < at("Screen share start"), "{texts:?}");
    assert!(
        at("Screen share start") < at("Screen share stop"),
        "{texts:?}"
    );
}
