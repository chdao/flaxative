//! The gateway's op 3 budget, counted by the store (#1154): the gateway takes at most
//! [`OP3_BUDGET`] presence updates per connection in any rolling window and drops the rest
//! silently, and the store's own op 3s are what spend it. A frame the budget has no room for
//! is held (not sent, not `last_sent`) and a one-shot sends the frame then wanted when room
//! frees; the last slot is kept for frames that remove or hide something
//! ([`presence::is_removal`]). The count starts again on every new socket (the server's
//! budget is per WebSocket: a RESUME, on its new socket, starts afresh too) and counts the
//! gateway machine's re-send after `RESUMED`.
//!
//! Driven through `App::apply` on a fixed clock with the activity fixtures and the made-up
//! game "Example Quest".

use std::time::Duration;

use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::PersistResult;
use flaxative_core::presence::{self, OP3_BUDGET, OP3_MARGIN};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, CustomStatusDraft, Effect, GatewayState, LocalSettings,
    TimerId, UserAction,
};
use fluxer_proto::gateway::{Opcode, PresenceUpdate};
use fluxer_proto::models::{Activity, CustomStatus};
use fluxer_proto::{GatewayEvent, Timestamp, UserStatus};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/well_known_presence_activities.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/ready_presences_activities.json");

const NAME: &str = "Example Quest";
const APP_ID: u32 = 4_242_420;
/// 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
const SCAN: u64 = 15_000;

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

/// How long the store waits for a slot to free: the window and the margin.
fn span_ms() -> u64 {
    u64::try_from((OP3_BUDGET.window + OP3_MARGIN).as_millis()).expect("small")
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn status(app: &mut App, status: UserStatus) -> Vec<Effect> {
    user(
        app,
        UserAction::SetStatus {
            status,
            duration: None,
        },
    )
}

fn custom(app: &mut App, text: Option<&str>) -> Vec<Effect> {
    user(
        app,
        UserAction::SetCustomStatus(text.map(|text| CustomStatusDraft {
            text: text.to_owned(),
            emoji: None,
            clear_after: None,
        })),
    )
}

fn games(app: &mut App, action: GamesAction) -> Vec<Effect> {
    user(app, UserAction::Games(action))
}

fn quest() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID),
        name: NAME.to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    }
}

fn scan(app: &mut App, games: Vec<SeenGame>) -> Vec<Effect> {
    let at_ms = now_ms(app);
    app.apply(CoreEvent::Games(GamesEvent::Scan { at_ms, games }))
}

fn ready(app: &mut App) -> Vec<Effect> {
    let frame: Value = serde_json::from_str(READY_ACTIVITIES).expect("fixture");
    let event = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("READY");
    app.apply(CoreEvent::Gateway(event))
}

/// Logged in on a server with game activity, the settings loaded by `READY` at [`T0`] (the
/// first op 3, one of the budget), "Detect the games I run" on.
fn logged_in() -> App {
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
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    set_clock(&mut app, T0);
    app.apply(CoreEvent::GatewayState(GatewayState::Identifying));
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s1".to_owned(),
    }));
    let effects = ready(&mut app);
    assert_eq!(op3s(&effects).len(), 1, "the settings' frame");
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    app
}

/// [`logged_in`], then "Example Quest" seen and shown by the scan at `T0 + 15 s` (one scan is
/// enough, #1549): two op 3s in the window.
fn showing() -> App {
    let mut app = logged_in();
    advance(&mut app, SCAN);
    let effects = scan(&mut app, vec![quest()]);
    assert_eq!(op3s(&effects).len(), 1, "the show");
    assert_eq!(
        shown(&app.presence.me.last_sent.clone().expect("sent")),
        Some(NAME)
    );
    app
}

fn op3s(effects: &[Effect]) -> Vec<PresenceUpdate> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(envelope) if envelope.op == Opcode::PresenceUpdate => {
                envelope.d.clone()
            }
            _ => None,
        })
        .map(|d| serde_json::from_value(d).expect("op 3"))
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

fn shown(frame: &PresenceUpdate) -> Option<&str> {
    frame
        .activities
        .as_ref()
        .and_then(|games| games.first())
        .map(|game| game.name.as_str())
}

fn last_sent(app: &App) -> PresenceUpdate {
    app.presence.me.last_sent.clone().expect("a frame was sent")
}

/// Every op 3 a run sends, with the store's time, and the timers it asked for: fires each
/// timer at its time, in order, until none is left before `until_ms`.
#[derive(Default)]
struct Run {
    sent: Vec<(u64, PresenceUpdate)>,
    timers: Vec<(u64, TimerId)>,
}

