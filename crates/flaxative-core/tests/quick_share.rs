//! Quick share (Game activity plan, Task 14; spec §10): when "Stream <game>" is offered
//! (`rules::quick_share`), what `UserAction::QuickShareGame` starts (the one matching window,
//! else the picker; the system's dialog without an in-app picker), the share's profile (the
//! gaming preset and the game's sound, for that share only), the fallback when the game's
//! sound cannot be captured, and the tray row and the shortcut. Made-up games only ("Example
//! Quest", app id 4242420, made-up process ids); no real process is looked at.

use flaxative_core::games::rules::{self, QuickShare};
use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, QuickShareProfile, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::PersistResult;
use flaxative_core::shell::tray::tray_model;
use flaxative_core::shell::{
    ShellAction, ShellEvent, ShortcutAction, ShortcutEvent, TrayAction, TrayAvailability, TrayItem,
};
use flaxative_core::voice::stream::audio_sources::game_rule;
use flaxative_core::voice::stream::{GoLive, ShareProfile, share_profile};
use flaxative_core::voice::{
    AppMatch, AudioMode, CaptureCapabilities, CaptureCommand, CaptureEvent, CaptureSourceInfo,
    CaptureSources, Degradation, RefusalModal, SourceChoice, SourceKind, StreamingMode,
    VoiceCommand, VoiceConnection, VoiceEvent, VoiceSettingChange, WindowHints, voice_refusal,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, UserAction};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

const NAME: &str = "Example Quest";
const APP_ID: u32 = 4_242_420;
const EXE: &str = "examplequest.exe";
/// The game's made-up processes.
const GAME_PIDS: [u32; 2] = [4_101, 4_102];
/// 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
const SCAN: u64 = 15_000;

// Ids of `fixtures/gateway/ready.json`: Charlie owns "Forked", so he may stream there.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const MINE: &str = "amber-kestrel";

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(i64::try_from(ms).expect("in range")).expect("timestamp")
}

fn steam_game() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID),
        name: NAME.to_owned(),
        source: Source::Steam,
        pids: GAME_PIDS.to_vec(),
        started_ms: None,
    }
}

fn added_game() -> SeenGame {
    SeenGame {
        key: GameKey::Exe(EXE.to_owned()),
        name: NAME.to_owned(),
        source: Source::Added,
        pids: GAME_PIDS.to_vec(),
        started_ms: None,
    }
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn set(app: &mut App, change: GamesSettingChange) {
    user(app, UserAction::Games(GamesAction::Set(change)));
}

fn capture(app: &mut App, event: CaptureEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Capture(event))
}

fn now_ms(app: &App) -> u64 {
    u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970")
}

fn two_scans(app: &mut App, game: &SeenGame) {
    for _ in 0..2 {
        let at_ms = now_ms(app);
        app.apply(CoreEvent::Games(GamesEvent::Scan {
            at_ms,
            games: vec![game.clone()],
        }));
        app.notif_settings.set_clock(Clock::Fixed(ts(at_ms + SCAN)));
    }
}

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event));
}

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
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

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

/// Detecting, `game` running, not in voice.
fn playing_with(game: &SeenGame) -> App {
    let mut app = logged_in();
    set(&mut app, GamesSettingChange::Detect(true));
    two_scans(&mut app, game);
    assert!(rules::current(&app).is_some());
    app
}

/// Detecting, "Example Quest" (a Steam game) running, in "Hangout".
fn in_voice_playing() -> App {
    let mut app = playing_with(&steam_game());
    join(&mut app);
    app
}

fn window(id: &str, pid: Option<u32>) -> CaptureSourceInfo {
    CaptureSourceInfo {
        id: id.to_owned(),
        kind: SourceKind::Window,
        title: "A window".to_owned(),
        app_name: None,
        pid,
        hints: Default::default(),
    }
}

fn screen() -> CaptureSourceInfo {
    CaptureSourceInfo {
        id: "screen-1".to_owned(),
        kind: SourceKind::Screen,
        title: "Screen 1".to_owned(),
        app_name: None,
        pid: None,
        hints: Default::default(),
    }
}

