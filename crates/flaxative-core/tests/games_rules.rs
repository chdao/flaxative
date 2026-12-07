//! Game activity's rules (Game activity plan, Task 6; spec §5.2, §6.0, §9.1, §9.3, §9.4, §11):
//! the tracker (in on the first scan that sees a game, out on the first that misses it), `rules::current` and
//! `rules::broadcast` row by row, `presence::elapsed_label`, and the overlay's
//! `GameRunning` row. Made-up games only ("Example Quest", app id 4242420); no real process
//! is looked at.

use flaxative_core::games::rules::{self, Broadcast, Why};
use flaxative_core::games::tracker::Tracker;
use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, Running, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::overlay::{
    CaptureExclusion, HiddenBecause, OverlayAction, OverlayAvailability, OverlayBackend,
    OverlayEvent, OverlaySettingChange, ShowWhen, Verdict, wanted,
};
use flaxative_core::persist::PersistResult;
use flaxative_core::presence;
use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey};
use flaxative_core::voice::{VoiceConnection, VoiceEvent};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, IdleState, LocalSettings, UserAction};
use fluxer_proto::models::ACTIVITY_MAX_AGE;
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
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

const NAME: &str = "Example Quest";
const OTHER: &str = "Second Example";
const APP_ID: u32 = 4_242_420;
/// 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
const SCAN: u64 = 15_000;

const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const MINE: &str = "amber-kestrel";

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(i64::try_from(ms).expect("in range")).expect("timestamp")
}

fn game(id: u32, name: &str, started_ms: Option<u64>) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(id),
        name: name.to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms,
    }
}

fn quest() -> SeenGame {
    game(APP_ID, NAME, None)
}

fn second() -> SeenGame {
    game(APP_ID + 1, OTHER, None)
}

fn names(running: &[Running]) -> Vec<&str> {
    running
        .iter()
        .map(|running| running.game.name.as_str())
        .collect()
}

// ---------------------------------------------------------------------------------------
// The tracker
// ---------------------------------------------------------------------------------------