impl Run {
    fn take(&mut self, app: &App, effects: &[Effect]) {
        let now = now_ms(app);
        self.sent
            .extend(op3s(effects).into_iter().map(|frame| (now, frame)));
        for (id, after) in schedules(effects) {
            let after = u64::try_from(after.as_millis()).expect("small");
            self.timers.push((now + after, id));
        }
    }

    fn apply(&mut self, app: &mut App, event: CoreEvent) {
        let effects = app.apply(event);
        self.take(app, &effects);
    }

    /// Fires the timers due up to `until_ms`, in order, and leaves the clock there.
    fn run_until(&mut self, app: &mut App, until_ms: u64) {
        loop {
            self.timers.sort_by_key(|(at, _)| *at);
            let Some(&(at, id)) = self.timers.first() else {
                break;
            };
            if at > until_ms {
                break;
            }
            self.timers.remove(0);
            set_clock(app, at.max(now_ms(app)));
            self.apply(app, CoreEvent::Timer(id));
        }
        set_clock(app, until_ms.max(now_ms(app)));
    }

    /// The most op 3s any window of the gateway's length saw (the server's rule: those less
    /// than the window before the newest).
    fn most_in_a_window(&self, earlier: &[u64]) -> usize {
        let window = u64::try_from(OP3_BUDGET.window.as_millis()).expect("small");
        let mut times: Vec<u64> = earlier.to_vec();
        times.extend(self.sent.iter().map(|(at, _)| *at));
        times.sort_unstable();
        times
            .iter()
            .map(|newest| {
                times
                    .iter()
                    .filter(|at| *at <= newest && newest - *at < window)
                    .count()
            })
            .max()
            .unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------------------
// The rule
// ---------------------------------------------------------------------------------------

#[test]
fn the_budget_is_the_servers_rule() {
    // `gateway_handler_rate_limit.erl`: `PRESENCE_RATE_LIMIT_MAX_EVENTS` 5 in
    // `PRESENCE_RATE_LIMIT_WINDOW_MS` 20000.
    assert_eq!(OP3_BUDGET.frames, 5);
    assert_eq!(OP3_BUDGET.window, Duration::from_secs(20));
    assert!(OP3_MARGIN < OP3_BUDGET.window);
}

fn frame(status: UserStatus) -> PresenceUpdate {
    PresenceUpdate {
        status,
        afk: false,
        mobile: false,
        custom_status: None,
        activities: Some(Vec::new()),
    }
}

fn playing(mut frame: PresenceUpdate, name: &str, app_id: Option<u32>) -> PresenceUpdate {
    let mut game = Activity::playing(name, None).expect("a name");
    if let Some(id) = app_id {
        game = game.with_steam_app_id(std::num::NonZeroU32::new(id).expect("non-zero"));
    }
    frame.activities = Some(vec![game]);
    frame
}

fn with_custom(mut frame: PresenceUpdate, text: &str) -> PresenceUpdate {
    frame.custom_status = Some(CustomStatus {
        text: Some(text.to_owned()),
        expires_at: None,
        emoji_id: None,
        emoji_name: None,
        emoji_animated: false,
    });
    frame
}

/// What takes the reserved slot: a frame that takes away something the server publishes
/// now (the game last sent, the game's app id, the custom status, being seen at all),
/// whatever else it changes; never one that only shows or changes, nor one without the
/// `activities` key (the server keeps what it has then).
#[test]
fn what_counts_as_a_removal() {
    let online = frame(UserStatus::Online);
    let quest = playing(online.clone(), NAME, None);
    let quest_id = playing(online.clone(), NAME, Some(APP_ID));
    let raiding = with_custom(online.clone(), "raiding");
    let removals = [
        // Clearing the activities ("Don't show", detection off, the game gone).
        (quest.clone(), online.clone()),
        // The game gone while the status changes too.
        (quest.clone(), frame(UserStatus::Dnd)),
        // The app id removed from the same game.
        (quest_id.clone(), quest.clone()),
        // Going invisible.
        (online.clone(), frame(UserStatus::Invisible)),
        (frame(UserStatus::Dnd), frame(UserStatus::Invisible)),
        // Clearing the custom status.
        (raiding.clone(), online.clone()),
        // One game for another (the one shown is hidden while another runs): the game last
        // sent is no longer shown.
        (
            quest_id.clone(),
            playing(online.clone(), "Second Example", None),
        ),
        (
            quest.clone(),
            playing(online.clone(), "Second Example", None),
        ),
    ];
    for (last, next) in &removals {
        assert!(
            presence::is_removal(Some(last), next),
            "{last:?} -> {next:?}"
        );
    }
    let changes = [
        // Showing a game, or its id.
        (online.clone(), quest.clone()),
        (quest.clone(), quest_id.clone()),
        // A frame without the key: the server keeps the activities it has.
        (
            quest.clone(),
            PresenceUpdate {
                activities: None,
                ..online.clone()
            },
        ),
        // Status changes other than invisible, idle, afk.
        (online.clone(), frame(UserStatus::Dnd)),
        (online.clone(), frame(UserStatus::Idle)),
        (
            online.clone(),
            PresenceUpdate {
                afk: true,
                ..online.clone()
            },
        ),
        (frame(UserStatus::Invisible), online.clone()),
        // Setting or changing the custom status.
        (online.clone(), raiding.clone()),
        (raiding.clone(), with_custom(online.clone(), "afk")),
    ];
    for (last, next) in &changes {
        assert!(
            !presence::is_removal(Some(last), next),
            "{last:?} -> {next:?}"
        );
    }
    // The first frame of a login removes nothing.
    assert!(!presence::is_removal(None, &online));
}

// ---------------------------------------------------------------------------------------
// Holding and sending
// ---------------------------------------------------------------------------------------

/// The CI 541 shape in the store: four op 3s in the window, a custom status cleared takes the
/// fifth, and "Don't show" is then the sixth: held (not sent, not `last_sent`) until the
/// oldest frame leaves the window, then sent exactly once.
#[test]
fn sixth_frame_clear_is_held_until_the_window_frees() {
    let mut app = showing();
    let mut run = Run::default();
    // T0: the settings' frame; T0 + 15 s: the show.
    let earlier = [T0, T0 + SCAN];
    advance(&mut app, 200);
    let effects = custom(&mut app, Some("raiding"));
    run.take(&app, &effects);
    let effects = status(&mut app, UserStatus::Dnd);
    run.take(&app, &effects);
    assert_eq!(run.sent.len(), 2, "four frames in the window");
    advance(&mut app, 200);
    let effects = custom(&mut app, None);
    run.take(&app, &effects);
    assert_eq!(
        run.sent.len(),
        3,
        "the custom status cleared, in the fifth slot"
    );
    assert!(last_sent(&app).custom_status.is_none());

    advance(&mut app, 200);
    let effects = games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID)));
    run.take(&app, &effects);
    assert_eq!(run.sent.len(), 3, "the clear is the sixth: held");
    assert_eq!(
        shown(&last_sent(&app)),
        Some(NAME),
        "a held frame is not recorded as sent"
    );
    assert!(presence::own_frame(&app).activities == Some(Vec::new()));
    let timers = schedules(&effects);
    assert_eq!(timers.len(), 1, "one timer for the budget: {timers:?}");
    let due = T0 + span_ms();
    assert_eq!(
        now_ms(&app) + u64::try_from(timers[0].1.as_millis()).expect("small"),
        due,
        "when the settings' frame leaves the window"
    );

    // Nothing before the slot frees, even with events coming.
    advance(&mut app, 1_000);
    let effects = scan(&mut app, vec![quest()]);
    run.take(&app, &effects);
    assert_eq!(run.sent.len(), 3);
    assert_eq!(shown(&last_sent(&app)), Some(NAME));

    run.run_until(&mut app, due + 60_000);
    assert_eq!(run.sent.len(), 4, "the clear, once: {:?}", run.sent);
    let (at, clear) = &run.sent[3];
    assert_eq!(*at, due);
    assert_eq!(clear.activities, Some(Vec::new()));
    assert_eq!(clear.status, UserStatus::Dnd);
    assert_eq!(last_sent(&app), *clear, "recorded only once sent");
    assert!(run.most_in_a_window(&earlier) <= OP3_BUDGET.frames);
}

