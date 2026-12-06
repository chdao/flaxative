//! Game activity in presence (Game activity plan, Task 6; spec §5.1, §5.2, §5.3, §9.1, §9.4,
//! *spikes §1*): the own frame's `activities` (absent without the capability, `[]` when
//! nothing shows, the game otherwise; removals at once, shows paced 15 s apart; one frame when
//! a game replaces another, W3), the capability from discovery replaced by every `READY`, and
//! the store of other users' activities from every kind of presence object. Driven through
//! `App::apply` with the activity fixtures of Task 1 and the made-up game "Example Quest".

use std::time::Duration;

use flaxative_core::games::rules::{self, Broadcast, Why};
use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::PersistResult;
use flaxative_core::presence::{self, ActivityView, CustomStatusView, PACE};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreEvent, CustomStatusDraft, Effect, IdleState,
    LocalSettings, StatusDuration, TimerId, UserAction,
};
use fluxer_proto::gateway::{Opcode, PresenceUpdate};
use fluxer_proto::models::Activity;
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp, UserStatus};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const WELL_KNOWN_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/well_known_presence_activities.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const READY_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/ready_presences_activities.json");
const PRESENCE_ACTIVITY: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity.json");
const PRESENCE_ACTIVITY_CUSTOM: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_and_custom_status.json");
const PRESENCE_ACTIVITY_UNKNOWN: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_unknown.json");
const MEMBER_LIST_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/member_list_update_activities.json");

const NAME: &str = "Example Quest";
const OTHER: &str = "Second Example";
const APP_ID: u32 = 4_242_420;
/// The start of the fixtures' activities (2026-11-21T18:30:00Z).
const FIXTURE_START: i64 = 1_795_285_800_000;
/// The store's clock when these tests start: 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
/// The scan period of the runtime (spec §6.0).
const SCAN: u64 = 15_000;

/// The users of the fixtures.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(i64::try_from(ms).expect("in range")).expect("timestamp")
}

fn now_ms(app: &App) -> u64 {
    u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970")
}

fn set_clock(app: &mut App, ms: u64) {
    app.notif_settings.set_clock(Clock::Fixed(ts(ms)));
}

fn advance(app: &mut App, ms: u64) {
    let now = now_ms(app);
    set_clock(app, now + ms);
}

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

fn games(app: &mut App, action: GamesAction) -> Vec<Effect> {
    user(app, UserAction::Games(action))
}

fn set(app: &mut App, change: GamesSettingChange) -> Vec<Effect> {
    games(app, GamesAction::Set(change))
}

fn game(key: GameKey, name: &str) -> SeenGame {
    SeenGame {
        key,
        name: name.to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    }
}

fn quest() -> SeenGame {
    game(GameKey::Steam(APP_ID), NAME)
}

fn second() -> SeenGame {
    game(GameKey::Steam(APP_ID + 1), OTHER)
}

/// One scan at the store's time.
fn scan(app: &mut App, games: Vec<SeenGame>) -> Vec<Effect> {
    let at_ms = now_ms(app);
    app.apply(CoreEvent::Games(GamesEvent::Scan { at_ms, games }))
}

/// Advances one scan period, then scans.
fn next_scan(app: &mut App, games: Vec<SeenGame>) -> Vec<Effect> {
    advance(app, SCAN);
    scan(app, games)
}

/// One scan period on, a scan that sees `games`: the tracker counts them running at once
/// (#1549). Returns the scan's effects.
fn start(app: &mut App, games: &[SeenGame]) -> Vec<Effect> {
    next_scan(app, games.to_vec())
}

/// Logged in with the settings loaded, after `READY`; the server has the capability when
/// `supported`. The clock reads [`T0`].
fn logged_in(supported: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    let well_known = if supported {
        WELL_KNOWN_ACTIVITIES
    } else {
        WELL_KNOWN
    };
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(well_known).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    // The clock is the account's: set once logged in.
    set_clock(&mut app, T0);
    let ready = if supported { READY_ACTIVITIES } else { READY };
    dispatch(&mut app, "READY", payload(ready));
    assert_eq!(app.session.user().map(|user| user.id), Some(ME));
    assert_eq!(app.session.presence_activities, supported);
    app
}

/// [`logged_in`] with "Detect the games I run" on.
fn detecting(supported: bool) -> App {
    let mut app = logged_in(supported);
    set(&mut app, GamesSettingChange::Detect(true));
    app
}

