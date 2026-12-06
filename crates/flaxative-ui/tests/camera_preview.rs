//! The "Camera preview" modal (Camera plan, Task 14; spec §10.1, inventory row 9, §11): its
//! states (initializing, the picture mirrored or not, an error), "Turn on camera" and why it
//! is disabled, and how it closes (Cancel, Escape, the backdrop, the window hidden). The
//! store is driven through `App::apply` with the fixtures; the widgets run through iced's
//! widget protocol with the software renderer. No camera is opened: the backend's answers
//! are `CoreEvent::Camera` values and the picture is the camera test pattern on a
//! `FrameBus`.

use flaxative_core::shell::{ShellAction, WindowRequest};
use flaxative_core::voice::camera::limits::{NO_CAMERA_PERMISSION, TURN_ON_CAMERA};
use flaxative_core::voice::camera::own::{CAMERA_ERROR, CAMERA_IN_USE, PREVIEW_FAILED};
use flaxative_core::voice::camera::{CameraAction, CameraEvent, CameraFailure};
use flaxative_core::voice::{DeviceId, VoiceEvent, VoiceSettingChange};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::camera_preview::{
    self, CAMERA_PREVIEW, CANCEL, INITIALIZING, Picture, PreviewModel,
};
use flaxative_ui::screens::main::{self, Message};
use flaxative_video::pattern::TestPattern;
use flaxative_video::{FrameBus, VideoKey};
use fluxer_proto::GatewayEvent;
use iced::keyboard::{self, key};
use iced::widget::space;
use iced::{Event, Point, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{
    ADA, CHARLIE, GUILD, HANGOUT, READY, app_with_history, user, voice_state, voice_update,
};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
/// Where the cursor rests while a frame is drawn: on nothing.
const AWAY: Point = Point::new(899.0, 599.0);

fn cam(app: &mut App, event: CameraEvent) {
    app.apply(CoreEvent::Camera(event));
}

fn act(app: &mut App, action: CameraAction) {
    user(app, UserAction::Camera(action));
}

/// In #Hangout and looking at it; charlie owns "Forked", so he may turn his camera on.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

fn started() -> CameraEvent {
    CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }
}

/// Takes STREAM away: ada becomes the owner of "Forked", and `@everyone` lacks STREAM.
fn lose_permission(app: &mut App) {
    let ready: Value = serde_json::from_str(READY).expect("the READY fixture");
    let mut guild = ready["d"]["guilds"][0]["properties"].clone();
    guild["owner_id"] = json!(ADA.to_string());
    let event = GatewayEvent::from_dispatch("GUILD_UPDATE", guild).expect("a guild update");
    app.apply(CoreEvent::Gateway(event));
}

fn preview(app: &App) -> PreviewModel {
    camera_preview::model(app, true).expect("the preview is open")
}

/// The texts the modal draws over an empty screen.
fn texts(model: &PreviewModel, bus: &FrameBus) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(camera_preview::over(
        space().width(iced::Fill).height(iced::Fill).into(),
        model,
        Some(bus),
        |message| message,
    ));
    harness.texts(&mut frame)
}