/// Ten status flips 100 ms apart, ending on another status than the first: never more than
/// five op 3s in any 20 s, and the last status always reaches the server.
#[test]
fn burst_of_status_flips_sends_at_most_five_and_the_last_state() {
    let mut app = logged_in();
    let mut run = Run::default();
    let flips = [
        UserStatus::Dnd,
        UserStatus::Online,
        UserStatus::Idle,
        UserStatus::Dnd,
        UserStatus::Online,
        UserStatus::Idle,
        UserStatus::Online,
        UserStatus::Dnd,
        UserStatus::Idle,
        UserStatus::Dnd,
    ];
    for flip in flips.clone() {
        advance(&mut app, 100);
        let effects = status(&mut app, flip);
        run.take(&app, &effects);
    }
    assert!(
        run.sent.len() < flips.len(),
        "the burst was not cut: {}",
        run.sent.len()
    );
    run.run_until(&mut app, T0 + 120_000);
    assert!(
        run.most_in_a_window(&[T0]) <= OP3_BUDGET.frames,
        "{:?}",
        run.sent.iter().map(|(at, _)| at - T0).collect::<Vec<_>>()
    );
    let (_, last) = run.sent.last().expect("frames");
    assert_eq!(last.status, UserStatus::Dnd, "the last state is delivered");
    assert_eq!(last_sent(&app).status, UserStatus::Dnd);
    assert_eq!(presence::own_frame(&app), last_sent(&app));
    // And nothing more once it is.
    let before = run.sent.len();
    run.run_until(&mut app, T0 + 600_000);
    assert_eq!(run.sent.len(), before);
}

