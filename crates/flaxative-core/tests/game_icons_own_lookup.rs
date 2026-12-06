//! The own icon lookup (game icons client plan Task 3, Decision 4, spec §6.7): a user never
//! receives his own presence, so the own row and card learn the icon of the game they
//! broadcast from `POST /game-icons/steam/lookup`, asked once per app id per run, plus once
//! more 10 s after a `null` answer (the server may still be fetching the icon).

use std::num::NonZeroU32;
use std::time::Duration;

use flaxative_core::games::icons::{OWN_ICON_RETRY, SteamAppId, own_icon};
use flaxative_core::games::{
    AddedGame, GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::PersistResult;
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, LocalSettings,
    TimerId, UserAction,
};
use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN_ICONS: &str =
    include_str!("../../../fixtures/instance/well_known_game_icons.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/ready_presences_activities.json");
const READY_ICONS: &str = include_str!("../../../fixtures/gateway/ready_game_icons.json");

const HASH: &str = "3f9c0a7d12e4b8a6";
const COVER: &str = "9a0b1c2d3e4f5a6b";
const QUEST: u32 = 1_000_001;
const RACER: u32 = 1_000_002;
/// 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
const SCAN: u64 = 15_000;
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(i64::try_from(ms).expect("in range")).expect("timestamp")
}

fn advance(app: &mut App, ms: u64) {
    let now = u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970");
    app.notif_settings.set_clock(Clock::Fixed(ts(now + ms)));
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

fn discovery(game_icons: bool) -> WellKnown {
    let mut doc: Value = serde_json::from_str(WELL_KNOWN_ICONS).expect("fixture");
    doc["features"]["game_icons"] = json!(game_icons);
    serde_json::from_value(doc).expect("discovery")
}

/// Signed in and READY, the capability on both sides when `game_icons`, detection on.
fn ready(game_icons: bool) -> App {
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
    app.apply(CoreEvent::Api(ApiResult::Discover(discovery(game_icons))));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    let ready = if game_icons {
        READY_ICONS
    } else {
        READY_ACTIVITIES
    };
    dispatch(&mut app, "READY", payload(ready));
    assert_eq!(app.session.user().map(|user| user.id), Some(ME));
    assert_eq!(app.session.game_icons, game_icons);
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    app
}

fn steam_game(id: u32, name: &str) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(id),
        name: name.to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    }
}

fn quest() -> SeenGame {
    steam_game(QUEST, "Example Quest")
}

fn racer() -> SeenGame {
    steam_game(RACER, "Example Racer")
}

fn scan(app: &mut App, games: Vec<SeenGame>) -> Vec<Effect> {
    advance(app, SCAN);
    let at_ms = u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970");
    app.apply(CoreEvent::Games(GamesEvent::Scan { at_ms, games }))
}

/// Two scans with `games`: the tracker counts a game in after two (and out after two misses).
fn play(app: &mut App, games: &[SeenGame]) -> Vec<Effect> {
    let mut effects = scan(app, games.to_vec());
    effects.extend(scan(app, games.to_vec()));
    effects
}

fn id(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).expect("not zero")
}

/// The own icon lookups among `effects`, with their effect ids.
fn lookups(effects: &[Effect]) -> Vec<(EffectId, NonZeroU32)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::OwnGameIcon { app_id },
            } => Some((*id, app_id.get())),
            _ => None,
        })
        .collect()
}

/// The timers of [`OWN_ICON_RETRY`] among `effects`.
fn retries(effects: &[Effect]) -> Vec<TimerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == OWN_ICON_RETRY => Some(*id),
            _ => None,
        })
        .collect()
}

/// The answer to the lookup of `app_id` on its way (an effect id nothing waits for when none
/// is: an answer that is dropped).
fn answer(app: &mut App, app_id: u32, icon: Option<GameIcon>) -> Vec<Effect> {
    let request = app
        .own_game_icons
        .request_of(id(app_id))
        .unwrap_or(EffectId(u64::MAX));
    answer_to(app, request, app_id, icon)
}

fn answer_to(app: &mut App, request: EffectId, app_id: u32, icon: Option<GameIcon>) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::OwnGameIcon {
        id: request,
        app_id: SteamAppId::new(id(app_id)),
        icon,
    }))
}

