//! The Steam app id in the own presence (game icons client plan Task 2, spec §5.1, §5.4):
//! `steam_app_id` goes out only when the server has both `presence_activities` and
//! `game_icons`, the broadcast game's key is `GameKey::Steam`, and the game is shown. In every
//! other case the frame is the one the client sent before game icons, byte for byte.

use std::num::NonZeroU32;

use flaxative_core::games::rules::{self, Broadcast};
use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::PersistResult;
use flaxative_core::presence;
use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, GatewayState, LocalSettings, UserAction,
};
use fluxer_proto::gateway::Opcode;
use fluxer_proto::{GatewayEvent, Timestamp, UserStatus};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN_ICONS: &str =
    include_str!("../../../fixtures/instance/well_known_game_icons.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/ready_presences_activities.json");

const NAME: &str = "Example Quest";
/// 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
const SCAN: u64 = 15_000;

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(i64::try_from(ms).expect("in range")).expect("timestamp")
}

fn now_ms(app: &App) -> u64 {
    u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970")
}

fn advance(app: &mut App, ms: u64) {
    let now = now_ms(app);
    app.notif_settings.set_clock(Clock::Fixed(ts(now + ms)));
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn set(app: &mut App, change: GamesSettingChange) -> Vec<Effect> {
    user(app, UserAction::Games(GamesAction::Set(change)))
}

fn scan(app: &mut App, games: Vec<SeenGame>) -> Vec<Effect> {
    advance(app, SCAN);
    let at_ms = now_ms(app);
    app.apply(CoreEvent::Games(GamesEvent::Scan { at_ms, games }))
}

/// The server's flags, on both discovery and READY.
#[derive(Clone, Copy, Debug)]
struct Caps {
    presence_activities: bool,
    game_icons: bool,
}

/// Signed in and READY with the settings loaded, the clock at [`T0`].
fn logged_in(caps: Caps) -> App {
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
    let mut doc: Value = serde_json::from_str(WELL_KNOWN_ICONS).expect("fixture");
    doc["features"]["presence_activities"] = json!(caps.presence_activities);
    doc["features"]["game_icons"] = json!(caps.game_icons);
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(doc).expect("discovery"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    let frame: Value = serde_json::from_str(READY_ACTIVITIES).expect("fixture");
    let mut d = frame["d"].clone();
    let mut features = Vec::new();
    if caps.presence_activities {
        features.push("presence_activities");
    }
    if caps.game_icons {
        features.push("game_icons");
    }
    d["gateway_features"] = json!(features);
    let event = GatewayEvent::from_dispatch("READY", d).expect("READY");
    app.apply(CoreEvent::Gateway(event));
    assert_eq!(app.session.presence_activities, caps.presence_activities);
    assert_eq!(app.session.game_icons, caps.game_icons);
    app
}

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

/// `frame` without any `steam_app_id`: what the client sent before game icons.
fn without_app_id(mut frame: Value) -> Value {
    // `get_mut`, not indexing: indexing would add `"activities": null` to a frame without it.
    if let Some(entries) = frame.get_mut("activities").and_then(Value::as_array_mut) {
        for entry in entries {
            if let Some(entry) = entry.as_object_mut() {
                entry.remove("steam_app_id");
            }
        }
    }
    frame
}

/// The `steam_app_id`s a frame carries.
fn app_ids(frame: &Value) -> Vec<Value> {
    frame["activities"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.get("steam_app_id").cloned())
                .collect()
        })
        .unwrap_or_default()
}

fn steam(id: u32) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(id),
        name: NAME.to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    }
}

fn added() -> SeenGame {
    SeenGame {
        key: GameKey::exe("examplequest.exe").expect("an exe key"),
        name: NAME.to_owned(),
        source: Source::Added,
        pids: vec![8],
        started_ms: None,
    }
}

/// What may stop the game from showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Shown,
    Hidden,
    ShareOff,
    DetectOff,
    Invisible,
    Streaming,
}

const STATES: [State; 6] = [
    State::Shown,
    State::Hidden,
    State::ShareOff,
    State::DetectOff,
    State::Invisible,
    State::Streaming,
];

fn enter(app: &mut App, state: State, key: &GameKey) -> Vec<Effect> {
    match state {
        State::Shown => Vec::new(),
        State::Hidden => user(app, UserAction::Games(GamesAction::Hide(key.clone()))),
        State::ShareOff => set(app, GamesSettingChange::Share(false)),
        State::DetectOff => set(app, GamesSettingChange::Detect(false)),
        State::Invisible => user(
            app,
            UserAction::SetStatus {
                status: UserStatus::Invisible,
                duration: None,
            },
        ),
        State::Streaming => user(
            app,
            UserAction::Settings(SettingsAction::Local(LocalChange::Streamer(
                StreamerKey::Enabled,
                true,
            ))),
        ),
    }
}