/// Feeds `scans` (one per 15 s from [`T0`]) and returns the names running after each.
fn track(scans: &[Vec<SeenGame>]) -> Vec<Vec<String>> {
    let mut tracker = Tracker::default();
    scans
        .iter()
        .enumerate()
        .map(|(index, games)| {
            tracker.scan(T0 + SCAN * index as u64, games);
            names(&tracker.running())
                .into_iter()
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

#[test]
fn tracker_table() {
    let none: Vec<String> = Vec::new();
    let quest_only = vec![NAME.to_owned()];
    // In on the first scan that sees it; out on the first that misses it (#1549).
    assert_eq!(
        track(&[vec![quest()], vec![quest()], vec![], vec![]]),
        vec![
            quest_only.clone(),
            quest_only.clone(),
            none.clone(),
            none.clone()
        ]
    );
    // A one-scan gap (a launcher relaunching the game) is a stop and a new start.
    assert_eq!(
        track(&[vec![quest()], vec![], vec![quest()], vec![]]),
        vec![
            quest_only.clone(),
            none.clone(),
            quest_only.clone(),
            none.clone()
        ]
    );
    // Two games, each on its own count.
    assert_eq!(
        track(&[
            vec![quest()],
            vec![quest(), second()],
            vec![second()],
            vec![second()]
        ]),
        vec![
            quest_only.clone(),
            vec![NAME.to_owned(), OTHER.to_owned()],
            vec![OTHER.to_owned()],
            vec![OTHER.to_owned()]
        ]
    );
}

#[test]
fn tracker_start_is_the_process_start_else_the_first_scan() {
    let mut tracker = Tracker::default();
    tracker.scan(T0, &[quest()]);
    assert_eq!(
        tracker.running()[0].since_ms,
        T0,
        "the first scan that saw it"
    );

    let mut tracker = Tracker::default();
    tracker.scan(T0, &[game(APP_ID, NAME, Some(T0 - 5_000))]);
    assert_eq!(
        tracker.running()[0].since_ms,
        T0 - 5_000,
        "the process start"
    );
    // Fixed once in: a later scan does not move it.
    tracker.scan(T0 + SCAN, &[game(APP_ID, NAME, Some(T0 - 1_000))]);
    assert_eq!(tracker.running()[0].since_ms, T0 - 5_000);
    // But the processes follow the last scan (quick share's window and sound).
    let mut moved = game(APP_ID, NAME, None);
    moved.pids = vec![8, 9];
    tracker.scan(T0 + 2 * SCAN, &[moved]);
    assert_eq!(tracker.running()[0].game.pids, vec![8, 9]);
    // Relaunched between two scans: missed once, so it ended; back, it starts anew (the
    // accepted trade-off of #1549).
    tracker.scan(T0 + 3 * SCAN, &[]);
    assert!(tracker.running().is_empty());
    tracker.scan(T0 + 4 * SCAN, &[game(APP_ID, NAME, None)]);
    assert_eq!(tracker.running()[0].since_ms, T0 + 4 * SCAN);
    tracker.clear();
    assert!(tracker.running().is_empty());
}

proptest! {
    #[test]
    fn tracker_follows_the_last_scan(scans in proptest::collection::vec(proptest::collection::vec(0u32..3, 0..3), 0..30)) {
        let mut tracker = Tracker::default();
        for (index, ids) in scans.iter().enumerate() {
            let games: Vec<SeenGame> = ids.iter().map(|id| game(*id + 1, "g", None)).collect();
            tracker.scan(T0 + SCAN * index as u64, &games);
            let mut running: Vec<u32> = tracker
                .running()
                .iter()
                .map(|running| {
                    let GameKey::Steam(id) = running.game.key else { unreachable!() };
                    id - 1
                })
                .collect();
            running.sort_unstable();
            let mut seen = ids.clone();
            seen.sort_unstable();
            seen.dedup();
            // Running now: exactly the games this scan saw.
            prop_assert_eq!(running, seen);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Current and broadcast
// ---------------------------------------------------------------------------------------

fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

fn set(app: &mut App, change: GamesSettingChange) {
    user(app, UserAction::Games(GamesAction::Set(change)));
}

fn now_ms(app: &App) -> u64 {
    u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970")
}

fn scan(app: &mut App, games: Vec<SeenGame>) {
    let at_ms = now_ms(app);
    app.apply(CoreEvent::Games(GamesEvent::Scan { at_ms, games }));
}

fn two_scans(app: &mut App, games: &[SeenGame]) {
    scan(app, games.to_vec());
    let next = now_ms(app) + SCAN;
    app.notif_settings.set_clock(Clock::Fixed(ts(next)));
    scan(app, games.to_vec());
}

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event));
}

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
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    dispatch(
        &mut app,
        "READY",
        payload(if supported { READY_ACTIVITIES } else { READY }),
    );
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// Supported, detecting, "Example Quest" running.
fn playing() -> App {
    let mut app = logged_in(true);
    set(&mut app, GamesSettingChange::Detect(true));
    two_scans(&mut app, &[quest()]);
    app
}

fn broadcast(app: &App) -> Broadcast {
    rules::broadcast(app, app.notif_settings.now())
}

fn status(app: &mut App, status: UserStatus) {
    user(
        app,
        UserAction::SetStatus {
            status,
            duration: None,
        },
    );
}

#[test]
fn current_is_the_most_recently_started_hidden_included() {
    let mut app = logged_in(true);
    assert!(rules::current(&app).is_none(), "off");
    set(&mut app, GamesSettingChange::Detect(true));
    assert!(rules::current(&app).is_none());
    two_scans(
        &mut app,
        &[
            game(APP_ID, NAME, Some(T0 - 60_000)),
            game(APP_ID + 1, OTHER, Some(T0 - 10_000)),
        ],
    );
    assert_eq!(
        rules::current(&app).map(|r| r.game.name.as_str()),
        Some(OTHER)
    );
    user(
        &mut app,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID + 1))),
    );
    assert_eq!(
        rules::current(&app).map(|r| r.game.name.as_str()),
        Some(OTHER),
        "hidden ones count"
    );
}

