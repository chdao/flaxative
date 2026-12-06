//! A visible indication whenever the camera's capture is open (Camera plan, Task 17; spec
//! §13.3): the preview modal; or the control bar button and the own tile; or, away from the
//! call view, the voice panel; or, with the window hidden, the tray's "Turn off camera" row
//! and the tooltip suffix. A table over the camera's state × the window shown or hidden ×
//! the call view shown or not × a tray or none, driven through `App::apply` with the
//! scrubbed fixtures in `fixtures/`. Without a tray a hidden window is revealed by the
//! window rule (`D/DesktopTray.ts:594-600`), so the tray is never the answer there.

use flaxative_core::persist::PersistResult;
use flaxative_core::shell::tray::tray_model;
use flaxative_core::shell::{
    ShellAction, ShellEvent, TrayAction, TrayAvailability, TrayItem, WindowRequest,
};
use flaxative_core::voice::camera::{
    CameraAction, CameraEvent, CameraFailure, CameraId, Indication, LocalPublication, indication,
};
use flaxative_core::voice::{TrackSource, VoiceCommand, VoiceConnection, VoiceEvent};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, UserAction, WindowCommand,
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

fn camera(app: &mut App, action: CameraAction) -> Vec<Effect> {
    user(app, UserAction::Camera(action))
}

fn window(app: &mut App, request: WindowRequest) -> Vec<Effect> {
    user(app, UserAction::Shell(ShellAction::Window(request)))
}

fn tray(app: &mut App, availability: TrayAvailability) -> Vec<Effect> {
    app.apply(CoreEvent::Shell(ShellEvent::TrayAvailability(availability)))
}

fn window_commands(effects: &[Effect]) -> Vec<WindowCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Window(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

/// Settings loaded, a tray, logged in, connected to "Hangout" through the voice reducers.
fn connected() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    tray(&mut app, TrayAvailability::Available);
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
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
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
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app
}

/// The own camera's states of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CameraCase {
    Off,
    /// The preview is open; the camera is not on.
    Preview,
    /// The preview failed: it shows the error, the capture is closed.
    PreviewFailed,
    /// Turned on; the room has not confirmed the publication.
    Starting,
    /// The room confirmed the publication.
    Live,
    /// Live, and the preview is open again (from the camera menu).
    LiveWithPreview,
}

const CAMERA_CASES: [CameraCase; 6] = [
    CameraCase::Off,
    CameraCase::Preview,
    CameraCase::PreviewFailed,
    CameraCase::Starting,
    CameraCase::Live,
    CameraCase::LiveWithPreview,
];

fn go_live(app: &mut App) {
    camera(app, CameraAction::Toggle);
    let effects = app.apply(CoreEvent::Camera(CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }));
    let id: CameraId = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Voice(VoiceCommand::PublishCamera { id, .. }) => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no camera publication in {effects:#?}"));
    app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: "TR_my_camera".to_owned(),
        source: TrackSource::Camera,
        publication: LocalPublication::Camera(id),
    }));
    assert!(app.voice.camera.is_published());
}

fn set_camera(app: &mut App, case: CameraCase) {
    match case {
        CameraCase::Off => {}
        CameraCase::Preview => {
            camera(app, CameraAction::OpenPreview);
        }
        CameraCase::PreviewFailed => {
            camera(app, CameraAction::OpenPreview);
            app.apply(CoreEvent::Camera(CameraEvent::Failed(CameraFailure::Busy)));
            assert!(app.voice.camera.preview_open());
        }
        CameraCase::Starting => {
            camera(app, CameraAction::Toggle);
            assert!(app.voice.camera.is_on() && !app.voice.camera.is_published());
        }
        CameraCase::Live => go_live(app),
        CameraCase::LiveWithPreview => {
            go_live(app);
            camera(app, CameraAction::OpenPreview);
        }
    }
}

