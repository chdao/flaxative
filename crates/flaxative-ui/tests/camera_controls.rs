//! The camera's buttons and menu (Camera plan, Task 14; spec §10.1, inventory rows 1–8):
//! the control bar's camera button with its caret and right-click, the voice panel's camera
//! button first in its row, the DM header's video call button, the friends page's "Start
//! video call", the camera menu, and how a camera notice is shown (spec §11). The store is
//! driven through `App::apply` with the fixtures; the widgets run through iced's widget
//! protocol with the software renderer. No camera is opened: the backend's answers are
//! `CoreEvent::Camera` values.

use flaxative_core::voice::camera::limits::{
    NO_CAMERA_PERMISSION, TURN_OFF_CAMERA, TURN_ON_CAMERA, UNSUPPORTED, WAITING_FOR_CONNECTION,
    camera_limit_reached, cameras_off_above,
};
use flaxative_core::voice::camera::own::{
    CAMERA_DISCONNECTED, CAMERA_IN_USE, FAILED_TO_ENABLE, NoticeView, PERMISSION_REQUIRED,
    SOMETHING_WENT_WRONG,
};
use flaxative_core::voice::camera::{
    CameraAction, CameraButtonState, CameraDeviceInfo, CameraDisabled, CameraEnd, CameraEvent,
    CameraFailure, CameraNotice,
};
use flaxative_core::voice::{DeviceId, VoiceEvent, VoiceSettingChange};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::camera_menu::{
    self, CAMERA, CAMERA_SETTINGS, DEFAULT, MIRROR_CAMERA, MenuOrigin, PREVIEW_CAMERA,
    VIDEO_SETTINGS,
};
use flaxative_ui::screens::main::call::{self, control_bar};
use flaxative_ui::screens::main::calls::{self, dm_header};
use flaxative_ui::screens::main::{self, Message, camera_preview, friends, voice_panel};
use fluxer_proto::GatewayEvent;
use iced::widget::container;
use iced::{Point, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{
    ADA, BOB, CHARLIE, DM_ADA, GUILD, HANGOUT, READY, app_with_history, call_create, user,
    voice_state, voice_update,
};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
/// What `camera_menu` names the cameras of these tests (as a backend would list them,
/// already cleaned up).
const WEBCAM: &str = "/dev/v4l/by-id/usb-Acme_Webcam-video-index0";
const CAPTURE_CARD: &str = "/dev/v4l/by-id/usb-Elgato_Cam_Link_4K-video-index0";

fn room(app: &mut App, event: VoiceEvent) {
    app.apply(CoreEvent::Voice(event));
}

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
    room(&mut app, VoiceEvent::Connected);
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

/// The two cameras the backend lists.
fn list_cameras(app: &mut App) {
    cam(
        app,
        CameraEvent::Devices(vec![
            CameraDeviceInfo {
                id: DeviceId(WEBCAM.to_owned()),
                name: "Acme Webcam".to_owned(),
            },
            CameraDeviceInfo {
                id: DeviceId(CAPTURE_CARD.to_owned()),
                name: "Cam Link 4K".to_owned(),
            },
        ]),
    );
}

/// The camera on: previewed, its first frame, "Turn on camera", the preview closed.
fn camera_on(app: &mut App) {
    act(app, CameraAction::OpenPreview);
    cam(
        app,
        CameraEvent::Started {
            width: 1280,
            height: 720,
            fps: 30,
        },
    );
    act(app, CameraAction::TurnOn);
    act(app, CameraAction::ClosePreview);
    assert!(app.voice.camera.is_on());
}

/// Takes STREAM away: ada becomes the owner of "Forked", and `@everyone` lacks STREAM.
fn lose_permission(app: &mut App) {
    let ready: Value = serde_json::from_str(READY).expect("the READY fixture");
    let mut guild = ready["d"]["guilds"][0]["properties"].clone();
    guild["owner_id"] = json!(ADA.to_string());
    let event = GatewayEvent::from_dispatch("GUILD_UPDATE", guild).expect("a guild update");
    app.apply(CoreEvent::Gateway(event));
}

/// 26 connections in #Hangout besides charlie's.
fn crowd(app: &mut App) {
    for n in 0..26u64 {
        voice_update(
            app,
            voice_state(1_554_250_000_000_000_000 + n, &format!("c-{n}")),
        );
    }
}

/// Only the camera's messages of `hits`, the anchor of a menu opened from a click zeroed.
fn camera_messages<M>(
    hits: &[M],
    unwrap: impl Fn(&M) -> Option<&camera_menu::Message>,
) -> Vec<camera_menu::Message> {
    let mut out: Vec<camera_menu::Message> = Vec::new();
    for hit in hits {
        let Some(message) = unwrap(hit) else {
            continue;
        };
        let message = match message {
            camera_menu::Message::OpenMenu { origin, .. } => camera_menu::Message::OpenMenu {
                origin: *origin,
                anchor: Point::ORIGIN,
            },
            other => other.clone(),
        };
        if !out.contains(&message) {
            out.push(message);
        }
    }
    out
}

fn from_bar(message: &call::Message) -> Option<&camera_menu::Message> {
    match message {
        call::Message::Camera(message) => Some(message),
        _ => None,
    }
}

fn from_panel(message: &voice_panel::Message) -> Option<&camera_menu::Message> {
    match message {
        voice_panel::Message::Camera(message) => Some(message),
        _ => None,
    }
}

/// Every message a click with `button` anywhere over the control bar, centred in the
/// headless window, publishes.
fn bar_clicks(app: &App, button: mouse::Button) -> Vec<call::Message> {
    let bar = control_bar::model(app);
    let mut harness = Harness::new();
    let mut hits = Vec::new();
    for y in (260u16..340).step_by(3) {
        for x in (250u16..650).step_by(3) {
            let mut frame = harness.frame(container(control_bar::view(&bar)).center(iced::Fill));
            hits.extend(harness.click(&mut frame, Point::new(f32::from(x), f32::from(y)), button));
        }
    }
    hits
}

/// Every message a click with `button` anywhere over the voice panel publishes.
fn panel_clicks(app: &App, button: mouse::Button) -> Vec<voice_panel::Message> {
    let panel = voice_panel::model(app).expect("in voice");
    let mut harness = Harness::new();
    let mut hits = Vec::new();
    for y in (0u16..160).step_by(3) {
        for x in (0u16..240).step_by(4) {
            let mut frame = harness.frame(container(voice_panel::view(&panel)).width(240));
            hits.extend(harness.click(&mut frame, Point::new(f32::from(x), f32::from(y)), button));
        }
    }
    hits
}

fn open_menu(origin: MenuOrigin) -> camera_menu::Message {
    camera_menu::Message::OpenMenu {
        origin,
        anchor: Point::ORIGIN,
    }
}

/// What the store is told for `message`, through the main screen's update.
fn told(local: &mut Local, app: &App, message: Message) -> Vec<String> {
    main::update(local, message, app)
        .into_iter()
        .map(|action| format!("{action:?}"))
        .collect()
}

#[test]
fn button_state_and_tooltip_per_camera_button() {
    let mut app = in_call();

    // Off: "Turn on camera", the slashed camera, enabled; the voice panel's too.
    let bar = control_bar::model(&app).camera;
    assert_eq!(bar.state, CameraButtonState::Off);
    assert_eq!(bar.tooltip, TURN_ON_CAMERA);
    assert_eq!(TURN_ON_CAMERA, "Turn on camera");
    let panel = voice_panel::model(&app)
        .and_then(|panel| panel.camera)
        .expect("the panel's camera button");
    assert_eq!(panel.state, CameraButtonState::Off);
    assert_eq!(panel.tooltip, TURN_ON_CAMERA);

    // On: "Turn off camera" on both.
    camera_on(&mut app);
    let bar = control_bar::model(&app).camera;
    assert_eq!(bar.state, CameraButtonState::On);
    assert_eq!(bar.tooltip, TURN_OFF_CAMERA);
    assert_eq!(TURN_OFF_CAMERA, "Turn off camera");
    let panel = voice_panel::model(&app)
        .and_then(|panel| panel.camera)
        .expect("the panel's camera button");
    assert_eq!(panel.state, CameraButtonState::On);

    // Without STREAM, off: disabled with the original's reason.
    let mut app = in_call();
    lose_permission(&mut app);
    let bar = control_bar::model(&app).camera;
    assert_eq!(
        bar.state,
        CameraButtonState::Disabled(CameraDisabled::NoPermission)
    );
    assert_eq!(bar.tooltip, NO_CAMERA_PERMISSION);
    assert_eq!(
        NO_CAMERA_PERMISSION,
        "You can't turn on your camera in this channel"
    );

    // More than 25 in the channel: "Cameras are off above 25 participants".
    let mut app = in_call();
    crowd(&mut app);
    let bar = control_bar::model(&app).camera;
    assert_eq!(
        bar.state,
        CameraButtonState::Disabled(CameraDisabled::TooManyParticipants)
    );
    assert_eq!(bar.tooltip, cameras_off_above());
    assert_eq!(bar.tooltip, "Cameras are off above 25 participants");

    // 25 others with a camera on: the camera limit (on the panel; the bar, with 26 in the
    // channel, says there are too many first).
    let mut app = in_call();
    for n in 0..25u64 {
        let mut state = voice_state(1_554_250_000_000_000_000 + n, &format!("c-{n}"));
        state["self_video"] = true.into();
        voice_update(&mut app, state);
    }
    let panel = voice_panel::model(&app)
        .and_then(|panel| panel.camera)
        .expect("the panel's camera button");
    assert_eq!(
        panel.state,
        CameraButtonState::Disabled(CameraDisabled::CameraLimit)
    );
    assert_eq!(panel.tooltip, camera_limit_reached());
    assert_eq!(
        panel.tooltip,
        "Camera limit reached — up to 25 people can share video in this channel."
    );

    // No capture back end in this build: disabled, saying so.
    let mut app = in_call();
    cam(&mut app, CameraEvent::Failed(CameraFailure::Unsupported));
    let bar = control_bar::model(&app).camera;
    assert_eq!(
        bar.state,
        CameraButtonState::Disabled(CameraDisabled::Unsupported)
    );
    assert_eq!(bar.tooltip, UNSUPPORTED);

    // While connecting, the panel's says "Waiting for connection...".
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let panel = voice_panel::model(&app)
        .and_then(|panel| panel.camera)
        .expect("the panel's camera button");
    assert_eq!(
        panel.state,
        CameraButtonState::Disabled(CameraDisabled::NotConnected)
    );
    assert_eq!(panel.tooltip, WAITING_FOR_CONNECTION);
    assert_eq!(WAITING_FOR_CONNECTION, "Waiting for connection...");
}

#[test]
fn click_off_opens_preview_click_on_turns_off() {
    let mut app = in_call();

    // Off: a click on the bar's button, or the panel's, opens the preview.
    let bar = camera_messages(&bar_clicks(&app, mouse::Button::Left), from_bar);
    assert!(bar.contains(&camera_menu::Message::OpenPreview), "{bar:?}");
    assert!(!bar.contains(&camera_menu::Message::TurnOff));
    let panel = camera_messages(&panel_clicks(&app, mouse::Button::Left), from_panel);
    assert_eq!(panel, [camera_menu::Message::OpenPreview]);
    let mut local = Local::default();
    assert_eq!(
        told(
            &mut local,
            &app,
            Message::Call(call::Message::Camera(camera_menu::Message::OpenPreview))
        ),
        ["Camera(OpenPreview)"]
    );
    assert_eq!(
        told(
            &mut local,
            &app,
            Message::Voice(voice_panel::Message::Camera(
                camera_menu::Message::OpenPreview
            ))
        ),
        ["Camera(OpenPreview)"]
    );

    // On: the click turns it off, without the preview.
    camera_on(&mut app);
    let bar = camera_messages(&bar_clicks(&app, mouse::Button::Left), from_bar);
    assert!(bar.contains(&camera_menu::Message::TurnOff), "{bar:?}");
    assert!(!bar.contains(&camera_menu::Message::OpenPreview));
    let panel = camera_messages(&panel_clicks(&app, mouse::Button::Left), from_panel);
    assert_eq!(panel, [camera_menu::Message::TurnOff]);
    assert_eq!(
        told(
            &mut local,
            &app,
            Message::Call(call::Message::Camera(camera_menu::Message::TurnOff))
        ),
        ["Camera(TurnOff)"]
    );

    // The DM call's control bar too.
    assert_eq!(
        told(
            &mut local,
            &app,
            Message::Calls(calls::Message::Controls(call::Message::Camera(
                camera_menu::Message::TurnOff
            )))
        ),
        ["Camera(TurnOff)"]
    );
}

#[test]
fn disabled_button_emits_nothing() {
    let mut app = in_call();
    lose_permission(&mut app);

    // Neither a click nor a right-click on the bar's button or the panel's does anything;
    // the bar's caret still opens the menu, as the original's (it has no disabled state).
    let left = camera_messages(&bar_clicks(&app, mouse::Button::Left), from_bar);
    assert_eq!(left, [open_menu(MenuOrigin::ControlBar)], "{left:?}");
    assert!(camera_messages(&bar_clicks(&app, mouse::Button::Right), from_bar).is_empty());
    for button in [mouse::Button::Left, mouse::Button::Right] {
        assert!(camera_messages(&panel_clicks(&app, button), from_panel).is_empty());
    }
}

#[test]
fn caret_and_right_click_open_menu() {
    let app = in_call();

    // The caret (a left click) and a right-click on the bar's button open the menu.
    let left = camera_messages(&bar_clicks(&app, mouse::Button::Left), from_bar);
    assert!(
        left.contains(&open_menu(MenuOrigin::ControlBar)),
        "{left:?}"
    );
    let right = camera_messages(&bar_clicks(&app, mouse::Button::Right), from_bar);
    assert_eq!(right, [open_menu(MenuOrigin::ControlBar)]);
    // The panel's button: a right-click.
    let right = camera_messages(&panel_clicks(&app, mouse::Button::Right), from_panel);
    assert_eq!(right, [open_menu(MenuOrigin::Panel)]);

    // The caret's tooltip.
    assert_eq!(CAMERA_SETTINGS, "Camera settings");

    // Opening it, from either.
    let mut local = Local::default();
    assert!(camera_menu::menu(&app, &local.camera).is_none());
    for origin in [MenuOrigin::ControlBar, MenuOrigin::Panel] {
        assert!(
            told(
                &mut local,
                &app,
                Message::Camera(camera_menu::Message::OpenMenu {
                    origin,
                    anchor: Point::new(10.0, 20.0),
                })
            )
            .is_empty()
        );
        assert!(camera_menu::menu(&app, &local.camera).is_some());
        assert!(
            told(
                &mut local,
                &app,
                Message::Camera(camera_menu::Message::CloseMenu)
            )
            .is_empty()
        );
        assert!(local.camera.menu.is_none());
    }

    // It draws over the main screen.
    told(
        &mut local,
        &app,
        Message::Call(call::Message::Camera(camera_menu::Message::OpenMenu {
            origin: MenuOrigin::ControlBar,
            anchor: Point::new(600.0, 300.0),
        })),
    );
    assert!(local.camera.menu.is_some());
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &main::model(&app),
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let texts = harness.texts(&mut frame);
    for row in [CAMERA, MIRROR_CAMERA, PREVIEW_CAMERA, VIDEO_SETTINGS] {
        assert!(texts.iter().any(|text| text == row), "{row} in {texts:?}");
    }
}

#[test]
fn menu_rows_and_device_radio() {
    let mut app = in_call();
    let mut local = Local::default();
    let open = |local: &mut Local, app: &App| {
        told(
            local,
            app,
            Message::Camera(camera_menu::Message::OpenMenu {
                origin: MenuOrigin::ControlBar,
                anchor: Point::ORIGIN,
            }),
        );
        camera_menu::menu(app, &local.camera).expect("the menu is open")
    };

    // No camera listed: "Default" alone, and the hint says "Default".
    let menu = open(&mut local, &app);
    assert_eq!(
        menu.labels(),
        [
            CAMERA,
            DEFAULT,
            MIRROR_CAMERA,
            PREVIEW_CAMERA,
            VIDEO_SETTINGS
        ]
    );
    assert_eq!(
        (
            CAMERA,
            DEFAULT,
            MIRROR_CAMERA,
            PREVIEW_CAMERA,
            VIDEO_SETTINGS
        ),
        (
            "Camera",
            "Default",
            "Mirror camera",
            "Preview camera",
            "Video settings"
        )
    );
    assert_eq!(menu.devices.hint, DEFAULT);
    assert!(menu.mirror, "\"Mirror camera\" is on by default");

    // Two cameras: "Default" first (selected, its hint the first camera), then each by name.
    list_cameras(&mut app);
    let menu = open(&mut local, &app);
    assert_eq!(
        menu.labels(),
        [
            CAMERA,
            DEFAULT,
            "Acme Webcam",
            "Cam Link 4K",
            MIRROR_CAMERA,
            PREVIEW_CAMERA,
            VIDEO_SETTINGS
        ]
    );
    let selected: Vec<(&str, bool)> = menu
        .devices
        .options
        .iter()
        .map(|option| (option.label.as_str(), option.selected))
        .collect();
    assert_eq!(
        selected,
        [
            ("Default", true),
            ("Acme Webcam", false),
            ("Cam Link 4K", false)
        ]
    );
    assert_eq!(menu.devices.hint, "Acme Webcam");

    // Choosing the capture card: stored, the menu stays open; its radio is the one now.
    let card = DeviceId(CAPTURE_CARD.to_owned());
    let actions = main::update(
        &mut local,
        Message::Camera(camera_menu::Message::SelectDevice(card.clone())),
        &app,
    );
    assert_eq!(
        actions
            .iter()
            .map(|action| format!("{action:?}"))
            .collect::<Vec<_>>(),
        [format!(
            "{:?}",
            UserAction::Camera(CameraAction::SelectDevice(card.clone()))
        )]
    );
    assert!(local.camera.menu.is_some());
    for action in actions {
        user(&mut app, action);
    }
    let menu = camera_menu::menu(&app, &local.camera).expect("still open");
    assert_eq!(menu.devices.hint, "Cam Link 4K");
    assert!(
        menu.devices
            .options
            .iter()
            .any(|option| option.id == card && option.selected)
    );

    // A stored camera that is gone: "Default" is what is used, the choice kept.
    cam(
        &mut app,
        CameraEvent::Devices(vec![CameraDeviceInfo {
            id: DeviceId(WEBCAM.to_owned()),
            name: "Acme Webcam".to_owned(),
        }]),
    );
    let menu = camera_menu::menu(&app, &local.camera).expect("still open");
    assert_eq!(menu.devices.hint, "Acme Webcam");
    assert!(menu.devices.options[0].selected);
    assert_eq!(app.machine.voice.settings.video_device, card);

    // "Mirror camera" writes the setting and leaves the menu open.
    assert_eq!(
        told(
            &mut local,
            &app,
            Message::Camera(camera_menu::Message::SetMirror(false))
        ),
        [format!(
            "{:?}",
            UserAction::SetVoiceSetting(VoiceSettingChange::MirrorCamera(false))
        )]
    );
    assert!(local.camera.menu.is_some());

    // "Preview camera" opens the preview and closes the menu.
    assert_eq!(
        told(
            &mut local,
            &app,
            Message::Camera(camera_menu::Message::OpenPreview)
        ),
        ["Camera(OpenPreview)"]
    );
    assert!(local.camera.menu.is_none());

    // "Video settings": Settings → Voice & video, the menu closed.
    open(&mut local, &app);
    assert_eq!(
        told(
            &mut local,
            &app,
            Message::Camera(camera_menu::Message::OpenSettings)
        ),
        ["OpenSettings(Some(VoiceVideo))"]
    );
    assert!(local.camera.menu.is_none());
}

#[test]
fn voice_panel_has_no_participant_limit() {
    let mut app = in_call();
    crowd(&mut app);
    // The bar's button refuses above 25 participants; the panel's does not (row 6), and its
    // button is first in the media row.
    assert_eq!(
        control_bar::model(&app).camera.state,
        CameraButtonState::Disabled(CameraDisabled::TooManyParticipants)
    );
    let panel = voice_panel::model(&app).expect("in voice");
    let camera = panel.camera.as_ref().expect("the panel's camera button");
    assert_eq!(camera.state, CameraButtonState::Off);
    assert_eq!(camera.tooltip, TURN_ON_CAMERA);
    let hits = camera_messages(&panel_clicks(&app, mouse::Button::Left), from_panel);
    assert_eq!(hits, [camera_menu::Message::OpenPreview]);

    // The camera is the first cell of the media section: left of the screen share button.
    let mut harness = Harness::new();
    let mut first = None;
    'rows: for y in (0u16..160).step_by(2) {
        for x in (0u16..240).step_by(2) {
            let mut frame = harness.frame(container(voice_panel::view(&panel)).width(240));
            let hits = harness.click(
                &mut frame,
                Point::new(f32::from(x), f32::from(y)),
                mouse::Button::Left,
            );
            if let Some(hit) = hits.into_iter().find(|hit| {
                matches!(
                    hit,
                    voice_panel::Message::Camera(_) | voice_panel::Message::ScreenShare(_)
                )
            }) {
                first = Some(hit);
                break 'rows;
            }
        }
    }
    assert!(
        matches!(first, Some(voice_panel::Message::Camera(_))),
        "{first:?}"
    );
}