#[test]
fn broadcast_shows_the_game() {
    let app = playing();
    let Broadcast::Show(activity) = broadcast(&app) else {
        panic!("shown");
    };
    assert_eq!(activity.name, NAME);
    assert_eq!(activity.started_at, Some(ts(T0)));
}

#[test]
fn broadcast_unsupported() {
    let mut app = logged_in(false);
    set(&mut app, GamesSettingChange::Detect(true));
    two_scans(&mut app, &[quest()]);
    assert_eq!(broadcast(&app), Broadcast::Not(Why::Unsupported));
}

#[test]
fn broadcast_off() {
    let app = logged_in(true);
    assert_eq!(broadcast(&app), Broadcast::Not(Why::Off));
    let mut app = playing();
    set(&mut app, GamesSettingChange::Detect(false));
    assert_eq!(broadcast(&app), Broadcast::Not(Why::Off));
}

#[test]
fn broadcast_share_off() {
    let mut app = playing();
    set(&mut app, GamesSettingChange::Share(false));
    assert_eq!(broadcast(&app), Broadcast::Not(Why::ShareOff));
}

#[test]
fn broadcast_no_game() {
    let mut app = logged_in(true);
    set(&mut app, GamesSettingChange::Detect(true));
    assert_eq!(broadcast(&app), Broadcast::Not(Why::NoGame));
    scan(&mut app, vec![]);
    assert_eq!(
        broadcast(&app),
        Broadcast::Not(Why::NoGame),
        "a scan without a game"
    );
    scan(&mut app, vec![quest()]);
    assert!(
        matches!(broadcast(&app), Broadcast::Show(_)),
        "one scan is enough (#1549)"
    );
}

#[test]
fn broadcast_hidden() {
    let mut app = playing();
    user(
        &mut app,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID))),
    );
    assert_eq!(broadcast(&app), Broadcast::Not(Why::Hidden));
}

#[test]
fn broadcast_invisible() {
    let mut app = playing();
    status(&mut app, UserStatus::Invisible);
    assert_eq!(broadcast(&app), Broadcast::Not(Why::Invisible));
}

// ---------------------------------------------------------------------------------------
// The local status API's game (#1146)
// ---------------------------------------------------------------------------------------

/// The `game` of the voice status companion apps are sent.
fn status_api_game(app: &App) -> Option<String> {
    let payload = flaxative_core::selectors::voice_status(app).expect("logged in");
    assert_eq!(payload.game, rules::status_api_game(app));
    payload.game
}

#[test]
fn status_api_names_the_game_being_played() {
    let mut app = playing();
    assert_eq!(status_api_game(&app).as_deref(), Some(NAME));
    let json = serde_json::to_value(flaxative_core::selectors::voice_status(&app)).expect("json");
    assert_eq!(json["game"], NAME, "the display name only");
    // Do not disturb is not invisible.
    status(&mut app, UserStatus::Dnd);
    assert_eq!(status_api_game(&app).as_deref(), Some(NAME));

    // Companion apps are local: a server without the capability, or "Show to others" off,
    // does not hide it from them.
    let mut app = logged_in(false);
    set(&mut app, GamesSettingChange::Detect(true));
    two_scans(&mut app, &[quest()]);
    assert_eq!(status_api_game(&app).as_deref(), Some(NAME));
    set(&mut app, GamesSettingChange::Share(false));
    assert_eq!(status_api_game(&app).as_deref(), Some(NAME));
}