/// A supported store showing "Example Quest", the frame that showed it sent.
fn showing() -> App {
    let mut app = detecting(true);
    let effects = start(&mut app, &[quest()]);
    assert_eq!(sent_names(&effects), vec![vec![NAME.to_owned()]]);
    app
}

/// The raw JSON `d` of every op 3 among `effects`.
fn op3_json(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(envelope) if envelope.op == Opcode::PresenceUpdate => {
                envelope.d.clone()
            }
            _ => None,
        })
        .collect()
}

fn op3s(effects: &[Effect]) -> Vec<PresenceUpdate> {
    op3_json(effects)
        .into_iter()
        .map(|d| serde_json::from_value(d).expect("op 3"))
        .collect()
}

/// The names each op 3 among `effects` carries in `activities` (the key present).
fn sent_names(effects: &[Effect]) -> Vec<Vec<String>> {
    op3s(effects)
        .into_iter()
        .map(|frame| {
            frame
                .activities
                .expect("the key is sent")
                .into_iter()
                .map(|activity| activity.name)
                .collect()
        })
        .collect()
}

fn schedules(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn no_settings_write(effects: &[Effect]) -> bool {
    !effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Api {
                req: ApiRequest::PatchUserSettings(_),
                ..
            }
        )
    })
}

fn last_frame(app: &App) -> PresenceUpdate {
    app.presence.me.last_sent.clone().expect("a frame was sent")
}

// ---------------------------------------------------------------------------------------
// The capability
// ---------------------------------------------------------------------------------------

#[test]
fn frame_has_no_key_when_unsupported() {
    let mut app = detecting(false);
    let effects = start(&mut app, &[quest()]);
    assert!(op3_json(&effects).is_empty(), "nothing to send");
    assert_eq!(
        app.machine.games.running.len(),
        1,
        "still detected for the user"
    );
    assert_eq!(presence::own_frame(&app).activities, None);
    let frame = serde_json::to_value(last_frame(&app)).expect("json");
    assert!(frame.get("activities").is_none(), "{frame}");
    // A status change sends today's frame, byte for byte: four members.
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: None,
        },
    );
    let sent = op3_json(&effects);
    assert_eq!(
        sent,
        vec![json!({"status": "dnd", "afk": false, "mobile": false, "custom_status": null})]
    );
}

#[test]
fn frame_is_empty_array_when_nothing_shows() {
    let app = logged_in(true);
    let frame = serde_json::to_value(last_frame(&app)).expect("json");
    assert_eq!(frame["activities"], json!([]), "{frame}");
    assert_eq!(presence::own_frame(&app).activities, Some(Vec::new()));
}

#[test]
fn ready_replaces_the_capability() {
    // Discovery says yes, the gateway's READY has no list: an old gateway.
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN_ACTIVITIES).expect("well_known fixture"),
    )));
    assert!(app.session.presence_activities, "discovery says yes");
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    // The clock is the account's: set once logged in.
    set_clock(&mut app, T0);
    let effects = dispatch(&mut app, "READY", payload(READY));
    assert!(!app.session.presence_activities, "READY without the list");
    let sent = op3_json(&effects);
    assert_eq!(sent.len(), 1, "one op 3 after READY");
    assert!(sent[0].get("activities").is_none());
    // The next connection's READY lists it: one frame, with the key.
    let effects = dispatch(&mut app, "READY", payload(READY_ACTIVITIES));
    assert!(app.session.presence_activities);
    let sent = op3_json(&effects);
    assert_eq!(sent.len(), 1, "at most one op 3 after READY");
    assert_eq!(sent[0]["activities"], json!([]));
}

#[test]
fn logout_clears_capability_and_store() {
    let mut app = showing();
    dispatch(&mut app, "PRESENCE_UPDATE", payload(PRESENCE_ACTIVITY));
    assert!(presence::activity_of(&app, ADA).is_some());
    user(&mut app, UserAction::Logout);
    assert!(!app.session.presence_activities);
    assert!(app.presence.activity_by_user.is_empty());
    assert_eq!(app.presence.me.last_sent, None);
}

// ---------------------------------------------------------------------------------------
// The frame
// ---------------------------------------------------------------------------------------

#[test]
fn frame_carries_the_game() {
    let mut app = detecting(true);
    // One scan is enough (#1549).
    let effects = scan(&mut app, vec![quest()]);
    let sent = op3_json(&effects);
    assert_eq!(sent.len(), 1);
    let first_seen = i64::try_from(T0).expect("in range");
    assert_eq!(
        sent[0]["activities"],
        json!([{ "type": 0, "name": NAME, "started_at": first_seen }])
    );
    assert_eq!(sent[0]["status"], json!("online"));
    assert!(no_settings_write(&effects));
}