fn listed(sources: Vec<CaptureSourceInfo>, in_app_picker: bool) -> CaptureSources {
    CaptureSources {
        sources,
        capabilities: CaptureCapabilities {
            in_app_picker,
            window_audio: true,
        },
    }
}

fn captures(effects: &[Effect]) -> Vec<CaptureCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Capture(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn starts(effects: &[Effect]) -> Vec<(SourceChoice, Option<flaxative_core::voice::AudioRule>)> {
    captures(effects)
        .into_iter()
        .filter_map(|command| match command {
            CaptureCommand::Start { source, audio, .. } => Some((source, audio)),
            _ => None,
        })
        .collect()
}

fn published_params(effects: &[Effect]) -> flaxative_core::voice::EncodeParams {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Voice(VoiceCommand::PublishScreenShare { params, .. }) => Some(params.clone()),
            _ => None,
        })
        .expect("the share is published")
}

/// Quick share with one window of the game: it starts on that window.
fn quick_share_started(app: &mut App) -> Vec<Effect> {
    let effects = user(app, UserAction::QuickShareGame);
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: false }]
    );
    capture(
        app,
        CaptureEvent::Sources(listed(
            vec![screen(), window("game", Some(GAME_PIDS[1]))],
            true,
        )),
    )
}

/// The share is live: the capture's first frame came.
fn go_live(app: &mut App) -> Vec<Effect> {
    let effects = capture(
        app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    assert!(matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
    effects
}

fn game_pids_rule() -> Vec<AppMatch> {
    GAME_PIDS.iter().map(|pid| AppMatch::Pid(*pid)).collect()
}

// ---------------------------------------------------------------------------------------
// When it is offered
// ---------------------------------------------------------------------------------------

#[test]
fn offered_in_voice_with_a_game_and_names_it() {
    let app = in_voice_playing();
    assert_eq!(
        rules::quick_share(&app),
        Some(QuickShare {
            name: NAME.to_owned()
        })
    );
    let debug = format!("{:?}", rules::quick_share(&app));
    assert!(!debug.contains(NAME), "its Debug names no game: {debug}");
}

#[test]
fn not_offered_outside_voice() {
    let mut app = playing_with(&steam_game());
    assert_eq!(rules::quick_share(&app), None);
    let effects = user(&mut app, UserAction::QuickShareGame);
    assert!(captures(&effects).is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
}

#[test]
fn not_offered_without_a_game_or_while_detection_is_off() {
    let mut app = logged_in();
    join(&mut app);
    assert_eq!(rules::quick_share(&app), None, "detection off");
    set(&mut app, GamesSettingChange::Detect(true));
    assert_eq!(rules::quick_share(&app), None, "no game");
    two_scans(&mut app, &steam_game());
    assert!(rules::quick_share(&app).is_some());
    set(&mut app, GamesSettingChange::Detect(false));
    assert_eq!(rules::quick_share(&app), None);
}

#[test]
fn not_offered_while_live_or_starting() {
    let mut app = in_voice_playing();
    assert!(rules::quick_share(&app).is_some());
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert_eq!(rules::quick_share(&app), None, "the picker is open");
    capture(
        &mut app,
        CaptureEvent::Sources(listed(vec![screen()], true)),
    );
    user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Starting { .. }
    ));
    assert_eq!(rules::quick_share(&app), None, "starting");
    let effects = user(&mut app, UserAction::QuickShareGame);
    assert!(captures(&effects).is_empty(), "nothing while starting");
    go_live(&mut app);
    assert_eq!(rules::quick_share(&app), None, "live");
    let effects = user(&mut app, UserAction::QuickShareGame);
    assert!(captures(&effects).is_empty(), "nothing while live");
}

#[test]
fn not_offered_when_switched_off() {
    let mut app = in_voice_playing();
    set(&mut app, GamesSettingChange::QuickShare(false));
    assert_eq!(rules::quick_share(&app), None);
    let effects = user(&mut app, UserAction::QuickShareGame);
    assert!(captures(&effects).is_empty());
    set(&mut app, GamesSettingChange::QuickShare(true));
    assert!(rules::quick_share(&app).is_some());
}

#[test]
fn offered_for_a_hidden_game() {
    let mut app = in_voice_playing();
    user(
        &mut app,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID))),
    );
    assert_eq!(
        rules::quick_share(&app).map(|offer| offer.name),
        Some(NAME.to_owned())
    );
}