/// Plays `game` to the end of its first show, then enters `state` and lets two more scans
/// and the pace pass. Returns every op 3 sent, in order.
fn play(app: &mut App, game: &SeenGame, state: State) -> Vec<Value> {
    let mut effects = set(app, GamesSettingChange::Detect(true));
    for _ in 0..2 {
        effects.extend(scan(app, vec![game.clone()]));
    }
    advance(app, 1_000);
    effects.extend(enter(app, state, &game.key));
    for _ in 0..2 {
        effects.extend(scan(app, vec![game.clone()]));
    }
    op3_json(&effects)
}

fn check_matrix(caps: Caps, game: &SeenGame, state: State) -> Result<(), TestCaseError> {
    let mut app = logged_in(caps);
    let mut today = logged_in(Caps {
        game_icons: false,
        ..caps
    });
    let frames = play(&mut app, game, state);
    let today_frames = play(&mut today, game, state);

    let id = match game.key {
        GameKey::Steam(id) => Some(id),
        GameKey::Exe(_) => None,
    };
    let may_send = caps.presence_activities && caps.game_icons && id.is_some();
    let sends_now = may_send && state == State::Shown;

    // Every frame is today's frame, with at most the game's own id added, and only when it
    // may be sent.
    prop_assert_eq!(frames.len(), today_frames.len());
    for (frame, before) in frames.iter().zip(&today_frames) {
        prop_assert!(!before.to_string().contains("steam_app_id"));
        prop_assert_eq!(&without_app_id(frame.clone()), before);
        let ids = app_ids(frame);
        if may_send {
            for sent in &ids {
                prop_assert_eq!(sent, &json!(id.expect("steam")));
            }
        } else {
            prop_assert!(ids.is_empty(), "{frame}");
        }
    }
    // The frame now (the one IDENTIFY would carry, too).
    let own = presence::own_frame(&app);
    prop_assert_eq!(Some(&own), app.presence.me.last_sent.as_ref());
    let own = serde_json::to_value(&own).expect("json");
    let today_own = serde_json::to_value(presence::own_frame(&today)).expect("json");
    prop_assert_eq!(&without_app_id(own.clone()), &today_own);
    if sends_now {
        prop_assert_eq!(app_ids(&own), vec![json!(id.expect("steam"))]);
        let Broadcast::Show(activity) = rules::broadcast(&app, app.notif_settings.now()) else {
            return Err(TestCaseError::fail("shown"));
        };
        prop_assert_eq!(activity.steam_app_id, id.and_then(NonZeroU32::new));
    } else {
        prop_assert!(app_ids(&own).is_empty(), "{own}");
        prop_assert_eq!(&own, &today_own);
    }
    Ok(())
}

fn state() -> impl Strategy<Value = State> {
    proptest::sample::select(STATES.to_vec())
}

fn game() -> impl Strategy<Value = SeenGame> {
    prop_oneof![(1..=u32::MAX).prop_map(steam), Just(added())]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn steam_app_id_frame_matrix(
        presence_activities in any::<bool>(),
        game_icons in any::<bool>(),
        game in game(),
        state in state(),
    ) {
        check_matrix(Caps { presence_activities, game_icons }, &game, state)?;
    }
}

#[test]
fn steam_app_id_frame_matrix_every_corner() {
    // The proptest samples; this walks every combination once, at the ids' extremes.
    for presence_activities in [false, true] {
        for game_icons in [false, true] {
            for game in [steam(1), steam(u32::MAX), steam(1_145_360), added()] {
                for state in STATES {
                    let caps = Caps {
                        presence_activities,
                        game_icons,
                    };
                    check_matrix(caps, &game, state)
                        .unwrap_or_else(|error| panic!("{caps:?} {state:?}: {error}"));
                }
            }
        }
    }
}

#[test]
fn shown_steam_game_sends_its_app_id() {
    let mut app = logged_in(Caps {
        presence_activities: true,
        game_icons: true,
    });
    let frames = play(&mut app, &steam(1_145_360), State::Shown);
    assert_eq!(frames.len(), 1);
    let first_seen = i64::try_from(T0 + SCAN).expect("in range");
    assert_eq!(
        frames[0]["activities"],
        json!([{ "type": 0, "name": NAME, "started_at": first_seen, "steam_app_id": 1_145_360 }])
    );
}