#[test]
fn process_start_is_the_time_sent() {
    let mut app = detecting(true);
    let mut game = quest();
    game.started_ms = Some(T0 - 60_000 + 437);
    let effects = start(&mut app, &[game]);
    let sent = op3_json(&effects);
    let whole = i64::try_from(T0 - 60_000).expect("in range");
    assert_eq!(sent[0]["activities"][0]["started_at"], json!(whole));
}

#[test]
fn custom_status_is_never_changed_by_a_game() {
    let mut app = detecting(true);
    let effects = user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "heads down".to_owned(),
            emoji: None,
            clear_after: None,
        })),
    );
    let before = op3s(&effects)
        .pop()
        .expect("the custom status is sent")
        .custom_status;
    assert!(before.is_some());
    for effects in [
        scan(&mut app, vec![quest()]),
        next_scan(&mut app, vec![quest()]),
        games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID))),
        games(&mut app, GamesAction::Unhide(GameKey::Steam(APP_ID))),
        set(&mut app, GamesSettingChange::Share(false)),
        next_scan(&mut app, Vec::new()),
        next_scan(&mut app, Vec::new()),
    ] {
        assert!(
            no_settings_write(&effects),
            "nothing written to the account"
        );
        for frame in op3s(&effects) {
            assert_eq!(frame.custom_status, before);
        }
    }
    assert_eq!(
        presence::custom_status(&app, ME).map(|view: CustomStatusView| view.text),
        Some(Some("heads down".to_owned()))
    );
}

#[test]
fn removal_is_immediate() {
    // Hidden.
    let mut app = showing();
    let effects = games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID)));
    assert_eq!(sent_names(&effects), vec![Vec::<String>::new()]);
    // Sharing off.
    let mut app = showing();
    let effects = set(&mut app, GamesSettingChange::Share(false));
    assert_eq!(sent_names(&effects), vec![Vec::<String>::new()]);
    // Detection off.
    let mut app = showing();
    let effects = set(&mut app, GamesSettingChange::Detect(false));
    assert_eq!(sent_names(&effects), vec![Vec::<String>::new()]);
    // The game ended (one missed scan, #1549), right after it was shown: no pacing.
    let mut app = showing();
    let effects = scan(&mut app, Vec::new());
    assert_eq!(sent_names(&effects), vec![Vec::<String>::new()]);
}

#[test]
fn shows_at_least_15s_apart() {
    let mut app = showing();
    advance(&mut app, 1_000);
    games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID)));
    advance(&mut app, 1_000);
    let effects = games(&mut app, GamesAction::Unhide(GameKey::Steam(APP_ID)));
    assert!(
        op3_json(&effects).is_empty(),
        "too soon after the last show"
    );
    assert_eq!(last_frame(&app).activities, Some(Vec::new()));
    let timers = schedules(&effects);
    assert_eq!(timers.len(), 1, "one one-shot");
    let (timer, after) = timers[0];
    assert_eq!(after, PACE - Duration::from_secs(2));
    // Other events meanwhile neither send it nor start another timer.
    let effects = app.apply(CoreEvent::Idle(IdleState {
        idle_for: Duration::from_secs(1),
    }));
    assert!(op3_json(&effects).is_empty());
    assert!(schedules(&effects).is_empty());
    advance(&mut app, 13_000);
    let effects = app.apply(CoreEvent::Timer(timer));
    assert_eq!(sent_names(&effects), vec![vec![NAME.to_owned()]]);
    assert!(schedules(&effects).is_empty());
}

#[test]
fn a_time_switch_is_paced_and_keeps_the_game_meanwhile() {
    let mut app = showing();
    advance(&mut app, 1_000);
    let effects = set(&mut app, GamesSettingChange::ShowElapsed(false));
    assert!(
        op3_json(&effects).is_empty(),
        "the game sent stays until the next show is allowed"
    );
    let (timer, _) = schedules(&effects)[0];
    advance(&mut app, 14_000);
    let sent = op3_json(&app.apply(CoreEvent::Timer(timer)));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["activities"], json!([{ "type": 0, "name": NAME }]));
}