// ---------------------------------------------------------------------------------------
// What it starts
// ---------------------------------------------------------------------------------------

#[test]
fn one_matching_window_starts_without_picker() {
    let mut app = in_voice_playing();
    let effects = user(&mut app, UserAction::QuickShareGame);
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: false }],
        "the list without thumbnails, and nothing started yet"
    );
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle, "no picker");
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(
            vec![
                screen(),
                window("other", Some(999)),
                window("no-pid", None),
                window("game", Some(GAME_PIDS[1])),
            ],
            true,
        )),
    );
    let started = starts(&effects);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].0, SourceChoice::Source("game".to_owned()));
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Starting { .. }
    ));
}

#[test]
fn no_match_opens_picker() {
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(
            vec![screen(), window("other", Some(999)), window("no-pid", None)],
            true,
        )),
    );
    assert!(starts(&effects).is_empty());
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: true }],
        "the picker's thumbnails"
    );
    // The listing the picker asked for does not start anything by itself.
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(vec![screen(), window("other", Some(999))], true)),
    );
    assert!(captures(&effects).is_empty());
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );
    // What the user picks there is shared with the game's profile; a whole screen sends the
    // whole system's sound, as any screen share (the owner's rule: only an application
    // share sends one application's sound).
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    let started = starts(&effects);
    assert_eq!(started.len(), 1);
    let audio = started[0].1.clone().expect("the screen's sound");
    assert_eq!(audio.mode, AudioMode::System);
}

#[test]
fn two_matches_open_picker() {
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(
            vec![
                window("game-1", Some(GAME_PIDS[0])),
                window("game-2", Some(GAME_PIDS[1])),
            ],
            true,
        )),
    );
    assert!(starts(&effects).is_empty(), "no guess between two windows");
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );
}

fn sized_window(id: &str, pid: u32, hints: WindowHints) -> CaptureSourceInfo {
    CaptureSourceInfo {
        hints,
        ..window(id, Some(pid))
    }
}

#[test]
fn several_windows_of_the_game_start_the_main_one() {
    // A launcher (small) and the game (fullscreen) of the same process tree: the game's
    // window starts without the picker.
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(
            vec![
                screen(),
                sized_window(
                    "launcher",
                    GAME_PIDS[0],
                    WindowHints {
                        size: Some((800, 450)),
                        active: true,
                        ..WindowHints::default()
                    },
                ),
                sized_window(
                    "game",
                    GAME_PIDS[1],
                    WindowHints {
                        size: Some((2560, 1440)),
                        fullscreen: true,
                        ..WindowHints::default()
                    },
                ),
            ],
            true,
        )),
    );
    let started = starts(&effects);
    assert_eq!(started.len(), 1, "{effects:#?}");
    assert_eq!(started[0].0, SourceChoice::Source("game".to_owned()));
    // The game's sound: all of its processes, not only the window's.
    let audio = started[0].1.clone().expect("the game's sound");
    assert_eq!(audio.mode, AudioMode::Applications(game_pids_rule()));

    // Without fullscreen, the larger one; a minimized larger one does not count.
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(
            vec![
                sized_window(
                    "hidden",
                    GAME_PIDS[0],
                    WindowHints {
                        size: Some((3840, 2160)),
                        minimized: true,
                        ..WindowHints::default()
                    },
                ),
                sized_window(
                    "small",
                    GAME_PIDS[0],
                    WindowHints {
                        size: Some((640, 360)),
                        ..WindowHints::default()
                    },
                ),
                sized_window(
                    "game",
                    GAME_PIDS[1],
                    WindowHints {
                        size: Some((1920, 1080)),
                        ..WindowHints::default()
                    },
                ),
            ],
            true,
        )),
    );
    assert_eq!(
        starts(&effects)[0].0,
        SourceChoice::Source("game".to_owned())
    );
}