#[test]
fn preview_states() {
    let mut app = in_call();
    assert!(camera_preview::model(&app, true).is_none(), "closed");
    let bus = FrameBus::new();

    // Opened: "Initializing camera..." until the first frame.
    act(&mut app, CameraAction::OpenPreview);
    let model = preview(&app);
    assert_eq!(model.picture, Picture::Initializing);
    assert_eq!(INITIALIZING, "Initializing camera...");
    let drawn = texts(&model, &bus);
    for text in [
        CAMERA_PREVIEW,
        "Camera",
        INITIALIZING,
        "Mirror camera",
        CANCEL,
        TURN_ON_CAMERA,
    ] {
        assert!(
            drawn.iter().any(|drawn| drawn == text),
            "{text} in {drawn:?}"
        );
    }
    assert_eq!(CAMERA_PREVIEW, "Camera preview");
    assert_eq!(CANCEL, "Cancel");

    // The first frame: the picture, mirrored as "Mirror camera" says (on by default).
    cam(&mut app, started());
    bus.publish(
        VideoKey::LocalCamera,
        TestPattern::camera(640, 360).frame(1),
    );
    let model = preview(&app);
    assert_eq!(model.picture, Picture::Video { mirrored: true });
    assert!(model.mirror);
    assert!(!texts(&model, &bus).iter().any(|text| text == INITIALIZING));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::MirrorCamera(false)),
    );
    let model = preview(&app);
    assert_eq!(model.picture, Picture::Video { mirrored: false });
    assert!(!model.mirror);

    // The device box: "Default" alone while no camera is listed.
    let devices: Vec<(DeviceId, String)> = model
        .devices
        .options
        .iter()
        .map(|option| (option.id.clone(), option.label.clone()))
        .collect();
    assert_eq!(
        devices,
        [(DeviceId::system_default(), "Default".to_owned())]
    );

    // The camera held by another program: "Camera error" with the "in use" line.
    cam(&mut app, CameraEvent::Failed(CameraFailure::Busy));
    let model = preview(&app);
    assert_eq!(model.picture, Picture::Error(CAMERA_IN_USE));
    let drawn = texts(&model, &bus);
    assert!(drawn.iter().any(|text| text == CAMERA_ERROR), "{drawn:?}");
    assert!(drawn.iter().any(|text| text == CAMERA_IN_USE), "{drawn:?}");
    assert_eq!(CAMERA_ERROR, "Camera error");

    // Any other failure: the original's line.
    act(&mut app, CameraAction::ClosePreview);
    act(&mut app, CameraAction::OpenPreview);
    cam(&mut app, CameraEvent::Failed(CameraFailure::NotFound));
    assert_eq!(preview(&app).picture, Picture::Error(PREVIEW_FAILED));
    assert_eq!(
        PREVIEW_FAILED,
        "Failed to start camera preview. Check your camera permissions."
    );

    // The window hidden closes it (spec §16 D10).
    act(&mut app, CameraAction::ClosePreview);
    act(&mut app, CameraAction::OpenPreview);
    user(
        &mut app,
        UserAction::Shell(ShellAction::Window(WindowRequest::Hidden)),
    );
    assert!(camera_preview::model(&app, true).is_none());
}

#[test]
fn turn_on_disabled_with_reason() {
    // Allowed: enabled, no tooltip.
    let mut app = in_call();
    act(&mut app, CameraAction::OpenPreview);
    let button = preview(&app).turn_on.expect("Turn on camera");
    assert!(button.enabled);
    assert_eq!(button.tooltip, None);

    // Without STREAM: disabled, with the original's reason.
    lose_permission(&mut app);
    let button = preview(&app).turn_on.expect("Turn on camera");
    assert!(!button.enabled);
    assert_eq!(button.tooltip.as_deref(), Some(NO_CAMERA_PERMISSION));
    // A disabled button sends nothing.
    let model = preview(&app);
    let mut harness = Harness::new();
    let bus = FrameBus::new();
    let mut hits = Vec::new();
    for y in (300u16..600).step_by(4) {
        for x in (450u16..900).step_by(4) {
            let mut frame = harness.frame(camera_preview::over(
                space().width(iced::Fill).height(iced::Fill).into(),
                &model,
                Some(&bus),
                |message| message,
            ));
            hits.extend(harness.click(
                &mut frame,
                Point::new(f32::from(x), f32::from(y)),
                mouse::Button::Left,
            ));
        }
    }
    assert!(!hits.contains(&camera_preview::Message::TurnOn), "{hits:?}");

    // More than 25 in the channel: the preview follows the voice panel, which has no
    // participant check.
    let mut app = in_call();
    for n in 0..26u64 {
        voice_update(
            &mut app,
            voice_state(1_554_250_000_000_000_000 + n, &format!("c-{n}")),
        );
    }
    act(&mut app, CameraAction::OpenPreview);
    assert!(preview(&app).turn_on.expect("Turn on camera").enabled);

    // The camera on already, or opened from the settings: no "Turn on camera".
    cam(&mut app, started());
    act(&mut app, CameraAction::TurnOn);
    assert_eq!(preview(&app).turn_on, None);
    let mut app = in_call();
    act(&mut app, CameraAction::OpenPreview);
    assert_eq!(
        camera_preview::model(&app, false)
            .expect("the preview")
            .turn_on,
        None
    );
}