#[test]
fn pending_show_dropped_when_hidden_meanwhile() {
    let mut app = showing();
    advance(&mut app, 1_000);
    games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID)));
    let effects = games(&mut app, GamesAction::Unhide(GameKey::Steam(APP_ID)));
    let (timer, _) = schedules(&effects)[0];
    let effects = games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID)));
    assert!(op3_json(&effects).is_empty(), "already []");
    advance(&mut app, 20_000);
    let effects = app.apply(CoreEvent::Timer(timer));
    assert!(op3_json(&effects).is_empty(), "no longer wanted");
    assert_eq!(last_frame(&app).activities, Some(Vec::new()));
}

#[test]
fn replacing_game_follows_the_w3_rule() {
    // Spikes §1, W3: a refused value clears on the server, so one game replacing another is
    // one frame with the new game, not a clear followed by a show.
    let mut app = showing();
    let effects = next_scan(&mut app, vec![second()]);
    assert_eq!(sent_names(&effects), vec![vec![OTHER.to_owned()]]);
}

#[test]
fn a_newer_game_takes_over_but_waits_for_the_pace() {
    // The second game starts right after the first was shown: the first is no longer to be
    // shown, so the frame clears at once and the second follows when 15 s have passed.
    let mut app = detecting(true);
    let effects = scan(&mut app, vec![quest()]);
    assert_eq!(sent_names(&effects), vec![vec![NAME.to_owned()]]);
    assert_eq!(
        last_frame(&app)
            .activities
            .expect("key")
            .into_iter()
            .map(|activity| activity.name)
            .collect::<Vec<_>>(),
        vec![NAME.to_owned()]
    );
    advance(&mut app, 1_000);
    let effects = scan(&mut app, vec![quest(), second()]);
    assert_eq!(sent_names(&effects), vec![Vec::<String>::new()]);
    let (timer, _) = schedules(&effects)[0];
    advance(&mut app, 14_000);
    let effects = app.apply(CoreEvent::Timer(timer));
    assert_eq!(sent_names(&effects), vec![vec![OTHER.to_owned()]]);
}

#[test]
fn no_frame_while_nothing_changes_for_an_hour() {
    let mut app = showing();
    for _ in 0..(3_600_000 / SCAN) {
        let effects = next_scan(&mut app, vec![quest()]);
        assert!(op3_json(&effects).is_empty());
        assert!(schedules(&effects).is_empty(), "no timer");
    }
}

#[test]
fn refresh_alone_does_not_resend() {
    let mut app = showing();
    for event in [
        CoreEvent::Idle(IdleState {
            idle_for: Duration::from_secs(1),
        }),
        CoreEvent::User(UserAction::WindowFocus(true)),
        CoreEvent::User(UserAction::OpenStatusPopout),
    ] {
        let effects = app.apply(event);
        assert!(op3_json(&effects).is_empty());
    }
}

#[test]
fn identify_presence_equals_frame() {
    // The gateway machine puts the last op 3 in IDENTIFY: it is the frame of the store.
    for mut app in [showing(), logged_in(true), detecting(false)] {
        assert_eq!(Some(presence::own_frame(&app)), app.presence.me.last_sent);
        advance(&mut app, 1_000);
        games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID)));
        assert_eq!(Some(presence::own_frame(&app)), app.presence.me.last_sent);
    }
}

#[test]
fn invisible_never_carries_it() {
    let mut app = showing();
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Invisible,
            duration: None,
        },
    );
    let sent = op3s(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].status, UserStatus::Invisible);
    assert_eq!(sent[0].activities, Some(Vec::new()));
    assert_eq!(
        rules::broadcast(&app, app.notif_settings.now()),
        Broadcast::Not(Why::Invisible)
    );
    // A new game while invisible.
    let effects = start(&mut app, &[second()]);
    for frame in op3s(&effects) {
        assert_eq!(frame.activities, Some(Vec::new()));
    }
    // Online again: the game is shown (paced).
    advance(&mut app, 60_000);
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Online,
            duration: Some(StatusDuration::Hours(1)),
        },
    );
    assert_eq!(op3s(&effects).len(), 1);
    assert!(
        op3s(&effects)[0]
            .activities
            .as_ref()
            .is_some_and(|activities| activities.len() == 1)
    );
}