#[test]
fn a_screen_with_the_games_pid_is_not_a_match() {
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    let mut odd = screen();
    odd.pid = Some(GAME_PIDS[0]);
    let effects = capture(&mut app, CaptureEvent::Sources(listed(vec![odd], true)));
    assert!(starts(&effects).is_empty());
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );
}

#[test]
fn system_picker_backend_goes_straight_to_the_portal() {
    // Not listed yet: the listing says there is no in-app picker.
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    let effects = capture(&mut app, CaptureEvent::Sources(listed(Vec::new(), false)));
    let started = starts(&effects);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].0, SourceChoice::SystemPicker);
    assert_eq!(
        started[0].1.as_ref().map(|rule| rule.mode.clone()),
        Some(AudioMode::Applications(game_pids_rule())),
        "the game's sound, chosen without asking"
    );

    // Known already: no listing, the portal at once.
    let mut app = in_voice_playing();
    capture(&mut app, CaptureEvent::Sources(listed(Vec::new(), false)));
    let effects = user(&mut app, UserAction::QuickShareGame);
    let started = starts(&effects);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].0, SourceChoice::SystemPicker);
    assert!(
        !captures(&effects)
            .iter()
            .any(|command| matches!(command, CaptureCommand::ListSources { .. }))
    );
}

#[test]
fn a_listing_after_the_wait_starts_nothing() {
    let mut app = in_voice_playing();
    let effects = user(&mut app, UserAction::QuickShareGame);
    let timer = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the wait for the listing is bounded");
    app.apply(CoreEvent::Timer(timer));
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(vec![window("game", Some(GAME_PIDS[0]))], true)),
    );
    assert!(captures(&effects).is_empty(), "never starts by itself");
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    assert_eq!(*share_profile(&app), ShareProfile::Settings);
}

#[test]
fn leaving_voice_while_listing_starts_nothing() {
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    user(&mut app, UserAction::LeaveVoice);
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(vec![window("game", Some(GAME_PIDS[0]))], true)),
    );
    assert!(starts(&effects).is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
}

#[test]
fn the_ordinary_picker_cancels_a_pending_quick_share() {
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = capture(
        &mut app,
        CaptureEvent::Sources(listed(vec![window("game", Some(GAME_PIDS[0]))], true)),
    );
    assert!(starts(&effects).is_empty(), "the user picks");
    assert_eq!(*share_profile(&app), ShareProfile::Settings);
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("game".to_owned())),
    );
    let started = starts(&effects);
    assert_ne!(
        started[0].1.as_ref().map(|rule| rule.mode.clone()),
        Some(AudioMode::Applications(game_pids_rule())),
        "an ordinary share"
    );
}

// ---------------------------------------------------------------------------------------
// The profile
// ---------------------------------------------------------------------------------------

#[test]
fn gaming_profile_applies_and_stored_settings_are_unchanged() {
    let mut app = in_voice_playing();
    let before = app.machine.voice.settings.video.clone();
    assert_eq!(before.streaming_mode, StreamingMode::Screenshare);
    let settings_before = app.local_settings();
    quick_share_started(&mut app);
    assert!(matches!(
        share_profile(&app),
        ShareProfile::Game { gaming: true, .. }
    ));
    let params = published_params(&go_live(&mut app));
    assert!(params.motion, "the motion hint");
    assert_eq!(
        params.degradation,
        Degradation::MaintainFramerate,
        "the gaming preset keeps the frame rate (the \"Screen share\" mode would keep the \
         resolution)"
    );
    assert_eq!(
        app.machine.voice.settings.video, before,
        "stored settings untouched"
    );
    assert_eq!(
        app.local_settings()
            .as_ref()
            .map(|settings| settings.voice_settings.clone()),
        settings_before.map(|settings| settings.voice_settings),
    );

    // A settings change while live keeps the profile.
    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::EncoderMode(
            flaxative_core::voice::ScreenShareEncoderMode::Software,
        )),
    );
    let updated = effects.iter().find_map(|effect| match effect {
        Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(params)) => Some(params.clone()),
        _ => None,
    });
    assert!(updated.is_some_and(|params| params.motion));
    assert!(
        !captures(&effects).iter().any(
            |command| matches!(command, CaptureCommand::Update { audio, .. }
                if audio.as_ref().map(|rule| &rule.mode)
                    != Some(&AudioMode::Applications(game_pids_rule())))
        ),
        "the game's sound stays"
    );
}

