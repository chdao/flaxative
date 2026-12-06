//! Synced trusted domains and the synced "Hide muted channels by default" (Daily use plan,
//! Task 22c; spec §3.1, §17 Q2, §17 Q8; #417).
//!
//! The trusted domains are the account's `user_settings.trusted_domains`, written whole with
//! `PATCH /users/@me/settings` (`feat/trusted_domain/state/TrustedDomain.ts`); a list kept
//! in the local settings file by an earlier version is merged into the account's once and
//! then dropped from the file. "Hide muted channels by default" is the account's
//! `default_hide_muted_channels` (`S/user/UserRequestSchemas.ts:387`), and "apply to all
//! communities" sets every guild's `hide_muted_channels` (`AdvancedChatControls.tsx:650-710`).

use flaxative_core::AccountLocal;
use flaxative_core::chat::links::trusts_all_links;
use flaxative_core::chat::settings::display;
use flaxative_core::chat::{ChatSettingChange, ChatSettings};
use flaxative_core::voice::StoredValue;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    LocalSettings, PersistOp, PersistResult, UserAction,
};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, UserSettings, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// The `READY` fixture with these fields added to its user settings.
fn ready_with(fields: &Value) -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    // The server's raw JSON, with the fields replaced (some of them deliberately malformed).
    let mut settings = serde_json::to_value(&ready.user_settings).expect("settings");
    for (key, value) in fields.as_object().expect("an object") {
        settings[key] = value.clone();
    }
    ready.user_settings = UserSettings::from(settings);
    ready
}

/// The account's settings after a change: the fixture's, with these fields.
fn account_settings(fields: &Value) -> UserSettings {
    ready_with(fields).user_settings
}

fn local_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

/// Loaded from `settings`, logged in; returns the effects of `READY` too.
fn app_ready(settings: LocalSettings, ready: ReadyPayload) -> (App, Vec<Effect>) {
    let mut app = logged_in(settings);
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    (app, effects)
}

/// Loaded from `settings` and logged in, the live `READY` not there yet.
fn logged_in(settings: LocalSettings) -> App {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    logged_in_to(settings, well_known)
}

/// [`logged_in`] with this discovery document.
fn logged_in_to(settings: LocalSettings, well_known: WellKnown) -> App {
    let mut app = new_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn patches(effects: &[Effect]) -> Vec<(EffectId, UserSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PatchUserSettings(patch),
            } => Some((*id, (**patch).clone())),
            _ => None,
        })
        .collect()
}

fn saved(effects: &[Effect]) -> Vec<AccountLocal> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveAccountLocal(settings)) => {
                Some(settings.as_ref().clone())
            }
            _ => None,
        })
        .collect()
}

fn opened(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::OpenUrl(_)))
        .count()
}

/// Opens `url`; whether it opened at once (else the warning is up, and is dismissed).
fn opens_at_once(app: &mut App, url: &str) -> bool {
    let effects = app.apply(user(UserAction::OpenExternal {
        url: url.to_owned(),
    }));
    let at_once = opened(&effects) == 1;
    assert_eq!(at_once, app.chat.link_warning.is_none(), "{url}");
    app.apply(user(UserAction::CancelExternal));
    at_once
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|entry| (*entry).to_owned()).collect()
}

fn failed(id: EffectId) -> CoreEvent {
    CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    }
}

