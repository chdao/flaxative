//! Persistence as the store sees it (Foundation plan, Task 12): the startup load, the
//! stored-token login, cached `READY` data and what is written back. Nothing here performs
//! I/O; payloads are the scrubbed fixtures.

use flaxative_core::AccountLocal;
use flaxative_core::MachineSettings;
use flaxative_core::selectors::guild_order;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, AuthError, CoreConfig, CoreError, CoreEvent, Effect,
    EffectId, LocalSettings, PersistOp, PersistResult, UserAction,
};
use fluxer_proto::{GatewayEvent, Message, ReadyPayload, UserPrivate, WellKnown};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const USER_ME: &str = include_str!("../../../fixtures/rest/user_me.json");
const MESSAGES_PAGE: &str = include_str!("../../../fixtures/rest/messages_page.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const FIXTURE_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known fixture")
}

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("READY payload")
}

/// The account of the `READY` fixture, as `GET /users/@me` would return it.
fn me() -> UserPrivate {
    ready().user
}

fn loaded(token: Option<&str>, cached_ready: Option<ReadyPayload>) -> CoreEvent {
    loaded_with(token, settings(), cached_ready)
}

fn loaded_with(
    token: Option<&str>,
    settings: LocalSettings,
    cached_ready: Option<ReadyPayload>,
) -> CoreEvent {
    CoreEvent::Persisted(PersistResult::Loaded {
        token: token.map(SecretString::from),
        settings,
        cached_ready: cached_ready.map(Box::new),
    })
}

fn single_api(effects: &[Effect]) -> (EffectId, &ApiRequest) {
    match effects {
        [Effect::Api { id, req }] => (*id, req),
        other => panic!("expected exactly one Api effect, got {other:?}"),
    }
}

/// Startup with a stored token, up to and including the answer to `Me`.
fn restored(app: &mut App, cached_ready: Option<ReadyPayload>) -> Vec<Effect> {
    app.apply(loaded(Some(FIXTURE_TOKEN), cached_ready));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me()))))
}

fn live_ready() -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready())))
}

#[test]
fn new_app_emits_nothing_and_has_no_settings() {
    let app = new_app();
    assert!(app.local_settings().is_none());
    assert!(!app.stale);
}

#[test]
fn loaded_token_triggers_me_then_connect() {
    let mut app = new_app();

    let effects = app.apply(loaded(Some(FIXTURE_TOKEN), None));
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
    assert!(matches!(app.session.auth, Auth::Discovering));
    // The runtime sends `Me` with this token: there is no logged-in state yet.
    assert_eq!(
        app.session.token().map(ExposeSecret::expose_secret),
        Some(FIXTURE_TOKEN)
    );

    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    assert!(matches!(single_api(&effects).1, ApiRequest::Me));
    assert!(app.session.user().is_none());

    let effects = app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me()))));
    match effects.as_slice() {
        // No `SaveToken`: the token came from the keyring.
        [Effect::ConnectGateway { url, token, .. }] => {
            assert_eq!(url.as_str(), well_known().endpoints.gateway);
            assert_eq!(token.expose_secret(), FIXTURE_TOKEN);
        }
        other => panic!("expected only ConnectGateway, got {other:?}"),
    }
    assert_eq!(app.session.user().map(|user| user.id), Some(me().id));
    assert_eq!(
        app.session.token().map(ExposeSecret::expose_secret),
        Some(FIXTURE_TOKEN)
    );
}

#[test]
fn loaded_without_token_stays_logged_out_and_ignores_the_cache() {
    let mut app = new_app();
    let effects = app.apply(loaded(None, Some(ready())));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(app.session.token().is_none());
    assert!(!app.stale);
    assert!(app.guilds.by_id.is_empty());
    assert!(app.channels.by_id.is_empty());
    assert_eq!(app.local_settings(), Some(settings()));
}

#[test]
fn loaded_settings_set_instance_and_sidebar_width() {
    let mut local = settings();
    local.instance_url = Url::parse("https://chat.example.org").expect("url");
    local.sidebar_width = 9999;
    let mut app = new_app();
    app.apply(loaded_with(None, local, None));
    assert_eq!(app.session.instance.as_str(), "https://chat.example.org/");
    assert_eq!(app.machine.ui.sidebar_width, 480, "clamped like a resize");
}

#[test]
fn cached_ready_marks_store_stale_until_live_ready() {
    let mut app = new_app();
    let cached = ready();

    let effects = app.apply(loaded(Some(FIXTURE_TOKEN), Some(cached.clone())));
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
    assert!(app.stale);
    assert_eq!(app.guilds.by_id.len(), cached.guilds.len());
    assert!(!app.channels.by_id.is_empty());
    assert!(app.users.get(cached.user.id).is_some());
    assert_eq!(app.read_state.by_channel.len(), cached.read_states.len());
    assert_eq!(guild_order(&app).len(), cached.guilds.len());

    // Still the cached data while the token is checked and the gateway connects.
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    assert!(app.stale);
    assert_eq!(app.read_state.by_channel.len(), cached.read_states.len());
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me()))));
    assert!(app.stale);
    assert_eq!(app.guilds.by_id.len(), cached.guilds.len());
    assert_eq!(app.read_state.by_channel.len(), cached.read_states.len());

    let effects = app.apply(live_ready());
    assert!(!app.stale);
    assert_eq!(app.guilds.by_id.len(), cached.guilds.len());
    // The live snapshot is what the next start opens with.
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Persist(PersistOp::CacheReady(payload)) if **payload == ready()
        )),
        "{effects:?}"
    );
}