/// With four op 3s in the window a clear goes at once (the slot kept for removals), while a
/// show waits for a slot of its own.
#[test]
fn clear_with_four_used_goes_at_once_while_a_show_does_not() {
    // The clear: settings' frame, show, dnd, online.
    let mut app = showing();
    advance(&mut app, 100);
    status(&mut app, UserStatus::Dnd);
    status(&mut app, UserStatus::Online);
    advance(&mut app, 100);
    let effects = games(&mut app, GamesAction::Hide(GameKey::Steam(APP_ID)));
    let sent = op3s(&effects);
    assert_eq!(sent.len(), 1, "the clear at once");
    assert_eq!(sent[0].activities, Some(Vec::new()));

    // The show: settings' frame and three status changes, then the game appears.
    let mut app = logged_in();
    let mut run = Run::default();
    for flip in [UserStatus::Dnd, UserStatus::Idle, UserStatus::Online] {
        advance(&mut app, 1_000);
        let effects = status(&mut app, flip);
        run.take(&app, &effects);
    }
    assert_eq!(run.sent.len(), 3);
    set_clock(&mut app, T0 + SCAN);
    let effects = scan(&mut app, vec![quest()]);
    run.take(&app, &effects);
    assert_eq!(run.sent.len(), 3, "the show is held: no slot of its own");
    assert_eq!(shown(&last_sent(&app)), None);
    run.run_until(&mut app, T0 + 60_000);
    assert_eq!(run.sent.len(), 4, "{:?}", run.sent);
    let (at, show) = &run.sent[3];
    assert_eq!(*at, T0 + span_ms(), "once the settings' frame leaves");
    assert_eq!(shown(show), Some(NAME));
}

/// Going invisible is a removal too: it takes the reserved slot.
#[test]
fn going_invisible_takes_the_reserved_slot() {
    let mut app = logged_in();
    for flip in [UserStatus::Dnd, UserStatus::Idle, UserStatus::Online] {
        advance(&mut app, 100);
        assert_eq!(op3s(&status(&mut app, flip)).len(), 1);
    }
    advance(&mut app, 100);
    assert!(
        op3s(&status(&mut app, UserStatus::Dnd)).is_empty(),
        "a fifth status change waits"
    );
    let sent = op3s(&status(&mut app, UserStatus::Invisible));
    assert_eq!(sent.len(), 1, "invisible goes at once");
    assert_eq!(sent[0].status, UserStatus::Invisible);
    // Nothing at all fits now, a removal neither.
    let effects = status(&mut app, UserStatus::Online);
    assert!(op3s(&effects).is_empty());
}