#[test]
fn trusted_domains_synced_merge_once() {
    // A file from an earlier version keeps its own list; the account has another.
    let mut file = local_settings();
    file.chat.trusted_domains = strings(&["docs.example.org", "example.com", ""]);
    let (mut app, effects) = app_ready(
        file,
        ready_with(&json!({"trusted_domains": ["example.com", "*.forked.dev"]})),
    );
    // Merged into the account's list once: the account's first, then what it lacked (an
    // empty entry the server would refuse is dropped).
    let sent = patches(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    let (merge_id, patch) = &sent[0];
    assert_eq!(
        patch,
        &UserSettingsPatch {
            trusted_domains: Some(strings(&[
                "example.com",
                "*.forked.dev",
                "docs.example.org"
            ])),
            ..UserSettingsPatch::default()
        }
    );
    // Shown at once; the file keeps the local list until the account has it (a quit
    // before the answer loses nothing).
    assert_eq!(
        app.chat.links.trusted_domains,
        strings(&["example.com", "*.forked.dev", "docs.example.org"])
    );
    assert_eq!(
        app.chat.links.local,
        strings(&["docs.example.org", "example.com"])
    );
    assert!(
        saved(&effects)
            .iter()
            .all(|file| file.trusted_domains == strings(&["docs.example.org", "example.com"]))
    );
    assert!(opens_at_once(&mut app, "https://docs.example.org/guide"));

    // A failed merge keeps the local list and tries again on the next READY.
    app.apply(failed(*merge_id));
    assert_eq!(
        app.chat.links.local,
        strings(&["docs.example.org", "example.com"])
    );
    assert_eq!(
        app.chat.links.trusted_domains,
        strings(&["example.com", "*.forked.dev"])
    );
    // Not yet merged, the local hosts are still trusted.
    assert!(opens_at_once(&mut app, "https://docs.example.org/guide"));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(&json!({"trusted_domains": ["example.com", "*.forked.dev"]})),
    ))));
    assert_eq!(patches(&effects).len(), 1, "merged again on the next READY");

    // The answer: the account's list now holds everything; the list leaves the file and
    // nothing more is sent.
    let merged = account_settings(
        &json!({"trusted_domains": ["example.com", "*.forked.dev", "docs.example.org"]}),
    );
    let effects = app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: EffectId(0),
        settings: Box::new(merged.clone()),
    }));
    assert!(patches(&effects).is_empty());
    assert!(app.chat.links.local.is_empty());
    let written = saved(&effects);
    assert_eq!(written.len(), 1, "the file is written without the list");
    assert!(written[0].trusted_domains.is_empty());
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(
            &json!({"trusted_domains": ["example.com", "*.forked.dev", "docs.example.org"]}),
        ),
    ))));
    assert!(patches(&effects).is_empty(), "merged once");

    // "Always trust" writes the whole list with the host added, never the file.
    app.apply(user(UserAction::OpenExternal {
        url: "https://Other.Example.net./x".to_owned(),
    }));
    let effects = app.apply(user(UserAction::ConfirmExternal { trust_host: true }));
    assert_eq!(opened(&effects), 1);
    let sent = patches(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].1.trusted_domains,
        Some(strings(&[
            "example.com",
            "*.forked.dev",
            "docs.example.org",
            "other.example.net"
        ]))
    );
    assert!(
        saved(&effects)
            .iter()
            .all(|file| file.trusted_domains.is_empty())
    );
    assert!(opens_at_once(&mut app, "https://other.example.net/y"));
    // A failed write goes back to what the account has.
    app.apply(failed(sent[0].0));
    assert!(!opens_at_once(&mut app, "https://other.example.net/y"));

    // Another client trusts a host: it is trusted here too.
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        account_settings(&json!({"trusted_domains": ["third.example.io"]})),
    )));
    assert_eq!(
        app.chat.links.trusted_domains,
        strings(&["third.example.io"])
    );
    assert!(opens_at_once(&mut app, "https://third.example.io/"));
    assert!(!opens_at_once(&mut app, "https://docs.example.org/"));
}

#[test]
fn always_trust_before_ready_keeps_the_account_list() {
    // Logged in, the live READY not there yet: the account's list is unknown, so "Always
    // trust" must not write a list of its own (the server would replace the account's).
    let mut file = local_settings();
    file.chat.trusted_domains = strings(&["docs.example.org"]);
    let mut app = logged_in(file);
    app.apply(user(UserAction::OpenExternal {
        url: "https://early.example.net/x".to_owned(),
    }));
    assert!(app.chat.link_warning.is_some());
    let effects = app.apply(user(UserAction::ConfirmExternal { trust_host: true }));
    assert_eq!(opened(&effects), 1);
    assert!(patches(&effects).is_empty(), "{effects:?}");
    // Kept with the local list (in the file too), trusted at once.
    assert_eq!(
        app.chat.links.local,
        strings(&["docs.example.org", "early.example.net"])
    );
    assert!(saved(&effects).iter().any(
        |file| file.trusted_domains == strings(&["docs.example.org", "early.example.net"])
    ));
    assert!(opens_at_once(&mut app, "https://early.example.net/y"));

    // The live READY merges it into the account's list, which keeps its own hosts.
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(&json!({"trusted_domains": ["example.com"]})),
    ))));
    let sent = patches(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(
        sent[0].1.trusted_domains,
        Some(strings(&[
            "example.com",
            "docs.example.org",
            "early.example.net"
        ]))
    );
}

#[test]
fn logout_during_merge_keeps_the_local_list() {
    let mut file = local_settings();
    file.chat.trusted_domains = strings(&["docs.example.org"]);
    let (mut app, effects) = app_ready(
        file,
        ready_with(&json!({"trusted_domains": ["example.com"]})),
    );
    assert_eq!(patches(&effects).len(), 1);
    app.apply(user(UserAction::Logout));
    assert_eq!(app.chat.links.local, strings(&["docs.example.org"]));
    assert!(app.chat.links.trusted_domains.is_empty());
}