#[test]
fn current_settings_profile_changes_nothing() {
    let mut app = in_voice_playing();
    set(
        &mut app,
        GamesSettingChange::QuickShareProfile(QuickShareProfile::Current),
    );
    quick_share_started(&mut app);
    assert!(matches!(
        share_profile(&app),
        ShareProfile::Game { gaming: false, .. }
    ));
    let params = published_params(&go_live(&mut app));
    assert!(!params.motion);
    assert_eq!(
        params.degradation,
        Degradation::MaintainResolution,
        "\"Screen share\" as stored"
    );
}

#[test]
fn audio_rule_is_the_games_pids() {
    let mut app = in_voice_playing();
    let effects = quick_share_started(&mut app);
    let started = starts(&effects);
    let audio = started[0].1.clone().expect("the game's sound");
    assert_eq!(audio.mode, AudioMode::Applications(game_pids_rule()));
    assert_eq!(
        Some(audio),
        game_rule(&app.machine.voice.settings.video, &GAME_PIDS, None)
    );

    // A game added by hand is matched by its executable's name too, after its processes.
    let mut app = playing_with(&added_game());
    join(&mut app);
    let effects = quick_share_started(&mut app);
    let audio = starts(&effects)[0].1.clone().expect("the game's sound");
    let mut expected = game_pids_rule();
    expected.push(AppMatch::Binary(EXE.to_owned()));
    assert_eq!(audio.mode, AudioMode::Applications(expected));
}

#[test]
fn game_rule_without_anything_to_match_is_none() {
    let video = flaxative_core::voice::VideoSettings::default();
    assert_eq!(game_rule(&video, &[], None), None);
    assert!(game_rule(&video, &[], Some(EXE)).is_some());
    assert!(game_rule(&video, &[0], None).is_none(), "no process 0");
}