/// An icon with its cover: a complete answer.
fn steam_icon() -> GameIcon {
    GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(HASH).expect("hash"),
        cover: Some(IconHash::parse(COVER).expect("cover")),
    }
}

/// An icon the instance has no cover for (yet).
fn icon_alone() -> GameIcon {
    GameIcon {
        cover: None,
        ..steam_icon()
    }
}

#[test]
fn retry_is_ten_seconds() {
    assert_eq!(OWN_ICON_RETRY, Duration::from_secs(10));
}

#[test]
fn own_lookup_once_plus_one_retry() {
    let mut app = ready(true);
    // A Steam game shown: one lookup for its id.
    let effects = play(&mut app, &[quest()]);
    assert_eq!(
        lookups(&effects)
            .iter()
            .map(|(_, id)| *id)
            .collect::<Vec<_>>(),
        vec![id(QUEST)]
    );
    assert_eq!(own_icon(&app, id(QUEST)), None, "nothing known yet");
    // Still shown, scan after scan: no second request while the first is on its way.
    let mut later = Vec::new();
    for _ in 0..8 {
        later.extend(scan(&mut app, vec![quest()]));
    }
    assert!(lookups(&later).is_empty(), "{later:?}");

    // A `null` answer: one timer of 10 s, and nothing asked yet.
    let effects = answer(&mut app, QUEST, None);
    assert!(lookups(&effects).is_empty());
    let timers = retries(&effects);
    assert_eq!(timers.len(), 1, "{effects:?}");
    // Its timer: one more request.
    let effects = app.apply(CoreEvent::Timer(timers[0]));
    assert_eq!(lookups(&effects).len(), 1, "{effects:?}");
    assert_eq!(lookups(&effects)[0].1, id(QUEST));
    // A second `null`: nothing more for that id this run, however long it is played.
    let mut effects = answer(&mut app, QUEST, None);
    assert!(retries(&effects).is_empty(), "{effects:?}");
    for _ in 0..40 {
        effects.extend(scan(&mut app, vec![quest()]));
    }
    // The timer firing again (a duplicate) asks nothing either.
    effects.extend(app.apply(CoreEvent::Timer(timers[0])));
    assert!(lookups(&effects).is_empty(), "{effects:?}");
    assert_eq!(own_icon(&app, id(QUEST)), None);
}

#[test]
fn icon_answer_needs_no_retry() {
    let mut app = ready(true);
    let effects = play(&mut app, &[quest()]);
    assert_eq!(lookups(&effects).len(), 1);
    let effects = answer(&mut app, QUEST, Some(steam_icon()));
    assert!(retries(&effects).is_empty(), "{effects:?}");
    assert!(lookups(&effects).is_empty());
    assert_eq!(own_icon(&app, id(QUEST)), Some(steam_icon()));
    let mut effects = Vec::new();
    for _ in 0..20 {
        effects.extend(scan(&mut app, vec![quest()]));
    }
    assert!(lookups(&effects).is_empty(), "{effects:?}");
    // An icon found on the retry is kept too.
    let mut app = ready(true);
    play(&mut app, &[quest()]);
    let timer = retries(&answer(&mut app, QUEST, None))[0];
    assert_eq!(lookups(&app.apply(CoreEvent::Timer(timer))).len(), 1);
    let effects = answer(&mut app, QUEST, Some(steam_icon()));
    assert!(retries(&effects).is_empty());
    assert_eq!(own_icon(&app, id(QUEST)), Some(steam_icon()));
}

#[test]
fn failed_request_counts_as_null() {
    let mut app = ready(true);
    let effects = play(&mut app, &[quest()]);
    let (request, _) = lookups(&effects)[0];
    // A transport error: the same single retry.
    let effects = app.apply(CoreEvent::EffectFailed {
        id: request,
        error: CoreError::Network("connection reset".to_owned()),
    });
    assert!(lookups(&effects).is_empty());
    let timers = retries(&effects);
    assert_eq!(timers.len(), 1, "{effects:?}");
    let effects = app.apply(CoreEvent::Timer(timers[0]));
    let again = lookups(&effects);
    assert_eq!(again.len(), 1);
    // The retry failing too (a 5xx): done for the run.
    let effects = app.apply(CoreEvent::EffectFailed {
        id: again[0].0,
        error: CoreError::Http {
            status: 503,
            code: None,
            message: "busy".to_owned(),
        },
    });
    assert!(retries(&effects).is_empty(), "{effects:?}");
    let mut effects = Vec::new();
    for _ in 0..20 {
        effects.extend(scan(&mut app, vec![quest()]));
    }
    assert!(lookups(&effects).is_empty(), "{effects:?}");
    // Another request's failure is not taken as the lookup's.
    let mut app = ready(true);
    play(&mut app, &[quest()]);
    let effects = app.apply(CoreEvent::EffectFailed {
        id: EffectId(999_999),
        error: CoreError::Network("elsewhere".to_owned()),
    });
    assert!(retries(&effects).is_empty());
}

