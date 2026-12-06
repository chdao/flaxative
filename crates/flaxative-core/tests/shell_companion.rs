//! Companion control and the companion apps section (Desktop shell plan, Task 15; spec §11):
//! what a status API control op does, and what the section shows.

use flaxative_core::persist::PersistResult;
use flaxative_core::shell::companion::{
    CONTROL_SWITCH, CompanionOp, CompanionSection, companion_action, companion_section,
    port_warning,
};
use flaxative_core::shell::{ShellAction, ShellEvent, ShellSettingChange};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, LocalSettings, UserAction};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

// Ids of `fixtures/gateway/ready.json`.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

const ALL_OPS: [CompanionOp; 7] = [
    CompanionOp::SetMute(true),
    CompanionOp::SetMute(false),
    CompanionOp::SetDeaf(true),
    CompanionOp::SetDeaf(false),
    CompanionOp::ToggleMute,
    CompanionOp::ToggleDeaf,
    CompanionOp::Disconnect,
];

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

/// A store with its settings loaded, logged out.
fn loaded() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app
}

/// A store with its settings loaded, logged in, after `READY`.
fn logged_in() -> App {
    let mut app = loaded();
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charles@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn set_control(app: &mut App, on: bool) {
    user(
        app,
        UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::StatusApiControl(on),
        )),
    );
}

/// What `op` maps to, by name (`UserAction` has no `PartialEq`).
fn mapped(app: &App, op: CompanionOp) -> Option<&'static str> {
    companion_action(app, op).map(|action| match action {
        UserAction::ToggleSelfMute => "toggle mute",
        UserAction::ToggleSelfDeaf => "toggle deafen",
        UserAction::LeaveVoice => "leave voice",
        _ => "something else",
    })
}

/// Runs `op` the way the runtime does: the action it maps to, if any, is applied.
fn run(app: &mut App, op: CompanionOp) -> Option<&'static str> {
    let name = mapped(app, op);
    if let Some(action) = companion_action(app, op) {
        user(app, action);
    }
    name
}

fn switches(app: &App) -> (bool, bool) {
    (
        app.machine.voice.local.self_mute,
        app.machine.voice.local.self_deaf,
    )
}

#[test]
fn control_ops_only_when_enabled() {
    // Before the settings are loaded, nothing.
    let bare = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    for op in ALL_OPS {
        assert_eq!(mapped(&bare, op), None, "{op:?} before settings");
    }

    // Off by default (spec §18 Q7): every op is ignored.
    let mut app = logged_in();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    for op in ALL_OPS {
        assert_eq!(mapped(&app, op), None, "{op:?} while off");
    }
    assert_eq!(switches(&app), (false, false));

    // On: each maps to the action the tray menu uses.
    set_control(&mut app, true);
    assert_eq!(mapped(&app, CompanionOp::ToggleMute), Some("toggle mute"));
    assert_eq!(mapped(&app, CompanionOp::ToggleDeaf), Some("toggle deafen"));
    assert_eq!(
        mapped(&app, CompanionOp::SetMute(true)),
        Some("toggle mute")
    );
    assert_eq!(
        mapped(&app, CompanionOp::SetDeaf(true)),
        Some("toggle deafen")
    );
    assert_eq!(mapped(&app, CompanionOp::Disconnect), Some("leave voice"));
    run(&mut app, CompanionOp::ToggleMute);
    assert_eq!(switches(&app), (true, false));

    // Off again: ignored again.
    set_control(&mut app, false);
    for op in ALL_OPS {
        assert_eq!(mapped(&app, op), None, "{op:?} switched off");
    }
}

#[test]
fn set_mute_is_idempotent() {
    let mut app = logged_in();
    set_control(&mut app, true);

    // Setting what already holds does nothing.
    assert_eq!(run(&mut app, CompanionOp::SetMute(false)), None);
    assert_eq!(run(&mut app, CompanionOp::SetDeaf(false)), None);
    assert_eq!(switches(&app), (false, false));

    run(&mut app, CompanionOp::SetMute(true));
    assert_eq!(switches(&app), (true, false));
    assert_eq!(run(&mut app, CompanionOp::SetMute(true)), None);
    assert_eq!(switches(&app), (true, false));

    run(&mut app, CompanionOp::SetMute(false));
    assert_eq!(switches(&app), (false, false));

    // Deafening mutes; muting a deafened user changes nothing.
    run(&mut app, CompanionOp::SetDeaf(true));
    assert_eq!(switches(&app), (true, true));
    assert_eq!(run(&mut app, CompanionOp::SetDeaf(true)), None);
    assert_eq!(run(&mut app, CompanionOp::SetMute(true)), None);
    assert_eq!(switches(&app), (true, true));

    // Undeafening restores the microphone as it was.
    run(&mut app, CompanionOp::SetDeaf(false));
    assert_eq!(switches(&app), (false, false));

    // Unmuting a deafened user undeafens too, as the mute button does.
    run(&mut app, CompanionOp::SetDeaf(true));
    run(&mut app, CompanionOp::SetMute(false));
    assert_eq!(switches(&app), (false, false));

    // Disconnecting while not in voice does nothing.
    assert_eq!(run(&mut app, CompanionOp::Disconnect), None);
}

#[test]
fn port_warning_shown_when_bind_failed() {
    assert_eq!(
        port_warning(21863),
        "The status API can't start because another program is using port 21863."
    );
    assert_eq!(CONTROL_SWITCH, "Let companion apps control your voice");

    let bare = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(companion_section(&bare), None);

    let mut app = loaded();
    assert_eq!(
        companion_section(&app),
        Some(CompanionSection {
            enabled: false,
            control: false,
            port_warning: None,
        })
    );

    // The bind failed, but the API is off: the original shows the warning only while on.
    app.apply(CoreEvent::Shell(ShellEvent::StatusApiPortInUse(Some(
        21863,
    ))));
    assert_eq!(
        companion_section(&app).and_then(|section| section.port_warning),
        None
    );

    user(&mut app, UserAction::SetStatusApiEnabled(true));
    set_control(&mut app, true);
    assert_eq!(
        companion_section(&app),
        Some(CompanionSection {
            enabled: true,
            control: true,
            port_warning: Some(
                "The status API can't start because another program is using port 21863."
                    .to_owned()
            ),
        })
    );

    // Bound at last.
    app.apply(CoreEvent::Shell(ShellEvent::StatusApiPortInUse(None)));
    assert_eq!(
        companion_section(&app).and_then(|section| section.port_warning),
        None
    );
}