/// Hides the window as closing it to the tray does; without a tray (`tray_lost`) the tray
/// then goes away and the window rule reveals the window.
fn hide_window(app: &mut App, tray_lost: bool) {
    let effects = window(app, WindowRequest::CloseRequested);
    assert_eq!(window_commands(&effects), vec![WindowCommand::Hide]);
    window(app, WindowRequest::Hidden);
    user(app, UserAction::WindowVisible(false));
    if tray_lost {
        let effects = tray(app, TrayAvailability::NoHost);
        assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
        window(app, WindowRequest::Shown);
        user(app, UserAction::WindowVisible(true));
    }
}

/// Whether a tray shows the camera: there is one, with the row and the tooltip suffix.
fn tray_shows_camera(app: &App) -> bool {
    app.machine.shell.tray == Some(TrayAvailability::Available)
        && tray_model(&flaxative_core::ClientView::solo(app)).is_some_and(|model| {
            model.tooltip.ends_with(" - Camera on")
                && model.menu.iter().any(|item| {
                    matches!(
                        item,
                        TrayItem::Action {
                            action: TrayAction::TurnOffCamera,
                            label,
                            enabled: true,
                        } if label == "Turn off camera"
                    )
                })
        })
}

#[test]
fn indication_exists_whenever_capture_is_open() {
    let mut cases = 0;
    for case in CAMERA_CASES {
        for hide in [false, true] {
            for has_tray in [true, false] {
                for call_view_shown in [false, true] {
                    let name = format!(
                        "{case:?}, window {}, tray {has_tray}, call view {call_view_shown}",
                        if hide { "hidden" } else { "shown" }
                    );
                    let mut app = connected();
                    if !has_tray && !hide {
                        tray(&mut app, TrayAvailability::NoHost);
                    }
                    set_camera(&mut app, case);
                    if hide {
                        hide_window(&mut app, !has_tray);
                    }
                    let window_shown = app.machine.shell.window.shown();
                    // Without a tray the window is never left hidden.
                    assert_eq!(window_shown, !(hide && has_tray), "{name}");

                    let got = indication(&app, window_shown, call_view_shown);
                    let capture_open = app.voice.camera.capture_open();

                    // The rule: never `None` while the capture is open, `None` otherwise.
                    assert_eq!(got.is_some(), capture_open, "{name}: {got:?}");
                    // The tray answers only with the window hidden, and only when it shows
                    // the camera; never without a tray.
                    if got == Some(Indication::Tray) {
                        assert!(!window_shown, "{name}");
                        assert!(has_tray, "{name}");
                        assert!(tray_shows_camera(&app), "{name}");
                    }
                    // While the camera is on and the tray is there, it shows the camera.
                    assert_eq!(
                        tray_shows_camera(&app),
                        has_tray && app.voice.camera.is_on(),
                        "{name}"
                    );

                    // And exactly which one.
                    let in_window = if call_view_shown {
                        Indication::ControlBarAndTile
                    } else {
                        Indication::VoicePanel
                    };
                    // Hiding the window closed the preview (spec §16 D10); without a tray
                    // the window came back without it.
                    let preview_left = case == CameraCase::LiveWithPreview && !hide;
                    let expected = match case {
                        CameraCase::Off | CameraCase::PreviewFailed => None,
                        CameraCase::Preview if hide => None,
                        CameraCase::Preview => Some(Indication::PreviewModal),
                        _ if preview_left => Some(Indication::PreviewModal),
                        CameraCase::Starting | CameraCase::Live | CameraCase::LiveWithPreview => {
                            Some(if window_shown {
                                in_window
                            } else {
                                Indication::Tray
                            })
                        }
                    };
                    assert_eq!(got, expected, "{name}");
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 48);
}

#[test]
fn nothing_is_indicated_while_the_capture_is_closed() {
    let mut app = connected();
    for (window_shown, call_view_shown) in [(true, true), (true, false), (false, false)] {
        assert_eq!(indication(&app, window_shown, call_view_shown), None);
    }
    // Turned off: closed at once, nothing left to show.
    camera(&mut app, CameraAction::Toggle);
    assert!(indication(&app, true, true).is_some());
    camera(&mut app, CameraAction::Toggle);
    assert!(!app.voice.camera.capture_open());
    assert_eq!(indication(&app, true, true), None);
    assert_eq!(indication(&app, false, false), None);
}
