//! `profile_edit::limits` (Profile plan, Task 3; spec §6.5): the avatar size, the animated
//! avatar and banner switches and the bio's maximum, resolved from the instance's limit
//! document with the account's own traits, by the original's `LimitResolver.resolve` rule
//! (not finite or negative → the fallback; floored).

use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::profile_edit::{ProfileLimits, limits};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::limits::{LimitConfig, LimitFilter, LimitRule, LimitValues};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const MIB: u64 = 1024 * 1024;

const FALLBACKS: ProfileLimits = ProfileLimits {
    avatar_max: 10 * MIB,
    animated_avatar: false,
    banner: false,
    bio_max: 320,
};

/// A logged-in store whose account has `traits`.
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
    app
}

/// A snapshot-format document (each rule lists its values as they are).
fn snapshot(rules: serde_json::Value) -> Box<LimitConfig> {
    Box::new(serde_json::from_value(json!({ "rules": rules })).expect("limit document"))
}

#[test]
fn no_document_gives_the_fallbacks() {
    let mut app = app(&[]);
    app.session.limits = None;
    assert_eq!(limits(&app.session), FALLBACKS);
}

#[test]
fn the_fixture_document_leaves_the_defaults() {
    // The discovery fixture is the wire format with one rule that sets none of these keys.
    let app = app(&["premium"]);
    assert!(app.session.limits.is_some());
    assert_eq!(limits(&app.session), FALLBACKS);
}

#[test]
fn logged_out_has_no_traits() {
    let mut app = app(&["premium"]);
    app.apply(CoreEvent::User(UserAction::Logout));
    app.session.limits = Some(snapshot(json!([
        { "id": "premium", "filters": { "traits": ["premium"] },
          "limits": { "feature_animated_avatar": 1 } }
    ])));
    assert!(!limits(&app.session).animated_avatar);
}

#[test]
fn rule_without_filters_sets_the_values() {
    let mut app = app(&[]);
    app.session.limits = Some(snapshot(json!([
        { "id": "default", "limits": {
            "avatar_max_size": MIB,
            "feature_animated_avatar": 1,
            "feature_animated_banner": 1,
            "max_bio_length": 190
        } }
    ])));
    assert_eq!(
        limits(&app.session),
        ProfileLimits {
            avatar_max: MIB,
            animated_avatar: true,
            banner: true,
            bio_max: 190,
        }
    );
}

#[test]
fn rule_by_a_trait_the_account_has() {
    let rules = json!([
        { "id": "default", "limits": { "max_bio_length": 160 } },
        { "id": "premium", "filters": { "traits": ["premium"] }, "limits": {
            "avatar_max_size": 15 * MIB,
            "feature_animated_avatar": 1,
            "feature_animated_banner": 1,
            "max_bio_length": 320
        } }
    ]);
    // Traits are compared without case.
    let mut premium = app(&["Premium"]);
    premium.session.limits = Some(snapshot(rules.clone()));
    assert_eq!(
        limits(&premium.session),
        ProfileLimits {
            avatar_max: 15 * MIB,
            animated_avatar: true,
            banner: true,
            bio_max: 320,
        }
    );

    // Another trait than the rule's.
    let mut other = app(&["staff"]);
    other.session.limits = Some(snapshot(rules));
    assert_eq!(
        limits(&other.session),
        ProfileLimits {
            avatar_max: 10 * MIB,
            animated_avatar: false,
            banner: false,
            bio_max: 160,
        },
        "a rule by a trait the account lacks does not apply"
    );
}

#[test]
fn rule_by_a_guild_feature_never_applies() {
    let mut app = app(&["premium"]);
    app.session.limits = Some(snapshot(json!([
        { "id": "guild", "filters": { "guildFeatures": ["VIP"] },
          "limits": { "feature_animated_avatar": 1, "max_bio_length": 999 } }
    ])));
    assert_eq!(limits(&app.session), FALLBACKS);
}

#[test]
fn negative_values_give_the_fallbacks() {
    let mut app = app(&[]);
    app.session.limits = Some(snapshot(json!([
        { "id": "default", "limits": {
            "avatar_max_size": -1,
            "feature_animated_avatar": -1,
            "feature_animated_banner": -5,
            "max_bio_length": -320
        } }
    ])));
    assert_eq!(limits(&app.session), FALLBACKS);
}

#[test]
fn non_finite_values_give_the_fallbacks() {
    let mut app = app(&[]);
    let values: LimitValues = [
        ("avatar_max_size".to_owned(), f64::INFINITY),
        ("feature_animated_avatar".to_owned(), f64::NAN),
        ("feature_animated_banner".to_owned(), f64::INFINITY),
        ("max_bio_length".to_owned(), f64::NAN),
    ]
    .into_iter()
    .collect();
    app.session.limits = Some(Box::new(LimitConfig {
        version: None,
        trait_definitions: Vec::new(),
        rules: vec![LimitRule {
            id: "default".to_owned(),
            filters: Some(LimitFilter::default()),
            limits: Some(values),
            overrides: None,
        }],
        defaults_hash: None,
    }));
    assert_eq!(limits(&app.session), FALLBACKS);
}

#[test]
fn fractions_are_floored() {
    let mut app = app(&[]);
    app.session.limits = Some(snapshot(json!([
        { "id": "default", "limits": {
            "avatar_max_size": 2048.9,
            "feature_animated_avatar": 0.5,
            "max_bio_length": 100.7
        } }
    ])));
    let resolved = limits(&app.session);
    assert_eq!(resolved.avatar_max, 2048);
    assert!(!resolved.animated_avatar, "0.5 floors to 0: off");
    assert_eq!(resolved.bio_max, 100);
}

#[test]
fn banner_follows_feature_animated_banner() {
    let mut app = app(&[]);
    app.session.limits = Some(snapshot(json!([
        { "id": "default", "limits": { "feature_animated_avatar": 1, "feature_animated_banner": 0 } }
    ])));
    let resolved = limits(&app.session);
    assert!(resolved.animated_avatar);
    assert!(
        !resolved.banner,
        "the avatar's switch says nothing of the banner"
    );

    app.session.limits = Some(snapshot(json!([
        { "id": "default", "limits": { "feature_animated_avatar": 0, "feature_animated_banner": 1 } }
    ])));
    let resolved = limits(&app.session);
    assert!(!resolved.animated_avatar);
    assert!(
        resolved.banner,
        "a banner at all is `feature_animated_banner`"
    );
}