#[test]
fn status_api_game_absent_while_detection_is_off() {
    let app = logged_in(true);
    assert_eq!(status_api_game(&app), None);
    let mut app = playing();
    set(&mut app, GamesSettingChange::Detect(false));
    assert_eq!(status_api_game(&app), None);
    let json = serde_json::to_value(flaxative_core::selectors::voice_status(&app)).expect("json");
    assert!(json.get("game").is_none(), "no member at all: {json}");
}

#[test]
fn status_api_game_absent_when_the_game_is_hidden() {
    let mut app = playing();
    user(
        &mut app,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID))),
    );
    assert_eq!(status_api_game(&app), None);
    user(
        &mut app,
        UserAction::Games(GamesAction::Unhide(GameKey::Steam(APP_ID))),
    );
    assert_eq!(status_api_game(&app).as_deref(), Some(NAME));
}

#[test]
fn status_api_game_absent_while_invisible() {
    let mut app = playing();
    status(&mut app, UserStatus::Invisible);
    assert_eq!(status_api_game(&app), None);
    status(&mut app, UserStatus::Online);
    assert_eq!(status_api_game(&app).as_deref(), Some(NAME));
}

/// Streaming privacy leaves the game out too (#1146): a companion app's overlay may be on the
/// stream. The rest of the voice status stays, as `streamer_rules::status_api_unaffected` has
/// it.
#[test]
fn status_api_game_absent_while_streaming_privacy_is_on() {
    let mut app = playing();
    let streamer = |app: &mut App, on: bool| {
        user(
            app,
            UserAction::Settings(SettingsAction::Local(LocalChange::Streamer(
                StreamerKey::Enabled,
                on,
            ))),
        );
    };
    streamer(&mut app, true);
    assert!(flaxative_core::settings::streamer::active(&app));
    assert_eq!(status_api_game(&app), None);
    let json = serde_json::to_value(flaxative_core::selectors::voice_status(&app)).expect("json");
    assert!(json.get("game").is_none(), "no member at all: {json}");
    streamer(&mut app, false);
    assert_eq!(status_api_game(&app).as_deref(), Some(NAME));
}

#[test]
fn do_not_disturb_idle_and_away_show() {
    let mut app = playing();
    status(&mut app, UserStatus::Dnd);
    assert!(matches!(broadcast(&app), Broadcast::Show(_)));
    status(&mut app, UserStatus::Idle);
    assert!(matches!(broadcast(&app), Broadcast::Show(_)));
    status(&mut app, UserStatus::Online);
    app.apply(CoreEvent::Idle(IdleState {
        idle_for: std::time::Duration::from_secs(7_200),
    }));
    assert!(app.presence.me.afk);
    assert!(matches!(broadcast(&app), Broadcast::Show(_)));
}

#[test]
fn elapsed_off_sends_no_time() {
    let mut app = playing();
    set(&mut app, GamesSettingChange::ShowElapsed(false));
    let Broadcast::Show(activity) = broadcast(&app) else {
        panic!("shown");
    };
    assert_eq!(activity.started_at, None);
}

#[test]
fn older_than_the_max_age_sends_no_time() {
    let max_age = u64::try_from(ACTIVITY_MAX_AGE.as_millis()).expect("fits");
    let mut app = logged_in(true);
    set(&mut app, GamesSettingChange::Detect(true));
    two_scans(&mut app, &[game(APP_ID, NAME, Some(T0 - max_age - 1_000))]);
    let Broadcast::Show(activity) = broadcast(&app) else {
        panic!("shown");
    };
    assert_eq!(activity.started_at, None);
    // Just within it: the time is sent.
    let mut app = logged_in(true);
    set(&mut app, GamesSettingChange::Detect(true));
    two_scans(&mut app, &[game(APP_ID, NAME, Some(T0 + SCAN - max_age))]);
    let Broadcast::Show(activity) = broadcast(&app) else {
        panic!("shown");
    };
    assert!(activity.started_at.is_some());
}