#[test]
fn switching_games_asks_each_id_once() {
    let mut app = ready(true);
    let mut effects = play(&mut app, &[quest()]);
    // A, then B (A counted out after two misses), then A again.
    effects.extend(play(&mut app, &[racer()]));
    effects.extend(play(&mut app, &[racer()]));
    effects.extend(play(&mut app, &[quest()]));
    effects.extend(play(&mut app, &[quest()]));
    let asked: Vec<NonZeroU32> = lookups(&effects).iter().map(|(_, id)| *id).collect();
    assert_eq!(asked, vec![id(QUEST), id(RACER)], "{effects:?}");
    // Answers in any order land on their own id.
    answer(&mut app, RACER, Some(steam_icon()));
    assert_eq!(own_icon(&app, id(RACER)), Some(steam_icon()));
    assert_eq!(own_icon(&app, id(QUEST)), None);
}

#[test]
fn no_lookup_for_added_games_or_without_capability() {
    // A hand-added game sends no app id, so nothing is looked up.
    let mut app = ready(true);
    let mut effects = user(
        &mut app,
        UserAction::Games(GamesAction::Add(AddedGame {
            exe: "hades.exe".to_owned(),
            name: "Hades".to_owned(),
        })),
    );
    let added = SeenGame {
        key: GameKey::exe("hades.exe").expect("a key"),
        name: "Hades".to_owned(),
        source: Source::Added,
        pids: vec![9],
        started_ms: None,
    };
    for _ in 0..10 {
        effects.extend(scan(&mut app, vec![added.clone()]));
    }
    assert!(lookups(&effects).is_empty(), "{effects:?}");

    // Without the capability: a Steam game for minutes, never a lookup.
    let mut app = ready(false);
    let mut effects = Vec::new();
    for _ in 0..20 {
        effects.extend(scan(&mut app, vec![quest()]));
    }
    assert!(lookups(&effects).is_empty(), "{effects:?}");
    // An answer that arrives anyway is not shown.
    answer(&mut app, QUEST, Some(steam_icon()));
    assert_eq!(own_icon(&app, id(QUEST)), None);

    // Sharing off: the game is not broadcast, so not looked up.
    let mut app = ready(true);
    let mut effects = user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Share(false))),
    );
    for _ in 0..10 {
        effects.extend(scan(&mut app, vec![quest()]));
    }
    assert!(lookups(&effects).is_empty(), "{effects:?}");
}

#[test]
fn logout_and_capability_loss_empty_the_map() {
    // Logout: the answer is forgotten, and a retry timer firing afterwards sends nothing.
    let mut app = ready(true);
    play(&mut app, &[quest()]);
    let timer = retries(&answer(&mut app, QUEST, None))[0];
    user(&mut app, UserAction::Logout);
    assert!(app.session.user().is_none());
    let effects = app.apply(CoreEvent::Timer(timer));
    assert!(lookups(&effects).is_empty(), "{effects:?}");

    // The capability lost (a READY without it): the same, and an icon known before is gone.
    let mut app = ready(true);
    play(&mut app, &[quest()]);
    answer(&mut app, QUEST, Some(steam_icon()));
    play(&mut app, &[racer()]);
    play(&mut app, &[racer()]);
    let timer = retries(&answer(&mut app, RACER, None))[0];
    let mut effects = dispatch(&mut app, "READY", payload(READY_ACTIVITIES));
    assert!(!app.session.game_icons);
    assert_eq!(own_icon(&app, id(QUEST)), None);
    effects.extend(app.apply(CoreEvent::Timer(timer)));
    effects.extend(scan(&mut app, vec![racer()]));
    assert!(lookups(&effects).is_empty(), "{effects:?}");
    // It comes back: the map was emptied, so the shown game is asked for afresh.
    let effects = dispatch(&mut app, "READY", payload(READY_ICONS));
    let mut effects = effects;
    effects.extend(scan(&mut app, vec![racer()]));
    let asked: Vec<NonZeroU32> = lookups(&effects).iter().map(|(_, id)| *id).collect();
    assert_eq!(asked, vec![id(RACER)], "{effects:?}");
}