/// A held show never goes out once it is no longer wanted, and the frame sent when the slot
/// frees is the one wanted then (only the latest state, never a queue).
#[test]
fn held_frames_coalesce_to_the_latest() {
    let mut app = logged_in();
    let mut run = Run::default();
    for flip in [UserStatus::Dnd, UserStatus::Idle, UserStatus::Online] {
        advance(&mut app, 100);
        let effects = status(&mut app, flip);
        run.take(&app, &effects);
    }
    for (i, text) in ["one", "two", "three"].iter().enumerate() {
        advance(&mut app, 100);
        let effects = custom(&mut app, Some(text));
        run.take(&app, &effects);
        assert_eq!(run.sent.len(), 3, "held: {i}");
    }
    run.run_until(&mut app, T0 + 120_000);
    assert_eq!(run.sent.len(), 4, "{:?}", run.sent);
    assert_eq!(
        run.sent[3]
            .1
            .custom_status
            .as_ref()
            .and_then(|custom| custom.text.as_deref()),
        Some("three")
    );
    // A change held and then undone sends nothing at all.
    let mut app = logged_in();
    for flip in [UserStatus::Dnd, UserStatus::Idle, UserStatus::Online] {
        advance(&mut app, 100);
        status(&mut app, flip);
    }
    let mut run = Run::default();
    advance(&mut app, 100);
    let effects = status(&mut app, UserStatus::Dnd);
    run.take(&app, &effects);
    let effects = status(&mut app, UserStatus::Online);
    run.take(&app, &effects);
    run.run_until(&mut app, T0 + 120_000);
    assert!(run.sent.is_empty(), "{:?}", run.sent);
}

// ---------------------------------------------------------------------------------------
// Connections
// ---------------------------------------------------------------------------------------

/// Spends the budget's shows: three status flips after the settings' frame.
fn spend_four(app: &mut App) {
    for flip in [UserStatus::Dnd, UserStatus::Idle, UserStatus::Online] {
        advance(app, 100);
        assert_eq!(op3s(&status(app, flip)).len(), 1);
    }
}

/// #1517: the budget counts on the monotonic clock. A forward step of the system clock
/// (NTP, a manual change, a resume that jumps) frees no slot: the frame waits until the
/// monotonic count says the window has passed.
#[test]
fn a_forward_step_of_the_system_clock_frees_no_slot() {
    let mut app = logged_in();
    spend_four(&mut app);
    let now = now_ms(&app);
    let step = |wall: u64, monotonic: u64| Clock::Stepped {
        wall: ts(wall),
        monotonic: Duration::from_millis(monotonic),
    };
    // A minute ahead on the wall, 100 ms later on the monotonic count.
    app.notif_settings.set_clock(step(now + 60_000, now + 100));
    let effects = status(&mut app, UserStatus::Dnd);
    assert!(op3s(&effects).is_empty(), "held: {effects:?}");
    assert_eq!(presence::op3_room(&app), 0);
    let timers = schedules(&effects);
    assert_eq!(timers.len(), 1, "{timers:?}");
    let due = T0 + span_ms();
    assert_eq!(timers[0].1, Duration::from_millis(due - (now + 100)));
    // The slot frees when the monotonic count reaches the settings' frame's end.
    app.notif_settings
        .set_clock(step(due + 60_000 - (now + 100) + now, due));
    let effects = app.apply(CoreEvent::Timer(timers[0].0));
    let sent = op3s(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].status, UserStatus::Dnd);
}

/// A new connection (IDENTIFY) starts a new budget, and a frame held when the socket drops
/// goes out at once to the gateway machine, which carries it in the next IDENTIFY.
#[test]
fn reconnect_resets_the_budget() {
    let mut app = logged_in();
    spend_four(&mut app);
    advance(&mut app, 100);
    assert!(op3s(&status(&mut app, UserStatus::Dnd)).is_empty(), "held");
    let effects = app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    let sent = op3s(&effects);
    assert_eq!(sent.len(), 1, "handed over at the drop: {effects:?}");
    assert_eq!(sent[0].status, UserStatus::Dnd);
    assert_eq!(last_sent(&app).status, UserStatus::Dnd);
    for state in [GatewayState::Connecting, GatewayState::Identifying] {
        assert!(op3s(&app.apply(CoreEvent::GatewayState(state))).is_empty());
    }
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s2".to_owned(),
    }));
    // READY is followed by one op 3 of the frame wanted now, which counts (IDENTIFY's
    // presence is not an op 3); three changes more fit the new connection's budget at once.
    let sent = op3s(&ready(&mut app));
    assert_eq!(sent.len(), 1, "one frame after READY");
    assert_eq!(sent[0].status, UserStatus::Dnd);
    for flip in [UserStatus::Idle, UserStatus::Online, UserStatus::Dnd] {
        advance(&mut app, 100);
        assert_eq!(op3s(&status(&mut app, flip.clone())).len(), 1, "{flip:?}");
    }
    advance(&mut app, 100);
    assert!(op3s(&status(&mut app, UserStatus::Online)).is_empty());
}