#[test]
fn audio_failure_falls_back() {
    let mut app = in_voice_playing();
    quick_share_started(&mut app);
    go_live(&mut app);
    let effects = capture(
        &mut app,
        CaptureEvent::AudioFailed("no stream of those processes".to_owned()),
    );
    let commands = captures(&effects);
    assert!(
        !commands.contains(&CaptureCommand::Stop),
        "the share goes on"
    );
    let fallback = commands
        .iter()
        .find_map(|command| match command {
            CaptureCommand::Update { audio, .. } => Some(audio.clone()),
            _ => None,
        })
        .expect("the capture is given today's rule");
    // A window share's sound as the settings say (application audio on).
    assert_eq!(fallback, Some(flaxative_core::voice::AudioRule::default()));
    assert!(matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
    assert_eq!(voice_refusal(&app), None);

    // Today's rule failing too ends the share as before.
    let effects = capture(&mut app, CaptureEvent::AudioFailed("again".to_owned()));
    assert!(captures(&effects).contains(&CaptureCommand::Stop));
    assert_eq!(voice_refusal(&app), Some(RefusalModal::STREAM_AUDIO));
}

#[test]
fn profile_ends_with_the_share() {
    let mut app = in_voice_playing();
    quick_share_started(&mut app);
    go_live(&mut app);
    user(&mut app, UserAction::StopScreenShare);
    assert_eq!(*share_profile(&app), ShareProfile::Settings);

    // The next ordinary share is the settings' again.
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    capture(
        &mut app,
        CaptureEvent::Sources(listed(vec![screen()], true)),
    );
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    let audio = starts(&effects)[0].1.clone();
    assert_ne!(
        audio.map(|rule| rule.mode),
        Some(AudioMode::Applications(game_pids_rule()))
    );
    let params = published_params(&go_live(&mut app));
    assert!(!params.motion);

    // Cancelling the picker a quick share opened ends the profile too.
    let mut app = in_voice_playing();
    user(&mut app, UserAction::QuickShareGame);
    capture(
        &mut app,
        CaptureEvent::Sources(listed(vec![screen()], true)),
    );
    assert_ne!(*share_profile(&app), ShareProfile::Settings);
    user(&mut app, UserAction::CloseScreenSharePicker);
    assert_eq!(*share_profile(&app), ShareProfile::Settings);
}

#[test]
fn share_profile_debug_names_nothing() {
    let profile = ShareProfile::Game {
        pids: GAME_PIDS.to_vec(),
        exe: Some(EXE.to_owned()),
        gaming: true,
    };
    let debug = format!("{profile:?}");
    assert!(!debug.contains(EXE), "{debug}");
    for pid in GAME_PIDS {
        assert!(!debug.contains(&pid.to_string()), "{debug}");
    }
}

// ---------------------------------------------------------------------------------------
// The tray row and the shortcut
// ---------------------------------------------------------------------------------------

fn tray_actions(app: &App) -> Vec<(String, TrayAction)> {
    fn walk(items: &[TrayItem], out: &mut Vec<(String, TrayAction)>) {
        for item in items {
            match item {
                TrayItem::Action { label, action, .. } => out.push((label.clone(), action.clone())),
                TrayItem::Submenu { items, .. } => walk(items, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    if let Some(model) = tray_model(&flaxative_core::ClientView::solo(app)) {
        walk(&model.menu, &mut out);
    }
    out
}

fn with_tray(app: &mut App) {
    app.apply(CoreEvent::Shell(ShellEvent::TrayAvailability(
        TrayAvailability::Available,
    )));
    assert!(tray_model(&flaxative_core::ClientView::solo(app)).is_some());
}

#[test]
fn tray_row_only_while_offered() {
    let mut app = in_voice_playing();
    with_tray(&mut app);
    let rows = tray_actions(&app);
    let row = rows
        .iter()
        .find(|(_, action)| *action == TrayAction::StreamGame)
        .expect("the row");
    assert!(row.0.starts_with("Stream "), "{:?}", row.0);
    assert!(row.0.contains(NAME));
    // Before "Disconnect from …".
    let stream = rows
        .iter()
        .position(|(_, action)| *action == TrayAction::StreamGame);
    let disconnect = rows
        .iter()
        .position(|(_, action)| *action == TrayAction::DisconnectVoice);
    assert!(stream < disconnect);

    set(&mut app, GamesSettingChange::QuickShare(false));
    assert!(
        !tray_actions(&app)
            .iter()
            .any(|(_, action)| *action == TrayAction::StreamGame)
    );
}

#[test]
fn tray_row_starts_the_quick_share() {
    let mut app = in_voice_playing();
    with_tray(&mut app);
    let effects = user(
        &mut app,
        UserAction::Shell(ShellAction::Tray(TrayAction::StreamGame)),
    );
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: false }]
    );
}

#[test]
fn shortcut_starts_the_quick_share() {
    let mut app = in_voice_playing();
    let effects = app.apply(CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent {
        action: ShortcutAction::QuickShareGame,
        pressed: true,
    })));
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: false }]
    );
}

#[test]
fn shortcut_and_tray_do_nothing_without_a_game() {
    let mut app = logged_in();
    join(&mut app);
    with_tray(&mut app);
    assert!(
        !tray_actions(&app)
            .iter()
            .any(|(_, action)| *action == TrayAction::StreamGame)
    );
    let effects = app.apply(CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent {
        action: ShortcutAction::QuickShareGame,
        pressed: true,
    })));
    assert!(captures(&effects).is_empty());
    let effects = user(
        &mut app,
        UserAction::Shell(ShellAction::Tray(TrayAction::StreamGame)),
    );
    assert!(captures(&effects).is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
}