/// The effects of a run that sends the id, printed as a log line or a failed assertion would
/// print them (`{:?}` of `Effect::SendGateway`): neither the id nor the game's name is in the
/// text (spec §5.4: no `Debug` output names an app id), though the frame carries both.
#[test]
fn effect_debug_names_neither_app_id_nor_game() {
    let mut app = logged_in(Caps {
        presence_activities: true,
        game_icons: true,
    });
    let mut effects = set(&mut app, GamesSettingChange::Detect(true));
    for _ in 0..2 {
        effects.extend(scan(&mut app, vec![steam(1_145_360)]));
    }
    let frames = op3_json(&effects);
    assert_eq!(
        app_ids(&frames[0]),
        vec![json!(1_145_360)],
        "the id is sent"
    );
    let sends = effects
        .iter()
        .filter(|effect| matches!(effect, Effect::SendGateway(_)))
        .count();
    assert!(sends >= 1);
    for text in [format!("{effects:?}"), format!("{effects:#?}")] {
        assert!(!text.contains("1145360"), "{text}");
        assert!(!text.contains(NAME), "{text}");
        assert!(!text.contains("steam_app_id"), "{text}");
    }
}

#[test]
fn changing_only_the_app_id_is_a_frame_change() {
    // Two Steam games with the same display name and no time shown: only the id differs.
    let run = |game_icons: bool| {
        let mut app = logged_in(Caps {
            presence_activities: true,
            game_icons,
        });
        set(&mut app, GamesSettingChange::ShowElapsed(false));
        let mut effects = set(&mut app, GamesSettingChange::Detect(true));
        for _ in 0..2 {
            effects.extend(scan(&mut app, vec![steam(1_000_001)]));
        }
        let first = op3_json(&effects);
        let mut effects = Vec::new();
        for _ in 0..3 {
            effects.extend(scan(&mut app, vec![steam(1_000_002)]));
        }
        (first, op3_json(&effects), app)
    };
    let (first, switched, app) = run(true);
    assert_eq!(first.len(), 1);
    assert_eq!(app_ids(&first[0]), vec![json!(1_000_001)]);
    assert_eq!(switched.len(), 1, "the new id is a new frame: {switched:?}");
    assert_eq!(app_ids(&switched[0]), vec![json!(1_000_002)]);
    assert_eq!(
        switched[0]["activities"],
        json!([{ "type": 0, "name": NAME, "steam_app_id": 1_000_002 }])
    );
    assert_eq!(
        app.presence.me.last_sent.as_ref().map(|frame| frame
            .activities
            .as_ref()
            .and_then(|entries| entries.first())
            .and_then(|entry| entry.steam_app_id)),
        Some(NonZeroU32::new(1_000_002))
    );
    // Without the capability the two games are the same activity: nothing new is sent.
    let (first, switched, _) = run(false);
    assert_eq!(first.len(), 1);
    assert!(switched.is_empty(), "{switched:?}");
}

#[test]
fn user_named_game_sends_no_app_id() {
    // Privacy review, 2026-11-28: a name the user chose is never paired with an app id, whose
    // icon would show the game the name hides. Today a user names a game only by adding it
    // (`Source::Added`, keyed by its executable); a Steam key arriving with a user's name
    // (any future rename path) is held to the same rule.
    for game in [
        added(),
        SeenGame {
            source: Source::Added,
            name: "Totally Not Hades".to_owned(),
            ..steam(1_145_360)
        },
    ] {
        let mut app = logged_in(Caps {
            presence_activities: true,
            game_icons: true,
        });
        let frames = play(&mut app, &game, State::Shown);
        assert!(!frames.is_empty(), "the game is shown");
        for frame in &frames {
            assert!(app_ids(frame).is_empty(), "{frame}");
        }
        match rules::broadcast(&app, app.notif_settings.now()) {
            Broadcast::Show(activity) => assert_eq!(activity.steam_app_id, None),
            Broadcast::Not(why) => panic!("not shown: {why:?}"),
        }
    }
}

/// A READY on a new connection (a reconnect), with `caps`'s gateway features.
fn ready_again(app: &mut App, caps: Caps) -> Vec<Effect> {
    let frame: Value = serde_json::from_str(READY_ACTIVITIES).expect("fixture");
    let mut d = frame["d"].clone();
    let mut features = Vec::new();
    if caps.presence_activities {
        features.push("presence_activities");
    }
    if caps.game_icons {
        features.push("game_icons");
    }
    d["gateway_features"] = json!(features);
    let event = GatewayEvent::from_dispatch("READY", d).expect("READY");
    app.apply(CoreEvent::Gateway(event))
}