/// A RESUME comes on a new socket, whose budget the server starts afresh
/// (`gateway_handler:new_state/0` on every WebSocket); the gateway machine's re-send of the
/// presence after `RESUMED` is that socket's first op 3.
#[test]
fn resume_starts_a_budget_with_the_resent_frame() {
    let mut app = logged_in();
    spend_four(&mut app);
    for event in [
        CoreEvent::GatewayState(GatewayState::Reconnecting),
        CoreEvent::GatewayState(GatewayState::Connecting),
        CoreEvent::GatewayState(GatewayState::Resuming),
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: "s1".to_owned(),
        }),
        CoreEvent::Gateway(GatewayEvent::Resumed),
    ] {
        assert!(op3s(&app.apply(event)).is_empty());
    }
    // The re-send and three changes: four; the fifth change waits, a removal does not.
    for flip in [UserStatus::Dnd, UserStatus::Idle, UserStatus::Online] {
        advance(&mut app, 100);
        assert_eq!(op3s(&status(&mut app, flip.clone())).len(), 1, "{flip:?}");
    }
    advance(&mut app, 100);
    assert!(
        op3s(&status(&mut app, UserStatus::Dnd)).is_empty(),
        "the re-send counted"
    );
    assert_eq!(op3s(&status(&mut app, UserStatus::Invisible)).len(), 1);
}

/// While the connection is not up nothing is held: the gateway machine keeps the frame for
/// IDENTIFY or RESUMED, and the server counts none of them.
#[test]
fn nothing_is_held_while_disconnected() {
    let mut app = logged_in();
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    for flip in [
        UserStatus::Dnd,
        UserStatus::Idle,
        UserStatus::Online,
        UserStatus::Dnd,
        UserStatus::Idle,
        UserStatus::Online,
        UserStatus::Dnd,
    ] {
        advance(&mut app, 100);
        assert_eq!(op3s(&status(&mut app, flip.clone())).len(), 1, "{flip:?}");
    }
}

// ---------------------------------------------------------------------------------------
// Between IDENTIFY and READY (#1154 review)
// ---------------------------------------------------------------------------------------

/// The socket dropped and a new one identified: the gateway machine sent IDENTIFY with the
/// last frame and drops whatever it is handed until READY.
fn identifying(app: &mut App) {
    for state in [
        GatewayState::Reconnecting,
        GatewayState::Connecting,
        GatewayState::Identifying,
    ] {
        app.apply(CoreEvent::GatewayState(state));
    }
}

/// READY on the new connection; returns its op 3s.
fn ready_again(app: &mut App) -> Vec<PresenceUpdate> {
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s2".to_owned(),
    }));
    op3s(&ready(app))
}

/// What a case does, and what the frame after it must say.
type Case = (
    &'static str,
    fn(&mut App) -> Vec<Effect>,
    fn(&PresenceUpdate) -> bool,
);

/// A removal handed over between IDENTIFY and READY never reached the server (the machine
/// drops it, IDENTIFY carried the frame before it): READY is followed by exactly one op 3,
/// the frame wanted now, and nothing more.
#[test]
fn a_removal_between_identify_and_ready_is_sent_after_ready() {
    let cases: [Case; 4] = [
        (
            "Don't show",
            |app| games(app, GamesAction::Hide(GameKey::Steam(APP_ID))),
            |frame| frame.activities == Some(Vec::new()),
        ),
        (
            "invisible",
            |app| status(app, UserStatus::Invisible),
            |frame| frame.status == UserStatus::Invisible && frame.activities == Some(Vec::new()),
        ),
        (
            "the game ended",
            |app| {
                let mut effects = Vec::new();
                for _ in 0..2 {
                    advance(app, SCAN);
                    effects.extend(scan(app, Vec::new()));
                }
                effects
            },
            |frame| frame.activities == Some(Vec::new()),
        ),
        (
            "custom status cleared",
            |app| custom(app, None),
            |frame| frame.custom_status.is_none() && shown(frame) == Some(NAME),
        ),
    ];
    for (what, act, cleared) in cases {
        let mut app = showing();
        advance(&mut app, 60_000);
        custom(&mut app, Some("raiding"));
        assert!(last_sent(&app).custom_status.is_some());
        advance(&mut app, 60_000);
        identifying(&mut app);
        advance(&mut app, 300);
        let handed = op3s(&act(&mut app));
        assert_eq!(
            handed.len(),
            1,
            "{what}: handed to the machine, which drops it"
        );
        assert!(cleared(&handed[0]), "{what}: {:?}", handed[0]);
        advance(&mut app, 2_000);
        let sent = ready_again(&mut app);
        assert_eq!(sent.len(), 1, "{what}: one op 3 after READY: {sent:?}");
        assert!(cleared(&sent[0]), "{what}: {:?}", sent[0]);
        assert_eq!(sent[0], presence::own_frame(&app), "{what}");
        assert_eq!(last_sent(&app), sent[0], "{what}");
        // No storm: nothing more while nothing changes.
        let mut run = Run::default();
        let now = now_ms(&app);
        run.run_until(&mut app, now + 120_000);
        let effects = app.apply(CoreEvent::Idle(flaxative_core::IdleState {
            idle_for: Duration::ZERO,
        }));
        run.take(&app, &effects);
        assert!(run.sent.is_empty(), "{what}: {:?}", run.sent);
    }
}