#[test]
fn nothing_to_merge_writes_nothing() {
    // The account has the local hosts already (an Electron client trusted them too).
    let mut file = local_settings();
    file.chat.trusted_domains = strings(&["example.com"]);
    let (app, effects) = app_ready(
        file,
        ready_with(&json!({"trusted_domains": ["example.com", "b.example"]})),
    );
    assert!(patches(&effects).is_empty());
    assert!(app.chat.links.local.is_empty());
    assert!(saved(&effects)[0].trusted_domains.is_empty());

    // No local list: nothing sent, and no list in the file.
    let (_, effects) = app_ready(local_settings(), ready_with(&json!({})));
    assert!(patches(&effects).is_empty());
    assert!(
        saved(&effects)
            .iter()
            .all(|file| file.trusted_domains.is_empty())
    );
}

#[test]
fn trust_all_star() {
    let (mut app, _) = app_ready(
        local_settings(),
        ready_with(&json!({"trusted_domains": ["*"]})),
    );
    assert!(trusts_all_links(&app));
    assert!(opens_at_once(&mut app, "https://anything.example.net/x"));
    // "Always trust" with everything trusted writes nothing (`addTrustedDomain`).
    app.apply(user(UserAction::OpenExternal {
        url: "https://anything.example.net/x".to_owned(),
    }));
    let effects = app.apply(user(UserAction::ConfirmExternal { trust_host: true }));
    assert!(patches(&effects).is_empty());

    // "Trust all external links" off: `[]` (`setTrustAllDomains(false)`).
    let effects = app.apply(user(UserAction::SetChatSetting(
        ChatSettingChange::TrustAllLinks(false),
    )));
    let sent = patches(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.trusted_domains, Some(Vec::new()));
    assert!(!trusts_all_links(&app));
    assert!(!opens_at_once(&mut app, "https://anything.example.net/x"));
    // On: `["*"]`.
    let effects = app.apply(user(UserAction::SetChatSetting(
        ChatSettingChange::TrustAllLinks(true),
    )));
    let sent = patches(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.trusted_domains, Some(strings(&["*"])));
    assert!(trusts_all_links(&app));
    // Again: nothing to write.
    let effects = app.apply(user(UserAction::SetChatSetting(
        ChatSettingChange::TrustAllLinks(true),
    )));
    assert!(patches(&effects).is_empty());

    // `*` among other patterns trusts everything as well.
    let (mut app, _) = app_ready(
        local_settings(),
        ready_with(&json!({"trusted_domains": ["a.example", "*"]})),
    );
    assert!(trusts_all_links(&app));
    assert!(opens_at_once(&mut app, "https://b.example/"));
    // The switch is on for `*` exactly (`trustAllDomains`: `includes('*')`); a padded one
    // still covers every host, as `coversHost` compares trimmed patterns.
    let (mut app, _) = app_ready(
        local_settings(),
        ready_with(&json!({"trusted_domains": ["a.example", " * "]})),
    );
    assert!(!trusts_all_links(&app));
    assert!(opens_at_once(&mut app, "https://b.example/"));
    // A `*.` pattern covers the domain and its subdomains only.
    let (mut app, _) = app_ready(
        local_settings(),
        ready_with(&json!({"trusted_domains": ["*.example.net"]})),
    );
    assert!(!trusts_all_links(&app));
    assert!(opens_at_once(&mut app, "https://example.net/"));
    assert!(opens_at_once(&mut app, "https://a.b.example.net/"));
    assert!(!opens_at_once(&mut app, "https://badexample.net/"));
}

#[test]
fn builtin_hosts_always_trusted() {
    // The account trusts nothing of its own, and its list is malformed.
    let (mut app, _) = app_ready(
        local_settings(),
        ready_with(&json!({"trusted_domains": "fluxer.app"})),
    );
    assert!(app.chat.links.trusted_domains.is_empty());
    for url in [
        "https://fluxer.app/",
        "https://docs.fluxer.app/x",
        "https://fluxer.com/",
        "https://a.fluxer.dev/",
        "https://status.fluxerstatus.com/",
        "https://fluxer.gg/abc",
        "https://fluxer.gift/abc",
        // The instance and its endpoints.
        "https://fluxer.forked.io/channels/@me",
    ] {
        assert!(opens_at_once(&mut app, url), "{url}");
    }
    for url in ["https://a.fluxer.gg/", "https://example.com/"] {
        assert!(!opens_at_once(&mut app, url), "{url}");
    }
    // An account update with an empty list leaves them trusted.
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        account_settings(&json!({"trusted_domains": []})),
    )));
    assert!(opens_at_once(&mut app, "https://fluxer.app/"));
}

