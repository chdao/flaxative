//! Stores and views for the aggregators' unit tests (multi-instance plan, Task 11): logged-in
//! stores built from the recorded fixtures, and a view of two of them.

use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

use super::{AccountKey, ClientView};
use crate::{ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult};
use crate::{UserAction, shell::ShellEvent, shell::TrayAvailability};

const WELL_KNOWN: &str = include_str!("../../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../../fixtures/gateway/ready.json");
const MESSAGE_CREATE: &str = include_str!("../../../../fixtures/gateway/message_create.json");

/// The second account of a two-account view.
pub(crate) fn second() -> AccountKey {
    AccountKey::from_stored(2).expect("2 is a key")
}

/// Guild text channel "general" of `ready.json`: read up to `…001`, last message `…002`, one
/// mention.
pub(crate) const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The DM with Ada of `ready.json`, read up to its last message `…003`.
pub(crate) const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The last message of the DM.
pub(crate) const DM_LAST: u64 = 1_554_250_000_000_000_003;
/// "general" read to its last message.
pub(crate) const GENERAL_READ: u64 = 1_554_250_000_000_000_002;
/// Newer than any message of the fixtures.
pub(crate) const NEW: u64 = 1_554_260_000_000_000_000;

/// The data of a fixture frame.
pub(crate) fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

/// Applies a gateway dispatch.
pub(crate) fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

/// A store with its settings loaded, logged out, and a tray the platform has.
pub(crate) fn loaded() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::Shell(ShellEvent::TrayAvailability(
        TrayAvailability::Available,
    )));
    app
}

/// [`loaded`], logged in, before `READY`.
pub(crate) fn logged_in() -> App {
    let mut app = loaded();
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app
}

/// [`logged_in`] after the `READY` fixture changed by `edit`.
pub(crate) fn ready_with(edit: impl FnOnce(&mut Value)) -> App {
    let mut app = logged_in();
    let mut ready = payload(READY);
    edit(&mut ready);
    dispatch(&mut app, "READY", ready);
    assert!(app.session.user().is_some(), "READY logs in");
    app
}

/// A read state of `READY`.
pub(crate) fn read_state(channel: Snowflake, last_read: Option<u64>, mentions: u32) -> Value {
    json!({
        "id": channel.0.to_string(),
        "mention_count": mentions,
        "last_message_id": last_read.map(|id| id.to_string()),
        "last_pin_timestamp": null,
    })
}

/// `READY` with every channel read: no mention, nothing unread.
pub(crate) fn all_read(ready: &mut Value) {
    ready["read_states"] = json!([
        read_state(GENERAL, Some(GENERAL_READ), 0),
        read_state(DM, Some(DM_LAST), 0),
    ]);
}

/// `READY` with "general" unread and no mention anywhere.
pub(crate) fn general_unread(ready: &mut Value) {
    ready["read_states"] = json!([
        read_state(GENERAL, Some(1_554_250_000_000_000_001), 0),
        read_state(DM, Some(DM_LAST), 0),
    ]);
}

/// `READY` with "general" renamed to `name`.
pub(crate) fn general_named(name: &str) -> impl FnOnce(&mut Value) + '_ {
    move |ready| {
        let general = GENERAL.0.to_string();
        let mut renamed = false;
        for guild in ready["guilds"].as_array_mut().expect("guilds") {
            let Some(channels) = guild["channels"].as_array_mut() else {
                continue;
            };
            for channel in channels {
                if channel["id"].as_str() == Some(general.as_str()) {
                    channel["name"] = json!(name);
                    renamed = true;
                }
            }
        }
        assert!(renamed, "READY has \"general\"");
    }
}

/// The `MESSAGE_CREATE` fixture (Ada in "general") as a new message.
pub(crate) fn message_create() -> CoreEvent {
    let mut message = payload(MESSAGE_CREATE);
    message["id"] = json!(NEW.to_string());
    CoreEvent::Gateway(
        GatewayEvent::from_dispatch("MESSAGE_CREATE", message).expect("MESSAGE_CREATE dispatch"),
    )
}

/// Two accounts, `a1` (in front, its machine the view's) and `a2`, in that order.
pub(crate) fn two<'a>(first: &'a App, second_app: &'a App) -> ClientView<'a> {
    ClientView {
        machine: &first.machine,
        accounts: vec![(AccountKey::FIRST, first), (second(), second_app)],
        front: Some(AccountKey::FIRST),
    }
}