/// A frame handed over while the session is not up reaches no server and does not count:
/// after READY's one op 3, three changes fit at once.
#[test]
fn frames_before_ready_do_not_count() {
    let mut app = logged_in();
    identifying(&mut app);
    for flip in [
        UserStatus::Dnd,
        UserStatus::Idle,
        UserStatus::Online,
        UserStatus::Dnd,
    ] {
        advance(&mut app, 100);
        assert_eq!(op3s(&status(&mut app, flip.clone())).len(), 1, "{flip:?}");
    }
    assert_eq!(ready_again(&mut app).len(), 1);
    for flip in [UserStatus::Idle, UserStatus::Online, UserStatus::Dnd] {
        advance(&mut app, 100);
        assert_eq!(op3s(&status(&mut app, flip.clone())).len(), 1, "{flip:?}");
    }
    advance(&mut app, 100);
    assert!(op3s(&status(&mut app, UserStatus::Idle)).is_empty());
}

fn second() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID + 1),
        name: "Second Example".to_owned(),
        source: Source::Steam,
        pids: vec![8],
        started_ms: None,
    }
}

/// The game shown ends while another runs: the other takes its place in one frame. The game
/// last sent is no longer shown, so it is a removal and takes the kept slot. (Hiding the game
/// shown does not put another in its place: `rules::broadcast` shows the newest game or none.)
#[test]
fn the_shown_game_replaced_by_another_goes_at_once() {
    let mut app = logged_in();
    advance(&mut app, SCAN);
    let effects = scan(&mut app, vec![quest(), second()]);
    let shows = op3s(&effects);
    assert_eq!(shows.len(), 1, "one game shown");
    let shown_name = shown(&shows[0]).expect("a game").to_owned();
    let other = if shown_name == NAME {
        second()
    } else {
        quest()
    };
    // Past the pace, with four op 3s in the window: the show and three changes.
    set_clock(&mut app, T0 + 2 * SCAN + 1_000);
    spend_four_after_show(&mut app);
    let mut sent = Vec::new();
    for _ in 0..2 {
        advance(&mut app, 100);
        sent.extend(op3s(&scan(&mut app, vec![other.clone()])));
    }
    assert_eq!(sent.len(), 1, "the swap at once: {sent:?}");
    assert_eq!(shown(&sent[0]), Some(other.name.as_str()));
}

/// Three status changes: with the show, four op 3s in the window.
fn spend_four_after_show(app: &mut App) {
    for flip in [UserStatus::Dnd, UserStatus::Idle, UserStatus::Online] {
        advance(app, 100);
        assert_eq!(op3s(&status(app, flip.clone())).len(), 1, "{flip:?}");
    }
}

// ---------------------------------------------------------------------------------------
// Against a model of the server (#1154 review)
// ---------------------------------------------------------------------------------------

/// The gateway's rule as `gateway_handler_rate_limit.erl` applies it, on the server's clock:
/// an op 3 is taken while fewer than five were taken less than 20 s before it.
#[derive(Default)]
struct ServerModel {
    taken: Vec<u64>,
    last: Option<PresenceUpdate>,
    dropped: usize,
}

impl ServerModel {
    fn receive(&mut self, at: u64, frame: PresenceUpdate) {
        let window = u64::try_from(OP3_BUDGET.window.as_millis()).expect("small");
        let recent = self
            .taken
            .iter()
            .filter(|taken| at.saturating_sub(**taken) < window)
            .count();
        if recent >= OP3_BUDGET.frames {
            self.dropped += 1;
        } else {
            self.taken.push(at);
            self.last = Some(frame);
        }
    }
}

#[derive(Clone, Debug)]
enum ModelStep {
    Wait(u16),
    Status(u8),
    Custom(bool),
    Hide(bool),
    Scan(u8),
    Idle(bool),
}