/// Logged in as charlie, the DM with ada open.
fn in_dm() -> App {
    let mut app = app_with_history(Vec::new());
    user(&mut app, UserAction::SelectGuild(None));
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    app
}

#[test]
fn dm_header_labels() {
    // A guild channel has no video call button.
    assert_eq!(dm_header::video_button_model(&in_call()), None);

    // No call: "Start video call", which starts the call (it does not turn the camera on).
    let mut app = in_dm();
    let button = dm_header::video_button_model(&app).expect("the video call button");
    assert_eq!(button.label, dm_header::START_VIDEO_CALL);
    assert_eq!(button.label, "Start video call");
    assert!(!button.in_call);
    assert_eq!(button.message, calls::Message::Start(DM_ADA));

    // A call with ada in it: "Join video call (1 participant)", then with bob too.
    call_create(&mut app, &[ADA], &[]);
    let button = dm_header::video_button_model(&app).expect("the video call button");
    assert_eq!(button.label, "Join video call (1 participant)");
    assert_eq!(button.message, calls::Message::Accept(DM_ADA));
    call_create(&mut app, &[ADA, BOB], &[]);
    let button = dm_header::video_button_model(&app).expect("the video call button");
    assert_eq!(button.label, "Join video call (2 participants)");

    // A call nobody is in yet (only rung): "Join video call".
    let mut rung = in_dm();
    call_create(&mut rung, &[], &[ADA]);
    let button = dm_header::video_button_model(&rung).expect("the video call button");
    assert_eq!(button.label, dm_header::JOIN_VIDEO_CALL);
    assert_eq!(button.label, "Join video call");

    // In the call: "Turn on camera" toggles the camera without the preview; on, "Turn off
    // camera", drawn selected.
    user(&mut app, UserAction::AcceptCall(DM_ADA));
    // The server's answer for a DM call has no guild (`fixtures/gateway/voice_server_update.json`
    // without its `guild_id`).
    let event = GatewayEvent::from_dispatch(
        "VOICE_SERVER_UPDATE",
        json!({
            "token": "fixture.livekit.jwt",
            "endpoint": "wss://fluxer.example/livekit",
            "channel_id": DM_ADA.to_string(),
            "connection_id": MINE,
        }),
    )
    .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    room(&mut app, VoiceEvent::Connected);
    let button = dm_header::video_button_model(&app).expect("the video call button");
    assert_eq!(button.label, TURN_ON_CAMERA);
    assert!(!button.in_call);
    assert_eq!(button.message, calls::Message::ToggleCamera);
    assert_eq!(
        calls::Message::ToggleCamera
            .into_action()
            .map(|action| format!("{action:?}")),
        Some(format!("{:?}", UserAction::Camera(CameraAction::Toggle)))
    );
    camera_on(&mut app);
    let button = dm_header::video_button_model(&app).expect("the video call button");
    assert_eq!(button.label, TURN_OFF_CAMERA);
    assert!(button.in_call, "drawn selected while the camera is on");

    // Drawn in the header, after the voice call button.
    let app = in_dm();
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &main::model(&app),
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let mut seen = Vec::new();
    for x in (250u16..1024).step_by(4) {
        for message in harness.click(
            &mut frame,
            Point::new(f32::from(x), 24.0),
            mouse::Button::Left,
        ) {
            if let Message::Calls(message) = message {
                seen.push(message);
            }
        }
    }
    assert!(seen.contains(&calls::Message::Start(DM_ADA)), "{seen:?}");
}

