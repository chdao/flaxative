//! The Account page's scenes (Settings plan, Task 15), shared by `tests/settings_account.rs`
//! and the goldens of `tests/screenshots.rs` (each includes this file with `#[path]`): the
//! fixture user logged in on a username instance or an email one, the clock stopped, the
//! dates and the recovery kit made up. Every value a golden shows is one of the constants
//! below, which `goldens_show_only_made_up_values` checks.
#![allow(dead_code)]

use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::LocalSettings;
use flaxative_core::settings::{AccountAction, SettingsAction};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, PersistResult, SettingsTab};
use flaxative_core::{Effect, UserAction};
use fluxer_proto::models::{RecoveryKit, RecoveryKitStatus};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../../fixtures/gateway/ready.json");

/// The fixture user's address (`fixtures/gateway/ready.json`).
pub const EMAIL: &str = "charlie@example.com";
/// What it shows masked.
pub const MASKED_EMAIL: &str = "*******@example.com";
/// The clock of every scene (the screenshot suite's `NOW`).
pub const NOW: &str = "2026-11-11T14:05:00Z";
/// The password's last change: a date before yesterday.
pub const PASSWORD_CHANGED_AT: &str = "2026-10-02T16:20:00Z";
/// How the row writes it, in UTC with the account's default formats.
pub const PASSWORD_CHANGED_TEXT: &str = "Last changed: 10/2/2026, 4:20 PM";
/// The kit's creation: yesterday.
pub const KIT_CREATED_AT: &str = "2026-11-10T18:04:05Z";
pub const KIT_CREATED_TEXT: &str = "Created: Yesterday at 6:04 PM";
/// The recovery key the made-up kit holds, in the server's groups of four.
pub const RECOVERY_KEY: &str = "EXAM-PLE0-RECO-VERY-KEY0-0000-0000-0000";
/// The new kit's creation.
pub const NEW_KIT_CREATED_AT: &str = "2026-11-11T14:04:00Z";
/// The password the tests type.
pub const NEW_PASSWORD: &str = "EXAMPLE-NEW-PASSWORD";
/// The community the fixture user owns.
pub const OWNED_GUILD: &str = "Forked";
pub const OWNED_GUILD_ID: Snowflake = Snowflake(1_554_245_914_976_059_392);

/// Every value the scenes put on screen that is not a string of the original: each is
/// visibly made up.
pub const SHOWN_VALUES: [&str; 5] = [EMAIL, MASKED_EMAIL, RECOVERY_KEY, NEW_PASSWORD, OWNED_GUILD];

pub fn ts(at: &str) -> Timestamp {
    at.parse().expect("a timestamp")
}

/// The fixture user logged in after `READY`, on a username instance or an email one, the
/// clock at [`NOW`], the password last changed at [`PASSWORD_CHANGED_AT`], Settings →
/// Account open (which asks for the kit's status on a username instance).
pub fn account_app(username_sign_in: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "status-token".to_owned()),
        cached_ready: None,
    }));
    let mut well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known");
    if username_sign_in {
        well_known.features["account_identity"] = "username".into();
    }
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app.notif_settings.set_clock(Clock::Fixed(ts(NOW)));
    if let Auth::LoggedIn { user, .. } = &mut app.session.auth {
        user.password_last_changed_at = Some(ts(PASSWORD_CHANGED_AT));
    }
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::AccountSecurity,
    ))));
    app
}

/// The server's answer about the kit.
pub fn kit_status(app: &mut App, has_kit: bool) {
    app.apply(CoreEvent::Api(ApiResult::RecoveryKitStatus(
        RecoveryKitStatus {
            has_recovery_kit: has_kit,
            created_at: has_kit.then(|| ts(KIT_CREATED_AT)),
        },
    )));
}

/// `action` on the Account page, as the store takes it.
pub fn account(app: &mut App, action: AccountAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Account(action),
    )))
}

/// A username instance's page without a kit, then a new kit created from the reminder: the
/// kit modal open with [`RECOVERY_KEY`].
pub fn kit_modal_app() -> App {
    let mut app = account_app(true);
    kit_status(&mut app, false);
    account(&mut app, AccountAction::CreateKitFromReminder);
    let kit: RecoveryKit = serde_json::from_value(serde_json::json!({
        "recovery_key": RECOVERY_KEY,
        "created_at": NEW_KIT_CREATED_AT,
    }))
    .expect("a kit");
    app.apply(CoreEvent::Api(ApiResult::RecoveryKitCreated(kit)));
    app
}

/// The fixture user no longer owning [`OWNED_GUILD`]: "Delete account" opens its modal.
pub fn without_owned_guild(app: &mut App) {
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildDelete {
        id: OWNED_GUILD_ID,
        unavailable: false,
    }));
}