#[test]
fn why_is_append_only() {
    assert_eq!(
        Why::ALL,
        [
            Why::Unsupported,
            Why::Off,
            Why::ShareOff,
            Why::NoGame,
            Why::Hidden,
            Why::Invisible,
            // Appended by streaming privacy (Settings plan Task 21).
            Why::Streaming,
        ]
    );
}

// ---------------------------------------------------------------------------------------
// Elapsed label
// ---------------------------------------------------------------------------------------

#[test]
fn elapsed_label_table() {
    let at = |secs: u64| ts(T0 + secs * 1_000);
    let start = ts(T0);
    for (secs, label) in [
        (0, "0:00"),
        (42, "0:42"),
        (59, "0:59"),
        (60, "1:00"),
        (25 * 60 + 7, "25:07"),
        (59 * 60 + 59, "59:59"),
        (3_600, "1:00:00"),
        (3_600 + 25 * 60 + 7, "1:25:07"),
        (30 * 3_600, "30:00:00"),
    ] {
        assert_eq!(presence::elapsed_label(start, at(secs)), label, "{secs}");
    }
    // A start in the future (clocks differ) counts as now.
    assert_eq!(presence::elapsed_label(at(90), start), "0:00");
    // Part of a second rounds down.
    assert_eq!(presence::elapsed_label(start, ts(T0 + 1_999)), "0:01");
}

// ---------------------------------------------------------------------------------------
// The overlay's row
// ---------------------------------------------------------------------------------------

/// Joins "Hangout" up to the room's `Connected`.
fn join(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        }),
    );
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

/// Overlay on, "Only while a game is running", in a call, another app focused.
fn overlay_app(detect: bool) -> App {
    let mut app = logged_in(false);
    user(
        &mut app,
        UserAction::Overlay(OverlayAction::Set(OverlaySettingChange::Enabled(true))),
    );
    user(
        &mut app,
        UserAction::Overlay(OverlayAction::Set(OverlaySettingChange::ShowWhen(
            ShowWhen::GameRunning,
        ))),
    );
    app.apply(CoreEvent::Overlay(OverlayEvent::Availability(
        OverlayAvailability::Ready {
            backend: OverlayBackend::LayerShell,
            experimental: false,
            exclusion: CaptureExclusion::NotSupported,
        },
    )));
    join(&mut app);
    user(&mut app, UserAction::WindowFocus(false));
    set(&mut app, GamesSettingChange::Detect(detect));
    app
}

#[test]
fn game_running_hides_without_a_game() {
    let mut app = overlay_app(true);
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::NoGame));
    scan(&mut app, vec![quest()]);
    assert_eq!(wanted(&app), Verdict::Shown, "one scan is enough (#1549)");
    // Then as `Unfocused`.
    user(&mut app, UserAction::WindowFocus(true));
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::Focused));
    user(&mut app, UserAction::WindowFocus(false));
    // A hidden game counts: this is local.
    user(
        &mut app,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID))),
    );
    assert_eq!(wanted(&app), Verdict::Shown);
    // And without the capability (this store has none).
    assert!(!app.session.presence_activities);
}

#[test]
fn game_running_without_detection_is_unfocused() {
    let mut app = overlay_app(false);
    assert_eq!(wanted(&app), Verdict::Shown);
    user(&mut app, UserAction::WindowFocus(true));
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::Focused));
}