#[test]
fn friends_more_menu_starts_video_call() {
    let app = in_dm();
    let menu = friends::more_menu(&app, fluxer_proto::Snowflake(ADA));
    let rows: Vec<(&str, &str)> = menu
        .groups
        .iter()
        .flatten()
        .map(|item| (item.id.as_str(), item.label.as_str()))
        .collect();
    // `FriendListItem.tsx:206-216`: "Start voice call", "Start video call", then "Remove
    // friend".
    assert_eq!(
        rows,
        [
            ("start-voice-call", "Start voice call"),
            ("start-video-call", "Start video call"),
            ("remove-friend", "Remove friend"),
        ]
    );
    let video = menu
        .groups
        .iter()
        .flatten()
        .find(|item| item.id.as_str() == "start-video-call")
        .expect("the row");
    assert_eq!(
        format!("{:?}", video.kind),
        format!(
            "{:?}",
            flaxative_core::menus::MenuItemKind::Action(UserAction::StartCall(DM_ADA))
        )
    );
}

#[test]
fn notice_to_modal_or_toast() {
    // The core's notices, as spec §11 shows them.
    assert_eq!(
        CameraNotice::PermissionRequired.view(),
        NoticeView::Modal {
            title: PERMISSION_REQUIRED,
            body: flaxative_core::voice::camera::own::permission_required_body(),
        }
    );
    assert_eq!(
        CameraNotice::EnableFailed.view(),
        NoticeView::Modal {
            title: SOMETHING_WENT_WRONG,
            body: FAILED_TO_ENABLE.to_owned(),
        }
    );

    // The system refuses the camera: the modal "Camera permission required"; its X sends
    // `DismissVoiceError`, which clears it.
    let mut app = in_call();
    act(&mut app, CameraAction::Toggle);
    cam(&mut app, CameraEvent::Failed(CameraFailure::NotAllowed));
    let modal = camera_preview::notice_modal(&app).expect("the permission modal");
    assert_eq!(modal.title, "Camera permission required");
    assert_eq!(
        modal.description,
        "Fluxer needs access to your camera. Allow camera access in your operating system \
         privacy settings and restart the app."
    );
    let local = Local::default();
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::CameraNotice]
    );
    assert_eq!(
        Message::CameraNotice
            .into_action()
            .map(|action| format!("{action:?}")),
        Some("DismissVoiceError".to_owned())
    );
    user(&mut app, UserAction::DismissVoiceError);
    assert!(camera_preview::notice_modal(&app).is_none());

    // The camera unplugged while on: a toast, once.
    let mut app = in_call();
    let mut local = Local::default();
    camera_on(&mut app);
    assert_eq!(camera_preview::take_toast(&mut local.camera, &app), None);
    cam(
        &mut app,
        CameraEvent::Ended {
            reason: CameraEnd::DeviceLost,
        },
    );
    assert!(camera_preview::notice_modal(&app).is_none(), "not a modal");
    assert_eq!(
        camera_preview::take_toast(&mut local.camera, &app).as_deref(),
        Some(CAMERA_DISCONNECTED)
    );
    assert_eq!(CAMERA_DISCONNECTED, "Your camera was disconnected.");
    assert_eq!(camera_preview::take_toast(&mut local.camera, &app), None);

    // In use, from the shortcut: the "in use" line as a toast.
    let mut app = in_call();
    act(&mut app, CameraAction::Toggle);
    cam(&mut app, CameraEvent::Failed(CameraFailure::Busy));
    assert_eq!(
        camera_preview::take_toast(&mut local.camera, &app).as_deref(),
        Some(CAMERA_IN_USE)
    );

    // The shell shows a new camera toast with the menus' toast.
    let mut app = in_call();
    let mut local = Local::default();
    camera_on(&mut app);
    cam(
        &mut app,
        CameraEvent::Ended {
            reason: CameraEnd::DeviceLost,
        },
    );
    main::sync_camera(&mut local, &app);
    assert_eq!(local.account.menus.toast(0), Some(CAMERA_DISCONNECTED));
}
