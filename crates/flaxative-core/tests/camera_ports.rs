//! The camera's ports (Camera plan, Task 5; spec §5.3): the commands, events and actions,
//! the camera settings, and the `voice.camera` skeleton. The reducers are stubs; Tasks 7
//! and 8 give them their behaviour and test it.

use std::collections::BTreeSet;

use flaxative_core::voice::camera::{
    CameraAction, CameraCommand, CameraDeviceInfo, CameraEncode, CameraEnd, CameraEvent,
    CameraFailure, CameraId, CameraLayers, CameraState, CameraTarget, LocalPublication, OwnCamera,
};
use flaxative_core::voice::{
    CameraResolution, Chime, DeviceId, ShareId, StoredValue, TrackSource, VideoCodec, VoiceCommand,
    VoiceConnection, VoiceEvent, VoiceSettingChange, VoiceSettings, VoiceTarget,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, MachineSettings, PersistOp,
    PersistResult, UserAction,
};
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

/// A camera's `by-id` path, with the serial number a log must never show.
const WEBCAM_ID: &str = "/dev/v4l/by-id/usb-Acme_Webcam_SN0123456789-video-index0";

const HANGOUT_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: HANGOUT,
};

/// The keys the camera adds to the settings file (spec §5.3).
const CAMERA_KEYS: [&str; 5] = [
    "video_device",
    "camera_resolution",
    "mirror_camera",
    "show_my_own_camera",
    "skip_hide_own_camera_confirm",
];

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

fn set(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn fresh_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

fn load(app: &mut App, settings: LocalSettings) {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
}

fn logged_in_app() -> App {
    let mut app = new_app();
    load(&mut app, fresh_settings());
    user(
        &mut app,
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
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

fn connected_app() -> App {
    let mut app = logged_in_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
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
        }),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET),
        "{:?}",
        app.voice.connection
    );
    app
}