#[test]
fn idle_and_dnd_keep_it() {
    let mut app = showing();
    let effects = app.apply(CoreEvent::Idle(IdleState {
        idle_for: Duration::from_secs(4_000),
    }));
    let sent = op3s(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].status, UserStatus::Idle);
    assert_eq!(sent[0].activities.as_ref().map(Vec::len), Some(1));
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: None,
        },
    );
    let sent = op3s(&effects);
    assert_eq!(sent[0].status, UserStatus::Dnd);
    assert_eq!(sent[0].activities.as_ref().map(Vec::len), Some(1));
}

// ---------------------------------------------------------------------------------------
// The own line
// ---------------------------------------------------------------------------------------

#[test]
fn own_activity_comes_from_the_tracker() {
    let mut app = detecting(false);
    assert!(presence::own_activity(&app, app.notif_settings.now()).is_none());
    start(&mut app, &[quest()]);
    advance(&mut app, 42_000);
    let own = presence::own_activity(&app, app.notif_settings.now()).expect("a game");
    assert_eq!(own.name, NAME);
    assert_eq!(own.played_secs, 42, "since the first scan that saw it");
    assert_eq!(own.shown, Err(Why::Unsupported));
    assert!(!format!("{own:?}").contains(NAME));

    let mut app = showing();
    let own = presence::own_activity(&app, app.notif_settings.now()).expect("a game");
    assert_eq!(own.shown, Ok(()));
    games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID)));
    let own = presence::own_activity(&app, app.notif_settings.now()).expect("still detected");
    assert_eq!(own.shown, Err(Why::Hidden));
}

// ---------------------------------------------------------------------------------------
// Other users' activities
// ---------------------------------------------------------------------------------------

fn quest_view(started: Option<i64>) -> ActivityView {
    ActivityView {
        name: NAME.to_owned(),
        started_at: started.map(|ms| Timestamp::from_unix_millis(ms).expect("timestamp")),
        icon: None,
    }
}

#[test]
fn store_from_presence_update() {
    let mut app = logged_in(true);
    dispatch(&mut app, "PRESENCE_UPDATE", payload(PRESENCE_ACTIVITY));
    assert_eq!(
        presence::activity_of(&app, ADA),
        Some(quest_view(Some(FIXTURE_START)))
    );
    let view = presence::activity_of(&app, ADA).expect("stored");
    assert!(!format!("{view:?}").contains(NAME), "Debug names nothing");
    assert!(!format!("{:?}", app.presence).contains(NAME));
}

#[test]
fn store_from_presence_with_custom_status() {
    let mut app = logged_in(true);
    dispatch(
        &mut app,
        "PRESENCE_UPDATE",
        payload(PRESENCE_ACTIVITY_CUSTOM),
    );
    assert_eq!(presence::activity_of(&app, ADA), Some(quest_view(None)));
    assert!(presence::custom_status(&app, ADA).is_some(), "both kept");
}

#[test]
fn store_takes_the_first_readable_entry() {
    let mut app = logged_in(true);
    dispatch(
        &mut app,
        "PRESENCE_UPDATE",
        payload(PRESENCE_ACTIVITY_UNKNOWN),
    );
    assert_eq!(
        presence::activity_of(&app, ADA),
        Some(quest_view(Some(FIXTURE_START)))
    );
}

#[test]
fn store_from_ready_presences() {
    let app = logged_in(true);
    assert_eq!(presence::activity_of(&app, ADA), Some(quest_view(None)));
    // A plain READY carries none.
    let app = logged_in(false);
    assert_eq!(presence::activity_of(&app, ADA), None);
}

#[test]
fn store_from_member_list_rows() {
    let mut app = logged_in(false);
    dispatch(
        &mut app,
        "GUILD_MEMBER_LIST_UPDATE",
        payload(MEMBER_LIST_ACTIVITIES),
    );
    assert_eq!(
        presence::activity_of(&app, ADA),
        Some(quest_view(Some(FIXTURE_START)))
    );
    assert_eq!(presence::activity_of(&app, ME), None, "not the own one");
    assert_eq!(presence::activity_of(&app, RELAY), None, "an offline row");
}

#[test]
fn store_from_guild_create() {
    let mut app = logged_in(false);
    let ready = payload(READY);
    let mut guild = ready["guilds"][0].clone();
    guild["presences"] = json!([{
        "user": { "id": ADA.0.to_string() },
        "status": "online",
        "activities": [{ "type": 0, "name": NAME }],
    }]);
    dispatch(&mut app, "GUILD_CREATE", guild);
    assert_eq!(presence::activity_of(&app, ADA), Some(quest_view(None)));
}