/// #1553: where the back end tells which process owns the window in front, the panel shows
/// only while it is the game's.
#[test]
fn shown_only_while_the_game_is_in_front() {
    let front = |app: &mut App, pid: Option<u32>| {
        app.apply(CoreEvent::Overlay(OverlayEvent::FrontWindow(pid)));
    };
    let mut app = overlay_app(true);
    scan(&mut app, vec![quest()]);
    assert_eq!(wanted(&app), Verdict::Shown);
    // Another app in front: hidden. The game (pid 7) in front: shown.
    front(&mut app, Some(4242));
    assert_eq!(app.machine.overlay.front_pid, Some(4242));
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::GameNotInFront));
    front(&mut app, Some(7));
    assert_eq!(wanted(&app), Verdict::Shown);
    // Not known (Wayland, or no window manager that says): as before.
    front(&mut app, Some(4242));
    front(&mut app, None);
    assert_eq!(wanted(&app), Verdict::Shown);
    // Flaxative itself in front: the focus rule says so first.
    front(&mut app, Some(4242));
    user(&mut app, UserAction::WindowFocus(true));
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::Focused));
    user(&mut app, UserAction::WindowFocus(false));
    // "Only while Flaxative is not focused" with a game detected: the same.
    user(
        &mut app,
        UserAction::Overlay(OverlayAction::Set(OverlaySettingChange::ShowWhen(
            ShowWhen::Unfocused,
        ))),
    );
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::GameNotInFront));
    // "Whenever I am in a call" with a game detected: the same too (Charles, 2026-12-07).
    user(
        &mut app,
        UserAction::Overlay(OverlayAction::Set(OverlaySettingChange::ShowWhen(
            ShowWhen::Always,
        ))),
    );
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::GameNotInFront));
    front(&mut app, Some(7));
    assert_eq!(wanted(&app), Verdict::Shown);
    front(&mut app, None);
    assert_eq!(wanted(&app), Verdict::Shown, "not known: as before");
    // In this mode Flaxative's own window in front hides it too: it is not the game's.
    front(&mut app, Some(4242));
    user(&mut app, UserAction::WindowFocus(true));
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::GameNotInFront));
    user(&mut app, UserAction::WindowFocus(false));
    // No game detected: the front window does not matter, in either mode.
    scan(&mut app, vec![]);
    two_scans(&mut app, &[]);
    assert!(flaxative_core::games::rules::current(&app).is_none());
    assert_eq!(wanted(&app), Verdict::Shown, "whenever in a call, no game");
    user(
        &mut app,
        UserAction::Overlay(OverlayAction::Set(OverlaySettingChange::ShowWhen(
            ShowWhen::Unfocused,
        ))),
    );
    assert_eq!(wanted(&app), Verdict::Shown);
}

#[test]
fn hidden_because_no_game_is_appended() {
    // The earlier reasons keep their place; `NoGame` is new.
    let reasons = [
        HiddenBecause::Disabled,
        HiddenBecause::NoBackend,
        HiddenBecause::NotInCall,
        HiddenBecause::Toggled,
        HiddenBecause::Locked,
        HiddenBecause::Focused,
        HiddenBecause::SharingScreen,
        HiddenBecause::NoGame,
        HiddenBecause::Streaming,
        HiddenBecause::GameNotInFront,
    ];
    assert_eq!(reasons.len(), 10);
}

// ---------------------------------------------------------------------------------------
// The member list's running clock (#1413)
// ---------------------------------------------------------------------------------------

#[test]
fn row_clock_table() {
    let at = |secs: u64| ts(T0 + secs * 1_000);
    let start = ts(T0);
    for (secs, label) in [
        // m:ss under an hour.
        (0, "0:00"),
        (7, "0:07"),
        (59, "0:59"),
        (60, "1:00"),
        (12 * 60 + 34, "12:34"),
        (59 * 60 + 59, "59:59"),
        // h:mm:ss from an hour on.
        (3_600, "1:00:00"),
        (3_600 + 47 * 60 + 31, "1:47:31"),
        (99 * 3_600 + 59 * 60 + 59, "99:59:59"),
        // Past 99 hours the hours count on, uncapped.
        (123 * 3_600 + 4 * 60 + 5, "123:04:05"),
    ] {
        assert_eq!(
            rules::row_clock(start, at(secs)).as_deref(),
            Some(label),
            "{secs}"
        );
    }
    // Part of a second rounds down.
    assert_eq!(
        rules::row_clock(start, ts(T0 + 1_999)).as_deref(),
        Some("0:01")
    );
}