#[test]
fn lookup_debug_names_no_app_id() {
    // The lookup's request, its answer and the store's state print no app id or hash with
    // `Debug` (spec §5.4). (The op 3 envelope itself is JSON and does carry the id, as it
    // carries the name: it is sent, never logged.)
    let mut app = ready(true);
    let mut printed = String::new();
    for effect in play(&mut app, &[quest()]) {
        if matches!(effect, Effect::Api { .. } | Effect::Schedule { .. }) {
            printed.push_str(&format!("{effect:?}\n"));
        }
    }
    answer(&mut app, QUEST, Some(steam_icon()));
    printed.push_str(&format!(
        "{:?}\n{:?}\n",
        app.own_game_icons,
        app.own_game_icons.lookup(id(QUEST))
    ));
    let event = CoreEvent::Api(ApiResult::OwnGameIcon {
        id: EffectId(1),
        app_id: SteamAppId::new(id(QUEST)),
        icon: Some(steam_icon()),
    });
    printed.push_str(&format!("{event:?}\n{:?}\n", SteamAppId::new(id(QUEST))));
    assert!(printed.contains("OwnGameIcon"), "{printed}");
    assert!(!printed.contains("1000001"), "{printed}");
    assert!(!printed.contains(HASH), "{printed}");
}

/// Whole-branch review, item 3: a lookup that failed twice (offline, a 5xx) is asked again
/// after the next READY (a new connection), at most twice more, and its icon is then shown.
#[test]
fn failed_lookups_are_asked_again_after_ready() {
    let mut app = ready(true);
    let (first, _) = lookups(&play(&mut app, &[quest()]))[0];
    let offline = || CoreError::Network("offline".to_owned());
    let effects = app.apply(CoreEvent::EffectFailed {
        id: first,
        error: offline(),
    });
    let timer = retries(&effects)[0];
    let (second, _) = lookups(&app.apply(CoreEvent::Timer(timer)))[0];
    app.apply(CoreEvent::EffectFailed {
        id: second,
        error: offline(),
    });
    assert_eq!(
        app.own_game_icons.lookup(id(QUEST)),
        Some(flaxative_core::games::icons::Lookup::Done)
    );
    // The connection comes back: READY, and the lookup goes out again, once.
    let effects = dispatch(&mut app, "READY", payload(READY_ICONS));
    let again = lookups(&effects);
    assert_eq!(
        again.iter().map(|(_, id)| *id).collect::<Vec<_>>(),
        vec![id(QUEST)]
    );
    let mut later = Vec::new();
    for _ in 0..5 {
        later.extend(scan(&mut app, vec![quest()]));
    }
    assert!(lookups(&later).is_empty(), "{later:?}");
    answer_to(&mut app, again[0].0, QUEST, Some(steam_icon()));
    assert_eq!(own_icon(&app, id(QUEST)), Some(steam_icon()));
    // An icon already known is not asked again on the next READY.
    let effects = dispatch(&mut app, "READY", payload(READY_ICONS));
    assert!(lookups(&effects).is_empty(), "{effects:?}");
    assert_eq!(own_icon(&app, id(QUEST)), Some(steam_icon()));
}

