//! The settings split in use (multi-instance plan, Task 5): the store holds the machine's
//! half of the local settings in `app.machine.settings` and the account's in `app.local`,
//! and saves each half on its own (`PersistOp::SaveMachineSettings`,
//! `PersistOp::SaveAccountLocal`). The runtime joins them into the one `settings.toml` it
//! writes today.

use std::time::Duration;

use flaxative_core::chat::search::{RecentSearch, RecentSearchScope};
use flaxative_core::{
    AccountLocal, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings,
    MachineSettings, PersistOp, PersistResult, UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// `#general` of the fixture's first guild.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Ada, the fixture's second user.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const DRAFT: &str = "a draft nobody else may read";
const QUERY: &str = "from:ada a search nobody else may read";

fn file() -> LocalSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    settings.instance_url = Url::parse("https://chat.example.org").expect("url");
    settings.sidebar_width = 280;
    settings
        .chat
        .drafts
        .insert(TEXT, "from last time".to_owned());
    settings
}

fn loaded(settings: LocalSettings) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    app
}

fn log_in(app: &mut App) {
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
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
}

fn machine_saves(effects: &[Effect]) -> Vec<&MachineSettings> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
            _ => None,
        })
        .collect()
}

fn account_saves(effects: &[Effect]) -> Vec<&AccountLocal> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveAccountLocal(local)) => Some(local.as_ref()),
            _ => None,
        })
        .collect()
}

#[test]
fn draft_change_saves_only_the_account_half() {
    let mut app = loaded(file());
    log_in(&mut app);
    app.apply(CoreEvent::User(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: "half a thought".to_owned(),
        cursor: 14,
    }));
    let timer = app
        .apply(CoreEvent::User(UserAction::ComposerEdited {
            channel_id: TEXT,
            text: "half a thought.".to_owned(),
            cursor: 15,
        }))
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == Duration::from_millis(400) => Some(*id),
            _ => None,
        })
        .expect("the drafts' 400 ms timer");
    let effects = app.apply(CoreEvent::Timer(timer));

    let saved = account_saves(&effects);
    assert_eq!(saved.len(), 1, "{effects:?}");
    assert_eq!(
        saved[0].drafts.get(&TEXT).map(String::as_str),
        Some("half a thought.")
    );
    assert!(machine_saves(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.local
            .as_ref()
            .and_then(|local| local.drafts.get(&TEXT))
            .map(String::as_str),
        Some("half a thought.")
    );
}

#[test]
fn sidebar_drag_saves_only_the_machine_half() {
    let mut app = loaded(file());
    let effects = app.apply(CoreEvent::User(UserAction::SidebarResized(300)));

    let saved = machine_saves(&effects);
    assert_eq!(saved.len(), 1, "{effects:?}");
    assert_eq!(saved[0].sidebar_width, 300);
    assert!(account_saves(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.machine
            .settings
            .as_ref()
            .map(|settings| settings.sidebar_width),
        Some(300)
    );
}

#[test]
fn loaded_settings_split_into_app_and_machine() {
    let file = file();
    let app = loaded(file.clone());

    let (machine, local) = file.clone().split();
    assert_eq!(app.machine.settings.as_ref(), Some(&machine));
    assert_eq!(app.local.as_ref(), Some(&local));
    assert_eq!(
        app.local.as_ref().map(|local| local.instance_url.as_str()),
        Some("https://chat.example.org/")
    );
    assert_eq!(
        app.local
            .as_ref()
            .and_then(|local| local.drafts.get(&TEXT))
            .map(String::as_str),
        Some("from last time")
    );
    // Joined again, they are the file that was loaded.
    assert_eq!(app.local_settings(), Some(file));
}

#[test]
fn user_volume_lives_in_the_account_half() {
    let mut app = loaded(file());
    log_in(&mut app);
    let effects = app.apply(CoreEvent::User(UserAction::SetUserVolume {
        user_id: ADA,
        percent: 150,
    }));

    let saved = account_saves(&effects);
    assert_eq!(saved.len(), 1, "{effects:?}");
    assert_eq!(saved[0].participant_volumes.volume(ADA), 150);
    assert!(machine_saves(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.local
            .as_ref()
            .map(|local| local.participant_volumes.volume(ADA)),
        Some(150)
    );
}

#[test]
fn persist_op_debug_shows_no_draft_text() {
    let mut local = AccountLocal::new(Url::parse("https://chat.example.org").expect("url"));
    local.drafts.insert(TEXT, DRAFT.to_owned());
    local.recent_searches.insert(
        RecentSearchScope::Channel(TEXT),
        vec![RecentSearch {
            query: QUERY.to_owned(),
            ts: 1,
        }],
    );
    let text = format!("{:?}", PersistOp::SaveAccountLocal(Box::new(local)));
    assert!(!text.contains(DRAFT), "{text}");
    assert!(!text.contains(QUERY), "{text}");
    // The table names and their sizes are what it shows.
    assert!(text.contains("SaveAccountLocal"), "{text}");
    assert!(text.contains("drafts: 1"), "{text}");
    assert!(text.contains("recent_searches: 1"), "{text}");

    // The machine's half carries no user text but the status API token, which its own
    // `Debug` hides already.
    let (machine, _) = LocalSettings::new(Uuid::nil(), "status-token-fixture".to_owned()).split();
    let text = format!("{:?}", PersistOp::SaveMachineSettings(Box::new(machine)));
    assert!(!text.contains("status-token-fixture"), "{text}");
}