const BOTH: Caps = Caps {
    presence_activities: true,
    game_icons: true,
};

/// Whole-branch review, item 1: IDENTIFY carries the game without its id (the new connection's
/// capability is not known yet), so once READY says the connection has game icons the store
/// sends its op 3 again, with the id, at once (a frame that only adds the id is not a show the
/// pace holds back).
#[test]
fn ready_with_game_icons_resends_the_app_id() {
    let mut app = logged_in(BOTH);
    let frames = play(&mut app, &steam(1_145_360), State::Shown);
    assert_eq!(app_ids(&frames[0]), vec![json!(1_145_360)]);
    // The socket dropped and a new session identified: READY with game icons, at once.
    let frames = op3_json(&ready_again(&mut app, BOTH));
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!(app_ids(&frames[0]), vec![json!(1_145_360)]);
    assert_eq!(frames[0]["activities"][0]["name"], NAME);
    // Another READY much later: once more, since IDENTIFY left the id out again.
    advance(&mut app, 60_000);
    let frames = op3_json(&ready_again(&mut app, BOTH));
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!(app_ids(&frames[0]), vec![json!(1_145_360)]);
}

/// Whole-branch review, item 2: a READY that withdraws game icons within the pace of the show
/// must not leave the id on the frame the pace keeps: no later op 3 carries it.
#[test]
fn ready_without_game_icons_strips_the_kept_app_id() {
    let mut app = logged_in(BOTH);
    let mut effects = set(&mut app, GamesSettingChange::Detect(true));
    // The second scan shows the game; the next READY comes within the pace (15 s) of it.
    effects.extend(scan(&mut app, vec![steam(1_145_360)]));
    app.notif_settings
        .set_clock(Clock::Fixed(ts(now_ms(&app) - SCAN + 500)));
    let at_ms = now_ms(&app);
    effects.extend(app.apply(CoreEvent::Games(GamesEvent::Scan {
        at_ms,
        games: vec![steam(1_145_360)],
    })));
    let frames = op3_json(&effects);
    assert_eq!(
        app_ids(frames.last().expect("shown")),
        vec![json!(1_145_360)]
    );
    advance(&mut app, 1_000);
    let mut effects = ready_again(
        &mut app,
        Caps {
            presence_activities: true,
            game_icons: false,
        },
    );
    assert!(!app.session.game_icons);
    advance(&mut app, 1_000);
    effects.extend(user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: None,
        },
    ));
    let frames = op3_json(&effects);
    assert!(!frames.is_empty(), "the status change was sent");
    for frame in &frames {
        assert!(app_ids(frame).is_empty(), "{frame}");
    }
    assert!(
        frames
            .iter()
            .any(|frame| frame["activities"][0]["name"] == NAME),
        "the game is still shown: {frames:?}"
    );
    assert!(app_ids(&serde_json::to_value(presence::own_frame(&app)).expect("json")).is_empty());
}

/// #1154: the op 3 the store sends again after a READY with game icons (IDENTIFY left the id
/// out) is the new connection's first op 3, and counts against its budget: three changes
/// more fit at once, a fourth waits for a slot (the fifth is kept for removals).
#[test]
fn the_app_id_resend_after_ready_counts_against_the_budget() {
    let mut app = logged_in(BOTH);
    play(&mut app, &steam(1_145_360), State::Shown);
    advance(&mut app, 60_000);
    for state in [
        GatewayState::Reconnecting,
        GatewayState::Connecting,
        GatewayState::Identifying,
        GatewayState::Ready {
            session_id: "s2".to_owned(),
        },
    ] {
        assert!(op3_json(&app.apply(CoreEvent::GatewayState(state))).is_empty());
    }
    let frames = op3_json(&ready_again(&mut app, BOTH));
    assert_eq!(frames.len(), 1, "the id sent again: {frames:?}");
    assert_eq!(app_ids(&frames[0]), vec![json!(1_145_360)]);
    for status in [UserStatus::Dnd, UserStatus::Idle, UserStatus::Online] {
        advance(&mut app, 100);
        let frames = op3_json(&user(
            &mut app,
            UserAction::SetStatus {
                status: status.clone(),
                duration: None,
            },
        ));
        assert_eq!(frames.len(), 1, "{status:?}");
    }
    advance(&mut app, 100);
    let frames = op3_json(&user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: None,
        },
    ));
    assert!(frames.is_empty(), "the re-send counted: {frames:?}");
}