#[test]
fn live_ready_replaces_cached_data_instead_of_merging() {
    let mut app = new_app();
    restored(&mut app, Some(ready()));
    let mut live = ready();
    let dropped = live.guilds.pop().expect("a guild in the fixture").id;
    live.read_states.clear();

    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(live))));
    assert!(!app.stale);
    assert!(!app.guilds.by_id.contains_key(&dropped));
    assert!(
        app.channels
            .by_id
            .values()
            .all(|channel| channel.guild_id != Some(dropped))
    );
    assert!(app.read_state.by_channel.is_empty());
}

#[test]
fn rejected_stored_token_clears_token_and_cached_data() {
    let mut app = new_app();
    app.apply(loaded(Some(FIXTURE_TOKEN), Some(ready())));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let (id, _) = single_api(&effects);

    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Unauthorized,
    });
    assert!(
        matches!(effects.as_slice(), [Effect::Persist(PersistOp::ClearToken)]),
        "{effects:?}"
    );
    assert!(matches!(
        app.session.auth,
        Auth::LoggedOut {
            error: Some(AuthError::SessionExpired)
        }
    ));
    assert!(app.session.token().is_none());
    assert!(!app.stale);
    assert!(app.guilds.by_id.is_empty());
    assert!(app.channels.by_id.is_empty());
    assert!(app.users.get(me().id).is_none());
    assert!(app.read_state.by_channel.is_empty());
    assert!(app.session.user_settings.is_none());
}

#[test]
fn unreachable_instance_keeps_checking_the_stored_token() {
    let mut app = new_app();
    let effects = app.apply(loaded(Some(FIXTURE_TOKEN), Some(ready())));
    let (id, _) = single_api(&effects);
    assert!(app.session.is_restoring());
    assert!(!app.session.restore_retrying());

    // The instance cannot be reached: nothing is cleared, the saved login is still being
    // checked (the UI keeps its start-up screen, #1320), and the check is asked again later.
    let mut waits = Vec::new();
    let mut id = id;
    for _ in 0..8 {
        let effects = app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Network("connection refused".to_owned()),
        });
        let (timer, after) = match effects.as_slice() {
            [Effect::Schedule { id, after }] => (*id, *after),
            other => panic!("expected only a retry timer, got {other:?}"),
        };
        waits.push(after.as_secs());
        assert!(matches!(app.session.auth, Auth::Discovering));
        assert!(app.session.is_restoring());
        assert!(app.session.restore_retrying());
        assert_eq!(
            app.session.token().map(ExposeSecret::expose_secret),
            Some(FIXTURE_TOKEN)
        );
        // The cached data stays while the attempt goes on.
        assert!(app.stale);
        let effects = app.apply(CoreEvent::Timer(timer));
        let (next, req) = single_api(&effects);
        assert!(matches!(req, ApiRequest::Discover), "{req:?}");
        id = next;
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);

    // The instance answers: the check goes on to `Me`, then to the gateway.
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let effects = app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me()))));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ConnectGateway { .. })),
        "{effects:?}"
    );
    assert!(!app.session.is_restoring());
    assert!(!app.session.restore_retrying());
}

#[test]
fn a_failed_me_is_asked_again_without_discovery() {
    let mut app = new_app();
    app.apply(loaded(Some(FIXTURE_TOKEN), None));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let (id, _) = single_api(&effects);
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 502,
            code: None,
            message: "bad gateway".to_owned(),
        },
    });
    let [Effect::Schedule { id: timer, .. }] = effects.as_slice() else {
        panic!("expected only a retry timer, got {effects:?}");
    };
    let effects = app.apply(CoreEvent::Timer(*timer));
    assert!(matches!(single_api(&effects).1, ApiRequest::Me));
    assert!(matches!(app.session.auth, Auth::LoggingIn));

    // A rejection after a retry still ends on the login form with its message.
    let (id, _) = single_api(&effects);
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Unauthorized,
    });
    assert!(
        matches!(effects.as_slice(), [Effect::Persist(PersistOp::ClearToken)]),
        "{effects:?}"
    );
    assert!(matches!(
        app.session.auth,
        Auth::LoggedOut {
            error: Some(AuthError::SessionExpired)
        }
    ));
    assert!(!app.session.is_restoring());
}

