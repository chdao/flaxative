//! Messages from a second launch (Desktop shell plan, Task 10; spec §7.2, §12): the codec of
//! the single-instance channel and what the running client does with each message.

use flaxative_core::shell::instance::{InstanceCodecError, MAX_MESSAGE_BYTES};
use flaxative_core::shell::{
    ActivationToken, InstanceMessage, ShellAction, ShellCommand, ShellEvent, ShellTask,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult, SettingsTab,
    UserAction, WindowCommand,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

fn logged_out() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    app
}

fn logged_in() -> App {
    let mut app = logged_out();
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    assert!(app.session.user().is_some());
    app
}

fn message(message: InstanceMessage) -> CoreEvent {
    CoreEvent::Shell(ShellEvent::Instance(message))
}

fn windows(effects: &[Effect]) -> Vec<WindowCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Window(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn message_codec_round_trip_and_limits() {
    let messages = [
        InstanceMessage::Activate { token: None },
        InstanceMessage::Activate {
            token: Some(ActivationToken::new("kwin-1234")),
        },
        InstanceMessage::OpenUrl("fluxer://invite/forked".to_owned()),
        InstanceMessage::Task(ShellTask::OpenSettings),
        InstanceMessage::UpdateRelaunch,
    ];
    for original in messages {
        let bytes = original.encode().expect("encodes");
        assert!(bytes.len() <= MAX_MESSAGE_BYTES);
        assert_eq!(
            InstanceMessage::decode(&bytes).as_ref(),
            Ok(&original),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
    }

    // The wire shape other versions read.
    assert_eq!(
        InstanceMessage::decode(br#"{"kind":"task","task":"open-settings"}"#),
        Ok(InstanceMessage::Task(ShellTask::OpenSettings))
    );
    assert_eq!(
        InstanceMessage::decode(br#"{"kind":"activate","token":null}"#),
        Ok(InstanceMessage::Activate { token: None })
    );
    assert_eq!(
        InstanceMessage::decode(br#"{"kind":"activate"}"#),
        Ok(InstanceMessage::Activate { token: None })
    );
    assert_eq!(
        InstanceMessage::decode(br#"{"kind":"activate","token":""}"#),
        Ok(InstanceMessage::Activate { token: None }),
        "an empty token is no token"
    );
    assert_eq!(
        InstanceMessage::decode(br#"{"kind":"update_relaunch"}"#),
        Ok(InstanceMessage::UpdateRelaunch)
    );

    // Limits: at most 4 KiB, either way.
    assert_eq!(MAX_MESSAGE_BYTES, 4096);
    let long = InstanceMessage::OpenUrl(format!("fluxer://{}", "a".repeat(MAX_MESSAGE_BYTES)));
    assert_eq!(long.encode(), Err(InstanceCodecError::TooLong));
    let mut oversized = br#"{"kind":"update_relaunch"}"#.to_vec();
    oversized.resize(MAX_MESSAGE_BYTES + 1, b' ');
    assert_eq!(
        InstanceMessage::decode(&oversized),
        Err(InstanceCodecError::TooLong)
    );
    let mut padded = br#"{"kind":"update_relaunch"}"#.to_vec();
    padded.resize(MAX_MESSAGE_BYTES, b' ');
    assert_eq!(
        InstanceMessage::decode(&padded),
        Ok(InstanceMessage::UpdateRelaunch)
    );

    // Unknown kinds and tasks are refused; so are malformed messages.
    for (bytes, error) in [
        (
            &br#"{"kind":"run","command":"rm -rf ~"}"#[..],
            InstanceCodecError::UnknownKind,
        ),
        (br#"{"kind":"Activate"}"#, InstanceCodecError::UnknownKind),
        (br#"{"kind":7}"#, InstanceCodecError::UnknownKind),
        (
            br#"{"url":"fluxer://invite/x"}"#,
            InstanceCodecError::UnknownKind,
        ),
        (
            br#"{"kind":"task","task":"new-group-dm"}"#,
            InstanceCodecError::UnknownTask,
        ),
        (
            br#"{"kind":"task","task":"open-account-switcher"}"#,
            InstanceCodecError::UnknownTask,
        ),
        (br#"{"kind":"task"}"#, InstanceCodecError::Malformed),
        (br#"{"kind":"open_url"}"#, InstanceCodecError::Malformed),
        (
            br#"{"kind":"open_url","url":5}"#,
            InstanceCodecError::Malformed,
        ),
        (
            br#"{"kind":"open_url","url":"x","extra":1}"#,
            InstanceCodecError::Malformed,
        ),
        (br#"["activate"]"#, InstanceCodecError::Malformed),
        (b"", InstanceCodecError::Malformed),
        (b"\xff\xfe", InstanceCodecError::Malformed),
        (
            br#"{"kind":"activate"} trailing"#,
            InstanceCodecError::Malformed,
        ),
    ] {
        assert_eq!(
            InstanceMessage::decode(bytes),
            Err(error),
            "{}",
            String::from_utf8_lossy(bytes)
        );
    }

    // Errors name the problem, never the message.
    let error = InstanceMessage::decode(br#"{"kind":"open_url","url":"fluxer://s3cret","x":1}"#)
        .unwrap_err();
    assert!(!format!("{error:?} {error}").contains("s3cret"));
}

#[test]
fn task_names_are_the_launchers() {
    assert_eq!(ShellTask::ALL.len(), 2);
    for task in ShellTask::ALL {
        assert_eq!(ShellTask::from_name(task.name()), Some(task));
    }
    assert_eq!(ShellTask::OpenSettings.name(), "open-settings");
    // `D/JumpList.ts` `JumpListTaskId` (#942).
    assert_eq!(ShellTask::NewDirectMessage.name(), "new-dm");
    assert_eq!(
        InstanceMessage::decode(br#"{"kind":"task","task":"new-dm"}"#),
        Ok(InstanceMessage::Task(ShellTask::NewDirectMessage))
    );
    assert_eq!(ShellTask::from_name("new-group-dm"), None);
    assert_eq!(ShellTask::from_name("OPEN-SETTINGS"), None);
}

#[test]
fn activate_raises_with_its_token() {
    for mut app in [logged_out(), logged_in()] {
        let effects = app.apply(message(InstanceMessage::Activate { token: None }));
        assert_eq!(windows(&effects), vec![WindowCommand::Raise]);
        let token = ActivationToken::new("kwin-1234");
        let effects = app.apply(message(InstanceMessage::Activate {
            token: Some(token.clone()),
        }));
        assert_eq!(windows(&effects), vec![WindowCommand::Activate(token)]);
        assert!(!format!("{effects:?}").contains("kwin-1234"));
    }
}

#[test]
fn task_raises_then_opens_settings() {
    let mut app = logged_in();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Keybinds,
    ))));
    app.apply(CoreEvent::User(UserAction::CloseSettings));
    for event in [
        message(InstanceMessage::Task(ShellTask::OpenSettings)),
        CoreEvent::User(UserAction::Shell(ShellAction::Task(
            ShellTask::OpenSettings,
        ))),
    ] {
        app.apply(CoreEvent::User(UserAction::CloseSettings));
        let effects = app.apply(event);
        assert_eq!(windows(&effects), vec![WindowCommand::Raise]);
        assert_eq!(app.ui.settings, Some(SettingsTab::Keybinds), "the last tab");
    }

    // Logged out there are no settings to open: only the raise.
    let mut app = logged_out();
    let effects = app.apply(message(InstanceMessage::Task(ShellTask::OpenSettings)));
    assert_eq!(windows(&effects), vec![WindowCommand::Raise]);
    assert_eq!(app.ui.settings, None);
}

/// `--task new-dm` raises the window and opens the friend picker of a new DM, as the
/// original's `jump-list-new-dm` opens `CreateDMModal` (#942).
#[test]
fn new_dm_task_raises_then_opens_the_friend_picker() {
    let mut app = logged_in();
    for event in [
        message(InstanceMessage::Task(ShellTask::NewDirectMessage)),
        CoreEvent::User(UserAction::Shell(ShellAction::Task(
            ShellTask::NewDirectMessage,
        ))),
    ] {
        app.apply(CoreEvent::User(UserAction::CloseFriendPicker));
        let effects = app.apply(event);
        assert_eq!(windows(&effects), vec![WindowCommand::Raise]);
        let picker = app.chat.dms.picker.as_ref().expect("the friend picker");
        assert_eq!(picker.channel_id, None, "a new DM, not an add to a group");
    }

    // Logged out there is no one to message: only the raise (`Authentication.isAuthenticated`).
    let mut app = logged_out();
    let effects = app.apply(message(InstanceMessage::Task(ShellTask::NewDirectMessage)));
    assert_eq!(windows(&effects), vec![WindowCommand::Raise]);
    assert!(app.chat.dms.picker.is_none());
}

#[test]
fn update_relaunch_quits() {
    let mut app = logged_in();
    let effects = app.apply(message(InstanceMessage::UpdateRelaunch));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Shell(ShellCommand::Quit))),
        "{effects:?}"
    );
}

proptest! {
    #[test]
    fn arbitrary_message_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..5000)) {
        if let Ok(decoded) = InstanceMessage::decode(&bytes) {
            // Whatever decodes encodes again within the limit.
            let encoded = decoded.encode();
            prop_assert!(encoded.is_ok());
        }
    }

    #[test]
    fn arbitrary_json_never_panics(kind in "[a-z_]{0,16}", field in "[a-z]{0,8}", value in ".{0,64}") {
        let text = serde_json::json!({ "kind": kind, field: value }).to_string();
        let _ = InstanceMessage::decode(text.as_bytes());
    }

    #[test]
    fn arbitrary_message_through_the_store_never_panics(url in ".{0,200}", token in ".{0,64}") {
        let mut app = logged_in();
        let _ = app.apply(message(InstanceMessage::OpenUrl(url)));
        let _ = app.apply(message(InstanceMessage::Activate { token: Some(ActivationToken::new(token)) }));
    }
}