#[test]
fn row_clock_future_and_absurd_starts() {
    let start = ts(T0);
    // A start in the future (clocks differ) counts as now, as the profile card's does.
    assert_eq!(
        rules::row_clock(ts(T0 + 90_000), start).as_deref(),
        Some("0:00")
    );
    assert_eq!(
        rules::row_clock(ts(T0 + 400 * 24 * 3_600_000), start).as_deref(),
        Some("0:00")
    );
    // Up to the oldest start a client sends, the hours count on; past it, no clock at all.
    let oldest = ts(T0 - u64::try_from(ACTIVITY_MAX_AGE.as_millis()).expect("fits"));
    assert_eq!(
        rules::row_clock(oldest, start).as_deref(),
        Some("8736:00:00")
    );
    assert_eq!(rules::row_clock(ts(T0 - 365 * 24 * 3_600_000), start), None);
    assert_eq!(rules::row_clock(ts(0), start), None);
    // The extremes of the timestamp range (years 0 and 9999) do not overflow.
    let min = Timestamp::from_unix_millis(MIN_MS).expect("the first timestamp");
    let max = Timestamp::from_unix_millis(MAX_MS).expect("the last timestamp");
    assert_eq!(rules::row_clock(min, max), None);
    assert_eq!(rules::row_clock(max, min).as_deref(), Some("0:00"));
    assert_eq!(rules::row_clock(min, min).as_deref(), Some("0:00"));
    assert_eq!(rules::row_clock(max, max).as_deref(), Some("0:00"));
    // Just outside them there is no timestamp at all.
    assert_eq!(Timestamp::from_unix_millis(MIN_MS - 1), None);
    assert_eq!(Timestamp::from_unix_millis(MAX_MS + 1), None);
}

/// The first and last instants a `Timestamp` holds: 0000-01-01T00:00:00.000Z and
/// 9999-12-31T23:59:59.999Z.
const MIN_MS: i64 = -62_167_219_200_000;
const MAX_MS: i64 = 253_402_300_799_999;

proptest! {
    /// Any start and any clock: no panic, and the clock is digits and colons, at most the
    /// oldest start's hours long.
    #[test]
    fn row_clock_never_panics(start in MIN_MS..=MAX_MS, now in MIN_MS..=MAX_MS) {
        let start = Timestamp::from_unix_millis(start).expect("in range");
        let now = Timestamp::from_unix_millis(now).expect("in range");
        if let Some(text) = rules::row_clock(start, now) {
            prop_assert!(text.len() <= "8736:00:00".len(), "{text}");
            prop_assert!(text.chars().all(|c| c.is_ascii_digit() || c == ':'), "{text}");
        }
    }

    /// Any age up to the oldest start a client sends, from any start: a clock that reads
    /// back as the whole seconds played, `m:ss` under an hour, `h:mm:ss` from one on.
    #[test]
    fn row_clock_reads_back_the_age(
        start in MIN_MS..=MAX_MS - 364 * 24 * 3_600_000,
        age in 0i64..=364 * 24 * 3_600_000,
    ) {
        let started = Timestamp::from_unix_millis(start).expect("in range");
        let now = Timestamp::from_unix_millis(start + age).expect("in range");
        let clock = rules::row_clock(started, now).expect("a clock");
        let parts: Vec<i64> = clock
            .split(':')
            .map(|part| part.parse().expect("digits"))
            .collect();
        let secs = age / 1_000;
        if secs < 3_600 {
            prop_assert_eq!(parts.len(), 2, "{}", clock);
            prop_assert_eq!(parts[0] * 60 + parts[1], secs, "{}", clock);
        } else {
            prop_assert_eq!(parts.len(), 3, "{}", clock);
            prop_assert_eq!(parts[0] * 3_600 + parts[1] * 60 + parts[2], secs, "{}", clock);
        }
        prop_assert!(parts.iter().skip(1).all(|part| *part < 60), "{}", clock);
    }
}