fn saved_settings(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn webcam() -> DeviceId {
    DeviceId(WEBCAM_ID.to_owned())
}

#[test]
fn settings_defaults_and_round_trip_every_new_key() {
    // The original's defaults (`VoiceSettings.ts`): medium, mirrored, the own camera shown,
    // the confirmation asked; the system's camera.
    let defaults = VoiceSettings::default();
    assert_eq!(defaults.video.camera_resolution, CameraResolution::Medium);
    assert!(defaults.video.mirror_camera);
    assert!(defaults.video.show_my_own_camera);
    assert!(!defaults.video.skip_hide_own_camera_confirm);
    assert!(defaults.video_device.is_system_default());

    // Every key is written, once.
    let stored = defaults.stored();
    let names: BTreeSet<&str> = stored.iter().map(|(name, _)| *name).collect();
    assert_eq!(names.len(), stored.len(), "no name twice");
    for key in CAMERA_KEYS {
        assert!(names.contains(key), "{key} is not stored: {stored:?}");
    }

    // Each change is applied and saved, and the saved file loads it back.
    let mut app = new_app();
    load(&mut app, fresh_settings());
    let changes = [
        VoiceSettingChange::CameraResolution(CameraResolution::High),
        VoiceSettingChange::MirrorCamera(false),
        VoiceSettingChange::VideoDevice(webcam()),
        VoiceSettingChange::ShowMyOwnCamera(false),
        VoiceSettingChange::SkipHideOwnCameraConfirm(true),
    ];
    let mut saved = None;
    for change in changes {
        let effects = set(&mut app, change.clone());
        saved = Some(
            saved_settings(&effects)
                .unwrap_or_else(|| panic!("{change:?} is saved: {effects:?}"))
                .clone(),
        );
    }
    let settings = &app.machine.voice.settings;
    assert_eq!(settings.video.camera_resolution, CameraResolution::High);
    assert!(!settings.video.mirror_camera);
    assert_eq!(settings.video_device, webcam());
    assert!(!settings.video.show_my_own_camera);
    assert!(settings.video.skip_hide_own_camera_confirm);

    let saved = saved.expect("saved");
    assert_eq!(*saved.voice_settings, app.machine.voice.settings);
    let stored = saved.voice_settings.stored();
    assert_eq!(
        VoiceSettings::from_stored(stored.iter().map(|(name, value)| (*name, value.clone()))),
        app.machine.voice.settings
    );
    let mut next = new_app();
    load(
        &mut next,
        LocalSettings::join(saved, app.local.clone().expect("loaded")),
    );
    assert_eq!(next.machine.voice.settings, app.machine.voice.settings);

    // A change that changes nothing is not written again.
    let effects = set(&mut app, VoiceSettingChange::ShowMyOwnCamera(false));
    assert!(saved_settings(&effects).is_none(), "{effects:?}");
    // An empty camera id is the system's camera.
    set(
        &mut app,
        VoiceSettingChange::VideoDevice(DeviceId(String::new())),
    );
    assert!(app.machine.voice.settings.video_device.is_system_default());
}

#[test]
fn older_file_loads_defaults() {
    // A file from before the camera has none of the new keys.
    let before_camera: Vec<(&str, StoredValue)> = VoiceSettings::default()
        .stored()
        .into_iter()
        .filter(|(name, _)| !["show_my_own_camera", "skip_hide_own_camera_confirm"].contains(name))
        .collect();
    let loaded = VoiceSettings::from_stored(before_camera);
    assert!(loaded.video.show_my_own_camera);
    assert!(!loaded.video.skip_hide_own_camera_confirm);
    assert_eq!(loaded, VoiceSettings::default());

    // Unusable values leave the defaults, one by one.
    let odd = VoiceSettings::from_stored([
        ("show_my_own_camera", StoredValue::Text("yes".to_owned())),
        ("skip_hide_own_camera_confirm", StoredValue::Int(1)),
        ("mirror_camera", StoredValue::Int(0)),
        ("camera_resolution", StoredValue::Text("ultra".to_owned())),
        ("video_device", StoredValue::Text(String::new())),
    ]);
    assert_eq!(odd, VoiceSettings::default());
}

#[test]
fn logged_out_reducers_change_nothing() {
    let actions = [
        CameraAction::Toggle,
        CameraAction::OpenPreview,
        CameraAction::ClosePreview,
        CameraAction::TurnOn,
        CameraAction::TurnOff,
        CameraAction::SelectDevice(webcam()),
        // `SetShown`, `SetDisabledLocally`, `Focus` and `Unfocus` are the remote cameras'
        // (Task 8, `camera_remote.rs`).
        CameraAction::TurnOffDevice("other-device".to_owned()),
        CameraAction::TurnOffAllDevices,
    ];
    let events = [
        CameraEvent::Devices(vec![CameraDeviceInfo {
            id: webcam(),
            name: "Acme Webcam".to_owned(),
        }]),
        CameraEvent::Started {
            width: 1280,
            height: 720,
            fps: 30,
        },
        CameraEvent::Stalled,
        CameraEvent::Resumed,
        CameraEvent::Ended {
            reason: CameraEnd::DeviceLost,
        },
        CameraEvent::Failed(CameraFailure::NotFound),
        CameraEvent::Failed(CameraFailure::Busy),
        CameraEvent::Failed(CameraFailure::NotAllowed),
        CameraEvent::Failed(CameraFailure::Unsupported),
        CameraEvent::Failed(CameraFailure::Other("backend".to_owned())),
    ];
    // Logged out the camera's reducers do not run. Logged in, Task 7 gives the own camera
    // its behaviour (`camera_own.rs`) and Task 8 the remote cameras.
    for mut app in [new_app()] {
        let settings = app.machine.voice.settings.clone();
        // The remote part follows the call (Task 8); the own camera and the devices do not.
        let before = app.voice.camera.clone();
        assert_eq!(before.own, CameraState::default().own);
        assert!(app.machine.voice.camera_devices.is_empty());
        assert_eq!(app.voice.camera.own, OwnCamera::Off);
        for action in actions.clone() {
            let effects = user(&mut app, UserAction::Camera(action.clone()));
            assert!(effects.is_empty(), "{action:?}: {effects:?}");
        }
        for event in events.clone() {
            let effects = app.apply(CoreEvent::Camera(event.clone()));
            assert!(effects.is_empty(), "{event:?}: {effects:?}");
        }
        assert_eq!(app.voice.camera, before);
        assert_eq!(app.machine.voice.settings, settings);
    }
}

#[test]
fn device_id_debug_is_hashed() {
    let info = CameraDeviceInfo {
        id: webcam(),
        name: "Acme Webcam".to_owned(),
    };
    let printed = format!("{info:?}");
    assert!(!printed.contains("SN0123456789"), "{printed}");
    assert!(!printed.contains("by-id"), "{printed}");
    assert!(printed.contains("Acme Webcam"), "{printed}");
    // The same id prints the same hash; another prints another.
    assert_eq!(printed, format!("{:?}", info.clone()));
    let other = CameraDeviceInfo {
        id: DeviceId("/dev/v4l/by-id/usb-Other-video-index0".to_owned()),
        name: "Acme Webcam".to_owned(),
    };
    assert_ne!(printed, format!("{other:?}"));

    // The command that opens it does not print it either.
    let start = CameraCommand::Start {
        device: webcam(),
        target: CameraTarget {
            width: 1280,
            height: 720,
            fps: 30,
        },
    };
    let printed = format!("{start:?}");
    assert!(!printed.contains("SN0123456789"), "{printed}");
    assert!(printed.contains("1280"), "{printed}");
    let devices = format!("{:?}", CameraEvent::Devices(vec![info]));
    assert!(!devices.contains("SN0123456789"), "{devices}");
}

#[test]
fn local_publication_distinguishes_share_and_camera() {
    let share = LocalPublication::Share(ShareId(3));
    let camera = LocalPublication::Camera(CameraId(3));
    assert_ne!(share, camera);
    assert_eq!(share.share(), Some(ShareId(3)));
    assert_eq!(camera.share(), None);
    assert_eq!(camera.camera(), Some(CameraId(3)));
    assert_eq!(share.camera(), None);

    // A camera publication is not the screen share's: it changes no share, sends nothing.
    let mut app = connected_app();
    let effects = app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: "TR_camera".to_owned(),
        source: TrackSource::Camera,
        publication: camera,
    }));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.voice.streams.own_share(), None);
}