fn model_step() -> impl Strategy<Value = ModelStep> {
    prop_oneof![
        (0u16..12_000).prop_map(ModelStep::Wait),
        (0u8..4).prop_map(ModelStep::Status),
        any::<bool>().prop_map(ModelStep::Custom),
        any::<bool>().prop_map(ModelStep::Hide),
        (0u8..3).prop_map(ModelStep::Scan),
        any::<bool>().prop_map(ModelStep::Idle),
    ]
}

/// Runs the timers due by now, in order, each at its time; feeds every op 3 to `server` with
/// its delay.
struct Wire<'a> {
    run: Run,
    server: ServerModel,
    delays: &'a [u16],
    fed: usize,
    /// When the last frame reached the server: the wire keeps the order.
    last_at: u64,
}

impl Wire<'_> {
    fn feed(&mut self) {
        while self.fed < self.run.sent.len() {
            let (sent_at, frame) = self.run.sent[self.fed].clone();
            let delay = u64::from(self.delays[self.fed % self.delays.len()]);
            let at = (sent_at + delay).max(self.last_at);
            self.last_at = at;
            self.server.receive(at, frame);
            self.fed += 1;
        }
    }

    fn act(&mut self, app: &mut App, event: CoreEvent) {
        self.run.apply(app, event);
        self.feed();
    }

    fn until(&mut self, app: &mut App, ms: u64) {
        self.run.run_until(app, ms);
        self.feed();
    }
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Random steps on one connection, timers fired at their times, each op 3 reaching a model
    /// of the server after a delay of up to the margin (the order kept): the server drops
    /// none; while a frame is held the budget has no room; and once everything has drained the
    /// server's last frame is the frame the store wants.
    #[test]
    fn the_server_never_drops_a_frame(
        steps in proptest::collection::vec(model_step(), 1..60),
        delays in proptest::collection::vec(
            0u16..=u16::try_from(OP3_MARGIN.as_millis()).expect("small"),
            1..16,
        ),
    ) {
        let mut app = logged_in();
        let mut wire = Wire {
            run: Run::default(),
            server: ServerModel::default(),
            delays: &delays,
            fed: 0,
            last_at: 0,
        };
        // The settings' frame of `logged_in`, at T0.
        wire.server.receive(T0, last_sent(&app));
        for step in &steps {
            let event = match step {
                ModelStep::Wait(ms) => {
                    let until = now_ms(&app) + u64::from(*ms);
                    wire.until(&mut app, until);
                    None
                }
                ModelStep::Status(which) => Some(CoreEvent::User(UserAction::SetStatus {
                    status: [
                        UserStatus::Online,
                        UserStatus::Idle,
                        UserStatus::Dnd,
                        UserStatus::Invisible,
                    ][usize::from(*which)]
                    .clone(),
                    duration: None,
                })),
                ModelStep::Custom(on) => Some(CoreEvent::User(UserAction::SetCustomStatus(
                    on.then(|| CustomStatusDraft {
                        text: "heads down".to_owned(),
                        emoji: None,
                        clear_after: None,
                    }),
                ))),
                ModelStep::Hide(on) => Some(CoreEvent::User(UserAction::Games(if *on {
                    GamesAction::Hide(GameKey::Steam(APP_ID))
                } else {
                    GamesAction::Unhide(GameKey::Steam(APP_ID))
                }))),
                ModelStep::Scan(which) => {
                    let games = match which {
                        0 => Vec::new(),
                        1 => vec![quest()],
                        _ => vec![quest(), second()],
                    };
                    Some(CoreEvent::Games(GamesEvent::Scan {
                        at_ms: now_ms(&app),
                        games,
                    }))
                }
                ModelStep::Idle(away) => Some(CoreEvent::Idle(flaxative_core::IdleState {
                    idle_for: if *away {
                        Duration::from_secs(900)
                    } else {
                        Duration::ZERO
                    },
                })),
            };
            if let Some(event) = event {
                wire.act(&mut app, event);
            }
            if presence::op3_held(&app) {
                prop_assert_eq!(presence::op3_room(&app), 0);
            }
            prop_assert_eq!(wire.server.dropped, 0, "{:?}", wire.run.sent);
        }
        let end = now_ms(&app) + 120_000;
        wire.until(&mut app, end);
        prop_assert_eq!(wire.server.dropped, 0);
        prop_assert!(!presence::op3_held(&app));
        prop_assert_eq!(wire.server.last.clone(), Some(presence::own_frame(&app)));
    }
}