fn escape() -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key::Named::Escape),
        modified_key: keyboard::Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

#[test]
fn cancel_escape_backdrop_close_and_emit() {
    let mut app = in_call();
    act(&mut app, CameraAction::OpenPreview);
    cam(&mut app, started());
    let model = preview(&app);
    let bus = FrameBus::new();
    let mut harness = Harness::new();
    let view = || {
        camera_preview::over(
            space().width(iced::Fill).height(iced::Fill).into(),
            &model,
            Some(&bus),
            |message| message,
        )
    };

    // Every control of the modal, clicked anywhere over its lower half: the switch, Cancel,
    // the X and "Turn on camera".
    let mut hits: Vec<camera_preview::Message> = Vec::new();
    for y in (300u16..600).step_by(4) {
        for x in (150u16..900).step_by(4) {
            let mut frame = harness.frame(view());
            for hit in harness.click(
                &mut frame,
                Point::new(f32::from(x), f32::from(y)),
                mouse::Button::Left,
            ) {
                if !hits.contains(&hit) {
                    hits.push(hit);
                }
            }
        }
    }
    for expected in [
        camera_preview::Message::SetMirror(false),
        camera_preview::Message::Cancel,
        camera_preview::Message::TurnOn,
    ] {
        assert!(hits.contains(&expected), "{expected:?} in {hits:?}");
    }
    // Escape and the backdrop cancel.
    let mut frame = harness.frame(view());
    assert_eq!(
        harness.event(&mut frame, AWAY, &escape()),
        [camera_preview::Message::Cancel]
    );
    let mut frame = harness.frame(view());
    assert_eq!(
        harness.click(&mut frame, Point::new(4.0, 4.0), mouse::Button::Left),
        [camera_preview::Message::Cancel]
    );

    // What the store is told: Cancel releases the camera; "Turn on camera" turns it on and
    // closes; the switch writes "Mirror camera"; the box chooses a camera.
    let mut local = Local::default();
    let told = |local: &mut Local, message: camera_preview::Message| -> Vec<String> {
        main::update(local, Message::CameraPreview(message), &app)
            .into_iter()
            .map(|action| format!("{action:?}"))
            .collect()
    };
    assert_eq!(
        told(&mut local, camera_preview::Message::Cancel),
        ["Camera(ClosePreview)"]
    );
    assert_eq!(
        told(&mut local, camera_preview::Message::TurnOn),
        ["Camera(TurnOn)", "Camera(ClosePreview)"]
    );
    assert_eq!(
        told(&mut local, camera_preview::Message::SetMirror(false)),
        [format!(
            "{:?}",
            UserAction::SetVoiceSetting(VoiceSettingChange::MirrorCamera(false))
        )]
    );
    let webcam = DeviceId("/dev/v4l/by-id/usb-Acme_Webcam-video-index0".to_owned());
    assert_eq!(
        told(
            &mut local,
            camera_preview::Message::SelectDevice(webcam.clone())
        ),
        [format!(
            "{:?}",
            UserAction::Camera(CameraAction::SelectDevice(webcam))
        )]
    );

    // Through the store: Cancel closes it and the capture with it; "Turn on camera" keeps
    // the capture and the camera is on.
    for action in main::update(
        &mut local,
        Message::CameraPreview(camera_preview::Message::Cancel),
        &app,
    ) {
        user(&mut app, action);
    }
    assert!(camera_preview::model(&app, true).is_none());
    assert!(!app.voice.camera.capture_open());
    act(&mut app, CameraAction::OpenPreview);
    cam(&mut app, started());
    for action in main::update(
        &mut local,
        Message::CameraPreview(camera_preview::Message::TurnOn),
        &app,
    ) {
        user(&mut app, action);
    }
    assert!(camera_preview::model(&app, true).is_none());
    assert!(app.voice.camera.is_on() && app.voice.camera.capture_open());

    // The main screen draws it while it is open, as a modal layer.
    act(&mut app, CameraAction::OpenPreview);
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::CameraPreview]
    );
    let mut frame = harness.frame(main::view(
        &main::model(&app),
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(
        harness
            .texts(&mut frame)
            .iter()
            .any(|text| text == CAMERA_PREVIEW)
    );
}