#[test]
fn logging_out_while_retrying_forgets_the_saved_login() {
    let mut app = new_app();
    let effects = app.apply(loaded(Some(FIXTURE_TOKEN), None));
    let (id, _) = single_api(&effects);
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection refused".to_owned()),
    });
    let [Effect::Schedule { id: timer, .. }] = effects.as_slice() else {
        panic!("expected only a retry timer, got {effects:?}");
    };
    let timer = *timer;

    let effects = app.apply(CoreEvent::User(UserAction::Logout));
    assert!(
        matches!(effects.as_slice(), [Effect::Persist(PersistOp::ClearToken)]),
        "{effects:?}"
    );
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(!app.session.is_restoring());
    // The retry's timer no longer does anything.
    let effects = app.apply(CoreEvent::Timer(timer));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
}

#[test]
fn cached_data_of_another_account_is_dropped() {
    let mut app = new_app();
    app.apply(loaded(Some(FIXTURE_TOKEN), Some(ready())));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let other: UserPrivate = serde_json::from_str(USER_ME).expect("user_me fixture");
    assert_ne!(other.id, me().id);

    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(other.clone()))));
    assert_eq!(app.session.user().map(|user| user.id), Some(other.id));
    assert!(!app.stale);
    assert!(app.guilds.by_id.is_empty());
    assert!(app.channels.by_id.is_empty());
    assert!(app.read_state.by_channel.is_empty());
}

#[test]
fn cancelling_the_restore_drops_cached_data() {
    let mut app = new_app();
    app.apply(loaded(Some(FIXTURE_TOKEN), Some(ready())));
    // Logging out of the saved login forgets it (#1320).
    let effects = app.apply(CoreEvent::User(UserAction::Logout));
    assert!(
        matches!(effects.as_slice(), [Effect::Persist(PersistOp::ClearToken)]),
        "{effects:?}"
    );
    assert!(!app.stale);
    assert!(app.guilds.by_id.is_empty());
    // The answer to the cancelled discovery changes nothing.
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
}

#[test]
fn fetched_messages_are_cached() {
    let mut app = new_app();
    restored(&mut app, None);
    app.apply(live_ready());
    let items: Vec<Message> = serde_json::from_str(MESSAGES_PAGE).expect("messages fixture");
    let channel_id = items[0].channel_id;

    let effects = app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id,
        before: None,
        items: items.clone(),
    }));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Persist(PersistOp::CacheMessages { channel_id: cached, messages })
                if *cached == channel_id && *messages == items
        )),
        "{effects:?}"
    );

    let effects = app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id,
        before: None,
        items: Vec::new(),
    }));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Persist(_))),
        "an empty page is not written: {effects:?}"
    );
}

#[test]
fn nothing_is_cached_while_logged_out() {
    let mut app = new_app();
    app.apply(loaded(None, None));
    assert!(app.apply(live_ready()).is_empty());
    let items: Vec<Message> = serde_json::from_str(MESSAGES_PAGE).expect("messages fixture");
    let effects = app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: items[0].channel_id,
        before: None,
        items,
    }));
    assert!(effects.is_empty(), "{effects:?}");
}

fn saved_settings(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn saved_local(effects: &[Effect]) -> Option<&AccountLocal> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveAccountLocal(local)) => Some(local.as_ref()),
        _ => None,
    })
}

#[test]
fn local_setting_changes_are_saved_once() {
    let mut app = new_app();
    app.apply(loaded(None, None));

    let effects = app.apply(CoreEvent::User(UserAction::SidebarResized(100)));
    assert_eq!(saved_settings(&effects).map(|s| s.sidebar_width), Some(200));
    // Same width again: nothing changed, nothing to write.
    let effects = app.apply(CoreEvent::User(UserAction::SidebarResized(100)));
    assert!(saved_settings(&effects).is_none());

    let effects = app.apply(CoreEvent::User(UserAction::SetNotificationsEnabled(false)));
    assert_eq!(
        saved_settings(&effects).map(|s| s.notifications_enabled),
        Some(false)
    );

    let effects = app.apply(CoreEvent::User(UserAction::SetStatusApiEnabled(true)));
    assert_eq!(
        saved_settings(&effects).map(|s| s.status_api.enabled),
        Some(true)
    );

    let instance = Url::parse("https://chat.example.org").expect("url");
    let effects = app.apply(CoreEvent::User(UserAction::SetInstance(instance.clone())));
    assert_eq!(
        saved_local(&effects).map(|s| s.instance_url.clone()),
        Some(instance)
    );
    assert_eq!(
        app.machine.settings.as_ref().map(|s| s.sidebar_width),
        Some(200)
    );
}

#[test]
fn nothing_is_written_before_the_startup_load() {
    let mut app = new_app();
    let effects = app.apply(CoreEvent::User(UserAction::SidebarResized(300)));
    assert!(effects.is_empty(), "{effects:?}");
    let effects = app.apply(CoreEvent::User(UserAction::SetNotificationsEnabled(false)));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn status_token_is_not_in_debug_output() {
    let text = format!("{:?}", settings());
    assert!(!text.contains("status-token-fixture"), "{text}");
}