/// Whole-branch review, item 4: an answer is matched to its request, so one from before a
/// capability flap (or a logout and login) is dropped, and only the new request's answer
/// counts.
#[test]
fn stale_answers_are_dropped() {
    let mut app = ready(true);
    let (old, _) = lookups(&play(&mut app, &[quest()]))[0];
    // The capability goes and comes back: the map is emptied and the game asked afresh.
    dispatch(&mut app, "READY", payload(READY_ACTIVITIES));
    let effects = dispatch(&mut app, "READY", payload(READY_ICONS));
    let (new, _) = lookups(&effects)[0];
    assert_ne!(old, new);
    // The old request's answer arrives late: dropped, the new one is still awaited.
    let effects = answer_to(&mut app, old, QUEST, Some(steam_icon()));
    assert_eq!(own_icon(&app, id(QUEST)), None, "a stale answer was taken");
    assert!(retries(&effects).is_empty());
    assert_eq!(
        app.own_game_icons.lookup(id(QUEST)),
        Some(flaxative_core::games::icons::Lookup::Pending)
    );
    // A stale failure neither: no retry is timed for it.
    let effects = app.apply(CoreEvent::EffectFailed {
        id: old,
        error: CoreError::Network("late".to_owned()),
    });
    assert!(retries(&effects).is_empty(), "{effects:?}");
    answer_to(&mut app, new, QUEST, Some(steam_icon()));
    assert_eq!(own_icon(&app, id(QUEST)), Some(steam_icon()));
}

/// Charles, 2026-11-29: Cyberpunk stayed the blurry icon after the server had stored its
/// cover, because the first answer (icon alone) was kept for the whole run.
#[test]
fn an_icon_without_a_cover_is_asked_once_more_after_the_retry_time() {
    let mut app = ready(true);
    play(&mut app, &[quest()]);
    let effects = answer(&mut app, QUEST, Some(icon_alone()));
    assert_eq!(
        own_icon(&app, id(QUEST)),
        Some(icon_alone()),
        "shown meanwhile"
    );
    let timers = retries(&effects);
    assert_eq!(timers.len(), 1, "{effects:?}");
    assert!(lookups(&effects).is_empty());
    let effects = app.apply(CoreEvent::Timer(timers[0]));
    assert_eq!(lookups(&effects).len(), 1, "{effects:?}");
    let effects = answer(&mut app, QUEST, Some(steam_icon()));
    assert_eq!(
        own_icon(&app, id(QUEST)),
        Some(steam_icon()),
        "the cover is taken"
    );
    assert!(retries(&effects).is_empty() && lookups(&effects).is_empty());
    // With a cover nothing more is asked, however long the game runs or however often it starts.
    let mut effects = Vec::new();
    for _ in 0..4 {
        effects.extend(play(&mut app, &[]));
        effects.extend(play(&mut app, &[quest()]));
    }
    assert!(lookups(&effects).is_empty(), "{effects:?}");
}

#[test]
fn still_no_cover_after_the_retry_asks_again_only_when_the_game_starts_again() {
    let mut app = ready(true);
    play(&mut app, &[quest()]);
    let timer = retries(&answer(&mut app, QUEST, Some(icon_alone())))[0];
    app.apply(CoreEvent::Timer(timer));
    let effects = answer(&mut app, QUEST, Some(icon_alone()));
    assert!(
        retries(&effects).is_empty(),
        "one timed re-ask only: {effects:?}"
    );
    // While the game keeps running: nothing.
    let mut effects = Vec::new();
    for _ in 0..20 {
        effects.extend(scan(&mut app, vec![quest()]));
    }
    assert!(lookups(&effects).is_empty(), "{effects:?}");
    // Stopped and started again: one request, and its cover is taken.
    play(&mut app, &[]);
    let effects = play(&mut app, &[quest()]);
    assert_eq!(lookups(&effects).len(), 1, "{effects:?}");
    answer(&mut app, QUEST, Some(steam_icon()));
    assert_eq!(own_icon(&app, id(QUEST)), Some(steam_icon()));
}

#[test]
fn a_failed_or_empty_re_ask_keeps_the_icon_and_never_doubles_a_request() {
    let mut app = ready(true);
    play(&mut app, &[quest()]);
    let timer = retries(&answer(&mut app, QUEST, Some(icon_alone())))[0];
    // The game is started again while nothing is on its way: one request...
    play(&mut app, &[]);
    assert_eq!(lookups(&play(&mut app, &[quest()])).len(), 1);
    // ...and the timer firing meanwhile adds no second one.
    assert!(lookups(&app.apply(CoreEvent::Timer(timer))).is_empty());
    // A null answer to it does not take the icon away.
    answer(&mut app, QUEST, None);
    assert_eq!(own_icon(&app, id(QUEST)), Some(icon_alone()));
}