fn ada_presence(status: &str, activities: Value) -> Value {
    let mut presence = payload(PRESENCE_ACTIVITY);
    presence["status"] = json!(status);
    presence["activities"] = activities;
    presence
}

#[test]
fn offline_removes_activity() {
    let mut app = logged_in(true);
    dispatch(&mut app, "PRESENCE_UPDATE", payload(PRESENCE_ACTIVITY));
    let mut offline = payload(PRESENCE_ACTIVITY);
    offline["status"] = json!("offline");
    dispatch(&mut app, "PRESENCE_UPDATE", offline);
    assert_eq!(presence::activity_of(&app, ADA), None);
    assert!(app.presence.activity_by_user.is_empty());
}

#[test]
fn empty_array_removes_activity() {
    let mut app = logged_in(true);
    dispatch(&mut app, "PRESENCE_UPDATE", payload(PRESENCE_ACTIVITY));
    dispatch(
        &mut app,
        "PRESENCE_UPDATE",
        ada_presence("online", json!([])),
    );
    assert_eq!(presence::activity_of(&app, ADA), None);
    dispatch(&mut app, "PRESENCE_UPDATE", payload(PRESENCE_ACTIVITY));
    let mut missing = payload(PRESENCE_ACTIVITY);
    missing
        .as_object_mut()
        .expect("object")
        .remove("activities");
    dispatch(&mut app, "PRESENCE_UPDATE", missing);
    assert_eq!(
        presence::activity_of(&app, ADA),
        None,
        "a missing key is none"
    );
}

#[test]
fn unknown_type_stores_nothing() {
    let mut app = logged_in(true);
    dispatch(
        &mut app,
        "PRESENCE_UPDATE",
        ada_presence("online", json!([{ "type": 2, "name": "Example Song" }])),
    );
    assert_eq!(presence::activity_of(&app, ADA), None);
    assert!(app.presence.activity_by_user.is_empty());
    // Not an array, or nonsense entries: none, and the presence still applies.
    dispatch(
        &mut app,
        "PRESENCE_UPDATE",
        ada_presence("dnd", json!({ "type": 0, "name": NAME })),
    );
    assert_eq!(presence::activity_of(&app, ADA), None);
    assert_eq!(app.presence.status(ADA), UserStatus::Dnd);
}

#[test]
fn ready_forgets_the_last_sessions_activities() {
    let mut app = logged_in(true);
    dispatch(&mut app, "PRESENCE_UPDATE", payload(PRESENCE_ACTIVITY));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(presence::activity_of(&app, ADA), None);
}

// ---------------------------------------------------------------------------------------
// A change held back by the pace, then another in the event that allows it (#1488)
// ---------------------------------------------------------------------------------------

fn third() -> SeenGame {
    game(GameKey::Steam(APP_ID + 2), "Third Example")
}

/// The activities of the one op 3 among `effects`.
fn only_frame(effects: &[Effect]) -> Value {
    let frames = op3_json(effects);
    assert_eq!(frames.len(), 1, "one op 3 for the event: {frames:?}");
    frames[0]["activities"].clone()
}

/// "Example Quest" shown at T0 + 15 s (one scan, #1549), and "Show how long I've been
/// playing" turned off at once: the change is held back.
fn quest_shown_then_time_off() -> App {
    let mut app = detecting(true);
    let effects = next_scan(&mut app, vec![quest()]);
    assert_eq!(sent_names(&effects), vec![vec![NAME.to_owned()]]);
    let effects = set(&mut app, GamesSettingChange::ShowElapsed(false));
    assert!(op3_json(&effects).is_empty(), "held back by the pace");
    app
}

#[test]
fn a_new_game_in_the_event_that_ends_the_pace_is_the_one_sent() {
    // #1488: the scan that brings "Second Example" in comes 15 s after the last show. The
    // frame showed the game held back ("Example Quest" without its start), then `[]` for
    // the new game, paced again: others saw the wrong game, then none, for 15 s.
    let mut app = quest_shown_then_time_off();
    let effects = next_scan(&mut app, vec![second()]);
    assert_eq!(only_frame(&effects), json!([{ "type": 0, "name": OTHER }]));
    assert!(schedules(&effects).is_empty(), "nothing held back");
    assert_eq!(
        rules::broadcast(&app, app.notif_settings.now()),
        Broadcast::Show(last_frame(&app).activities.expect("the key")[0].clone())
    );
}