#[test]
fn marketing_and_gift_endpoints_trusted() {
    // `configuredTrustedDomainPatterns` trusts every endpoint's host, the marketing site and
    // gift links included (#578), here on hosts of their own.
    let mut doc: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    doc["endpoints"]["marketing"] = json!("https://www.marketing.example/");
    doc["endpoints"]["gift"] = json!("https://gifts.example/g");
    let well_known: WellKnown = serde_json::from_value(doc).expect("well_known");
    let mut app = logged_in_to(local_settings(), well_known);
    let ready: ReadyPayload = ready_with(&json!({}));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    assert!(opens_at_once(
        &mut app,
        "https://www.marketing.example/pricing"
    ));
    assert!(opens_at_once(&mut app, "https://gifts.example/g/abc"));
    // Only those hosts: not their parents or siblings.
    assert!(!opens_at_once(&mut app, "https://marketing.example/"));
    assert!(!opens_at_once(&mut app, "https://a.gifts.example/"));
}

#[test]
fn default_hide_muted_synced_patch() {
    let (mut app, _) = app_ready(
        local_settings(),
        ready_with(&json!({"default_hide_muted_channels": true})),
    );
    assert!(display(&app).default_hide_muted_channels);

    // "New communities only": only the account's setting is written.
    let effects = app.apply(user(UserAction::SetDefaultHideMutedChannels {
        hide: false,
        apply_to_all: false,
    }));
    let sent = patches(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].1,
        UserSettingsPatch {
            default_hide_muted_channels: Some(false),
            ..UserSettingsPatch::default()
        }
    );
    assert!(!display(&app).default_hide_muted_channels, "shown at once");
    assert!(
        saved(&effects).is_empty(),
        "nothing of it goes to the settings file"
    );
    // A failed write goes back to the account's value.
    app.apply(failed(sent[0].0));
    assert!(display(&app).default_hide_muted_channels);

    // The account's settings decide (another client changed it).
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        account_settings(&json!({"default_hide_muted_channels": false})),
    )));
    assert!(!display(&app).default_hide_muted_channels);
    // The settings screen's switch is the same synced setting.
    let effects = app.apply(user(UserAction::SetChatSetting(
        ChatSettingChange::HideMutedChannelsByDefault(true),
    )));
    assert_eq!(
        patches(&effects)[0].1.default_hide_muted_channels,
        Some(true)
    );
    assert!(display(&app).default_hide_muted_channels);
}

#[test]
fn default_hide_muted_apply_to_all_sets_every_guild() {
    // "Apply to all communities" writes the default once and then sets every guild's
    // `hide_muted_channels` through `SetHideMutedChannels`; the same store given the default
    // and then each guild's action by hand ends with the same effects and state.
    let (mut app, _) = app_ready(local_settings(), ready_with(&json!({})));
    let (mut twin, _) = app_ready(local_settings(), ready_with(&json!({})));
    let mut guilds: Vec<_> = app.guilds.by_id.keys().copied().collect();
    guilds.sort_unstable();
    assert_eq!(guilds.len(), 2, "the fixture has two guilds");

    let effects = app.apply(user(UserAction::SetDefaultHideMutedChannels {
        hide: true,
        apply_to_all: true,
    }));
    let sent = patches(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.default_hide_muted_channels, Some(true));

    let mut expected = twin.apply(user(UserAction::SetDefaultHideMutedChannels {
        hide: true,
        apply_to_all: false,
    }));
    for guild_id in guilds {
        expected.extend(twin.apply(user(UserAction::SetHideMutedChannels {
            guild_id,
            hide: true,
        })));
    }
    assert_eq!(format!("{effects:?}"), format!("{expected:?}"));
    assert_eq!(app.notif_settings, twin.notif_settings);
    assert_eq!(display(&app), display(&twin));
}

#[test]
fn local_hide_muted_default_ignored() {
    // A file of an earlier version stored the switch locally: it loads, the value is ignored
    // and never written again.
    let settings = ChatSettings::from_stored([
        ("hide_muted_channels_by_default", StoredValue::Bool(true)),
        ("convert_emoticons", StoredValue::Bool(true)),
    ]);
    assert!(settings.convert_emoticons, "the other settings still load");
    assert_eq!(
        ChatSettings {
            convert_emoticons: false,
            ..settings.clone()
        },
        ChatSettings::default()
    );
    assert!(
        settings
            .stored()
            .iter()
            .all(|(name, _)| *name != "hide_muted_channels_by_default")
    );

    let mut file = local_settings();
    file.chat.settings = settings;
    let (app, _) = app_ready(
        file,
        ready_with(&json!({"default_hide_muted_channels": false})),
    );
    assert!(!display(&app).default_hide_muted_channels);
}
