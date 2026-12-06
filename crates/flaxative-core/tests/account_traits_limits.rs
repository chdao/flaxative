//! Every limit the client resolves uses the signed-in account's traits (#1100): a rule of
//! the instance by trait (`premium`) applies to an account that has it, wherever the limit
//! is read (chat, group DMs, voice), not only in the profile form.

use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const MIB: u64 = 1024 * 1024;

/// A logged-in store whose account has `traits`, with a premium rule raising several keys.
fn app(traits: &[&str]) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    ready.user.traits = traits.iter().map(|t| (*t).to_owned()).collect();
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "max_message_length": 2000,
            "max_group_dm_recipients": 10,
            "avatar_max_size": 10 * MIB
        } },
        { "id": "premium", "filters": { "traits": ["premium"] }, "limits": {
            "max_message_length": 4000,
            "max_group_dm_recipients": 25,
            "avatar_max_size": 15 * MIB,
            "feature_voice_entrance_sounds": 1,
            "feature_higher_video_quality": 1
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
    app
}

#[test]
fn session_traits_are_the_accounts() {
    let premium = app(&["premium", "staff"]);
    assert_eq!(
        premium.session.traits().into_iter().collect::<Vec<_>>(),
        ["premium", "staff"]
    );
    let mut signed_out = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    signed_out.session.limits = premium.session.limits.clone();
    assert!(signed_out.session.traits().is_empty());
}

#[test]
fn a_trait_rule_applies_everywhere() {
    let premium = app(&["premium"]);
    let chat = flaxative_core::chat::limits(&premium);
    assert_eq!(chat.max_message_length, 4000);
    assert_eq!(chat.max_group_dm_recipients, 25);
    assert_eq!(
        flaxative_core::chat::dms::group_icon_max_size(&premium),
        15 * MIB
    );
    assert!(flaxative_core::voice::entrance_sounds_enabled(
        &premium.session
    ));
    assert!(flaxative_core::voice::stream::entitlement(&premium).higher_quality);
}

#[test]
fn without_the_trait_the_rule_does_not_apply() {
    let free = app(&["staff"]);
    let chat = flaxative_core::chat::limits(&free);
    assert_eq!(chat.max_message_length, 2000);
    assert_eq!(chat.max_group_dm_recipients, 10);
    assert_eq!(
        flaxative_core::chat::dms::group_icon_max_size(&free),
        10 * MIB
    );
    assert!(!flaxative_core::voice::entrance_sounds_enabled(
        &free.session
    ));
    assert!(!flaxative_core::voice::stream::entitlement(&free).higher_quality);
}