// A control: it also passed before the fix of #1488.
#[test]
fn a_new_game_with_the_time_on_is_sent_once() {
    // The same scans with nothing held back: one frame, the new game and its start.
    let mut app = detecting(true);
    next_scan(&mut app, vec![quest()]);
    let effects = next_scan(&mut app, vec![second()]);
    let frame = only_frame(&effects);
    assert_eq!(frame[0]["name"], json!(OTHER));
    assert_eq!(
        frame[0]["started_at"].as_i64(),
        Some(i64::try_from(T0 + 30_000).expect("in range"))
    );
}

#[test]
fn a_third_game_in_the_event_that_ends_the_pace_is_the_one_sent() {
    let mut app = quest_shown_then_time_off();
    // T0 + 30 s: "Second Example" is in.
    let effects = next_scan(&mut app, vec![quest(), second()]);
    assert_eq!(only_frame(&effects), json!([{ "type": 0, "name": OTHER }]));
    // The time back on, held back again; T0 + 45 s: "Third Example" is in.
    let effects = set(&mut app, GamesSettingChange::ShowElapsed(true));
    assert!(op3_json(&effects).is_empty(), "held back by the pace");
    let effects = next_scan(&mut app, vec![second(), third()]);
    let frame = only_frame(&effects);
    assert_eq!(frame[0]["name"], json!("Third Example"));
    assert_eq!(
        frame[0]["started_at"].as_i64(),
        Some(i64::try_from(T0 + 45_000).expect("in range"))
    );
}

// A control: it also passed before the fix of #1488.
#[test]
fn the_shown_game_quitting_after_a_held_back_change() {
    let mut app = quest_shown_then_time_off();
    // One miss: gone, at once (#1549); the change held back is dropped with it.
    let effects = next_scan(&mut app, Vec::new());
    assert_eq!(only_frame(&effects), json!([]));
    assert!(schedules(&effects).is_empty());
}

#[test]
fn detection_off_in_the_event_that_ends_the_pace_sends_only_the_removal() {
    let mut app = quest_shown_then_time_off();
    advance(&mut app, SCAN);
    let effects = set(&mut app, GamesSettingChange::Detect(false));
    assert_eq!(only_frame(&effects), json!([]));
    assert!(schedules(&effects).is_empty());
    // On again: nothing until a scan sees a game.
    let effects = set(&mut app, GamesSettingChange::Detect(true));
    assert!(op3_json(&effects).is_empty());
    let effects = next_scan(&mut app, vec![second()]);
    assert_eq!(sent_names(&effects), vec![vec![OTHER.to_owned()]]);
}

// ---------------------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------------------

/// One step of a random session.
#[derive(Clone, Debug)]
enum Step {
    Scan(u8),
    Wait(u16),
    Detect(bool),
    Share(bool),
    Elapsed(bool),
    Hide(bool),
    Status(u8),
    Custom(bool),
    Idle(u16),
    Timers,
}

impl Step {
    fn is_games(&self) -> bool {
        matches!(
            self,
            Self::Scan(_)
                | Self::Detect(_)
                | Self::Share(_)
                | Self::Elapsed(_)
                | Self::Hide(_)
                | Self::Timers
        )
    }
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0u8..4).prop_map(Step::Scan),
        (0u16..30_000).prop_map(Step::Wait),
        any::<bool>().prop_map(Step::Detect),
        any::<bool>().prop_map(Step::Share),
        any::<bool>().prop_map(Step::Elapsed),
        any::<bool>().prop_map(Step::Hide),
        (0u8..4).prop_map(Step::Status),
        any::<bool>().prop_map(Step::Custom),
        (0u16..2_000).prop_map(Step::Idle),
        Just(Step::Timers),
    ]
}