#[test]
fn camera_commands_have_their_final_shapes() {
    // Spec §5.3: the shapes later tasks build against.
    let encode = CameraEncode {
        width: 1280,
        height: 720,
        fps: 30,
        max_bitrate: 1_700_000,
        layers: CameraLayers::Svc("L3T3_KEY".to_owned()),
    };
    let publish = VoiceCommand::PublishCamera {
        id: CameraId(1),
        codec: VideoCodec::Vp9,
        encode: encode.clone(),
    };
    assert!(matches!(publish, VoiceCommand::PublishCamera { .. }));
    let update = VoiceCommand::UpdateCameraEncoding(CameraEncode {
        layers: CameraLayers::Simulcast,
        ..encode
    });
    assert!(matches!(update, VoiceCommand::UpdateCameraEncoding(_)));
    assert!(matches!(
        VoiceCommand::UnpublishCamera,
        VoiceCommand::UnpublishCamera
    ));
    assert_ne!(CameraLayers::Single, CameraLayers::Simulcast);
    for command in [
        CameraCommand::List,
        CameraCommand::Watch,
        CameraCommand::Stop,
    ] {
        assert_eq!(command.clone(), command);
    }
    assert_ne!(Chime::CameraOn, Chime::CameraOff);
}

#[test]
fn list_devices_lists_and_opens_nothing() {
    // Settings → Voice & video lists the cameras when it opens (Camera plan, Task 15): the
    // backend is asked for the list, nothing is opened, and the answer is the store's list.
    let mut app = logged_in_app();
    let effects = user(&mut app, UserAction::Camera(CameraAction::ListDevices));
    let camera: Vec<&CameraCommand> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Camera(command) => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(camera, [&CameraCommand::List]);
    assert!(!app.voice.camera.capture_open());
    assert_eq!(app.voice.camera.own, OwnCamera::Off);

    let listed = vec![CameraDeviceInfo {
        id: webcam(),
        name: "Acme Webcam".to_owned(),
    }];
    app.apply(CoreEvent::Camera(CameraEvent::Devices(listed.clone())));
    assert_eq!(app.machine.voice.camera_devices, listed);

    // In a call, with the camera off, still nothing opens.
    let mut app = connected_app();
    let effects = user(&mut app, UserAction::Camera(CameraAction::ListDevices));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Camera(CameraCommand::Start { .. }))),
        "{effects:?}"
    );
    assert!(!app.voice.camera.capture_open());
}