/// Runs `step`, firing every timer it was handed when asked; returns the op 3s sent.
fn run(app: &mut App, step: &Step, timers: &mut Vec<TimerId>) -> Vec<Effect> {
    let effects = match step {
        Step::Scan(which) => {
            let games = match which {
                0 => Vec::new(),
                1 => vec![quest()],
                2 => vec![second()],
                _ => vec![quest(), second()],
            };
            next_scan(app, games)
        }
        Step::Wait(ms) => {
            advance(app, u64::from(*ms));
            Vec::new()
        }
        Step::Detect(on) => set(app, GamesSettingChange::Detect(*on)),
        Step::Share(on) => set(app, GamesSettingChange::Share(*on)),
        Step::Elapsed(on) => set(app, GamesSettingChange::ShowElapsed(*on)),
        Step::Hide(true) => games(app, GamesAction::Hide(GameKey::Steam(APP_ID))),
        Step::Hide(false) => games(app, GamesAction::Unhide(GameKey::Steam(APP_ID))),
        Step::Status(which) => user(
            app,
            UserAction::SetStatus {
                status: [
                    UserStatus::Online,
                    UserStatus::Idle,
                    UserStatus::Dnd,
                    UserStatus::Invisible,
                ][usize::from(*which)]
                .clone(),
                duration: None,
            },
        ),
        Step::Custom(on) => user(
            app,
            UserAction::SetCustomStatus(on.then(|| CustomStatusDraft {
                text: "heads down".to_owned(),
                emoji: None,
                clear_after: None,
            })),
        ),
        Step::Idle(seconds) => app.apply(CoreEvent::Idle(IdleState {
            idle_for: Duration::from_secs(u64::from(*seconds)),
        })),
        Step::Timers => {
            let mut effects = Vec::new();
            for timer in std::mem::take(timers) {
                effects.extend(app.apply(CoreEvent::Timer(timer)));
            }
            effects
        }
    };
    timers.extend(schedules(&effects).into_iter().map(|(id, _)| id));
    effects
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn nothing_shows_while_broadcast_is_not(
        supported in any::<bool>(),
        steps in proptest::collection::vec(step(), 1..40),
    ) {
        let mut app = logged_in(supported);
        let mut timers = Vec::new();
        for step in &steps {
            let effects = run(&mut app, step, &mut timers);
            let broadcast = rules::broadcast(&app, app.notif_settings.now());
            for frame in op3s(&effects) {
                match &frame.activities {
                    None => prop_assert!(!supported),
                    Some(activities) => {
                        prop_assert!(supported, "the key without the capability");
                        prop_assert!(activities.len() <= 1);
                        if let Broadcast::Not(_) = broadcast {
                            prop_assert!(activities.is_empty());
                        }
                        if let (Broadcast::Show(wanted), Some(sent)) =
                            (&broadcast, activities.first())
                        {
                            prop_assert_eq!(&sent.name, &wanted.name);
                        }
                    }
                }
                if frame.status == UserStatus::Invisible {
                    prop_assert!(frame.activities.as_ref().is_none_or(Vec::is_empty));
                }
            }
            prop_assert!(no_settings_write(&effects) || matches!(step, Step::Status(_) | Step::Custom(_)));
            // Every frame wanted is sent, unless it waits for the gateway's budget (#1154),
            // which then has no room (as of the last event: a wait moves the clock alone,
            // and this run fires timers only when a step asks).
            if presence::op3_held(&app) {
                if !matches!(step, Step::Wait(_)) {
                    prop_assert_eq!(presence::op3_room(&app), 0);
                }
            } else {
                prop_assert_eq!(Some(presence::own_frame(&app)), app.presence.me.last_sent.clone());
            }
        }
        // Liveness: past the budget's window and margin (and the pace), with the timers
        // fired, the frame wanted is the frame sent.
        for _ in 0..3 {
            advance(&mut app, 31_000);
            run(&mut app, &Step::Timers, &mut timers);
        }
        prop_assert!(!presence::op3_held(&app));
        prop_assert_eq!(Some(presence::own_frame(&app)), app.presence.me.last_sent.clone());
    }

    #[test]
    fn custom_status_is_the_same_without_games(
        supported in any::<bool>(),
        steps in proptest::collection::vec(step(), 1..40),
    ) {
        let mut with = logged_in(supported);
        let mut without = logged_in(supported);
        let (mut timers_with, mut timers_without) = (Vec::new(), Vec::new());
        for step in &steps {
            run(&mut with, step, &mut timers_with);
            if step.is_games() {
                if let Step::Scan(_) = step {
                    advance(&mut without, SCAN);
                }
            } else {
                run(&mut without, step, &mut timers_without);
            }
            prop_assert_eq!(
                presence::own_frame(&with).custom_status,
                presence::own_frame(&without).custom_status
            );
            prop_assert_eq!(
                presence::own_frame(&with).status,
                presence::own_frame(&without).status
            );
        }
    }
}

#[test]
fn activity_playing_is_what_is_sent() {
    // The frame's entry is `Activity::playing` of the game's name and start.
    let app = showing();
    let sent = last_frame(&app).activities.expect("key");
    assert_eq!(
        sent,
        vec![Activity::playing(NAME, Some(ts(T0 + SCAN))).expect("an activity")]
    );
}
