//! Back in the voice channel after the updater's own restart (#784): the intent is written
//! just before an install that relaunches while the user is in voice, and the next start
//! joins that channel again once, at its first live `READY`, with the same switches. A
//! normal start never joins voice by itself.

use flaxative_core::AccountKey;
use flaxative_core::MachineSettings;
use flaxative_core::notif_settings::Clock;
use flaxative_core::rejoin::REJOIN_EXPIRY;
use flaxative_core::shell::{InstanceMessage, TrayAction};
use flaxative_core::update::{
    BuildInfo, DownloadedFile, InstallCapability, UpdateAction, UpdateCommand, UpdateError,
    UpdateEvent, UpdateStatus,
};
use flaxative_core::voice::{LocalVoiceState, VoiceConnection, VoiceEvent};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    ShellAction, ShellCommand, ShellEvent, UserAction, VoiceRejoin, WindowCommand,
};
use fluxer_proto::update::{Channel, Manifest, PlatformKey, ReleaseVersion, parse_manifest};
use fluxer_proto::{Envelope, GatewayEvent, Opcode, Snowflake, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};
use std::sync::Arc;
use url::Url;
use uuid::Uuid;

const NIGHTLY: &[u8] = include_bytes!("../../../fixtures/update/nightly_v1.json");
const FEED: &str = "https://git.forked.io/charles/fluxer-native/releases/download/update-feed/";
const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

/// The fixture's user, who owns "Forked".
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Forked's voice channel.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// Forked's #general, a text channel.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The DM with ada.
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);

/// The restart's time, and the next start a few seconds later.
const RESTART: &str = "2026-11-17T12:00:00.000Z";
const NEXT_START: &str = "2026-11-17T12:00:20.000Z";

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn millis(text: &str) -> u64 {
    u64::try_from(at(text).unix_millis()).expect("after 1970")
}

fn v(text: &str) -> ReleaseVersion {
    text.parse().expect("a release version")
}

fn nightly() -> Manifest {
    parse_manifest(
        NIGHTLY,
        &Url::parse(FEED).expect("feed URL"),
        Channel::Nightly,
    )
    .expect("fixture parses")
}

fn settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn act(app: &mut App, action: UpdateAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Update(action)))
}

/// A store at `now`, with `local` loaded and logged in, before the `READY`.
fn logged_in(local: LocalSettings, now: &str) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: local,
        cached_ready: None,
    }));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    // Logged out, the store forgets the notification settings and their clock.
    app.notif_settings.set_clock(Clock::Fixed(at(now)));
    app
}

/// The first run: a release build with an update ready, in Hangout with `switches`.
fn ready_in_a_call(switches: LocalVoiceState) -> App {
    ready_in_a_call_on(switches, payload(READY))
}

/// [`ready_in_a_call`] with `ready` as the live `READY`.
fn ready_in_a_call_on(switches: LocalVoiceState, ready: Value) -> App {
    let mut local = settings();
    local.voice = switches;
    let mut app = logged_in(local, RESTART);
    app.apply(CoreEvent::Update(UpdateEvent::Started {
        build: BuildInfo {
            version: Some(v("2026.1101.7")),
            channel: Channel::Nightly,
            commit: "0123456789ab".to_owned(),
            platform: Some(PlatformKey::LinuxX86_64),
        },
        install: InstallCapability::Restart,
        install_location: None,
        now_ms: 1_000,
    }));
    let timer = app.machine.update.next_check.expect("a check is scheduled");
    app.apply(CoreEvent::Timer(timer));
    checked(&mut app);
    app.apply(CoreEvent::Update(UpdateEvent::Downloaded(Ok(
        DownloadedFile {
            version: v("2026.1113.412"),
            location_display: "staging".to_owned(),
        },
    ))));
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
    dispatch(&mut app, "READY", ready);
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    }));
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": "amber-kestrel",
            "self_mute": switches.self_mute,
            "self_deaf": switches.self_deaf,
        }),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app
}

fn checked(app: &mut App) -> Vec<Effect> {
    app.apply(CoreEvent::Update(UpdateEvent::Checked {
        channel: Channel::Nightly,
        result: Ok(Some(nightly())),
        now_ms: 20_000,
    }))
}

/// The settings each `SaveMachineSettings` writes, in order, with the effect's index.
fn saves(effects: &[Effect]) -> Vec<(usize, &MachineSettings)> {
    effects
        .iter()
        .enumerate()
        .filter_map(|(index, effect)| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
                Some((index, settings.as_ref()))
            }
            _ => None,
        })
        .collect()
}

fn apply_index(effects: &[Effect], relaunch: bool) -> Option<usize> {
    effects.iter().position(|effect| {
        matches!(effect, Effect::Update(UpdateCommand::Apply { relaunch: r, .. }) if *r == relaunch)
    })
}

fn stored(app: &App) -> Option<VoiceRejoin> {
    app.machine
        .settings
        .as_ref()
        .and_then(|settings| settings.rejoin_voice.as_deref().copied())
}

/// The op 4s the effects send.
fn op4(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(Envelope {
                op: Opcode::VoiceStateUpdate,
                d,
                ..
            }) => Some(d.clone().expect("op 4 has a payload")),
            _ => None,
        })
        .collect()
}

fn intent(guild: Option<Snowflake>, channel: Snowflake) -> VoiceRejoin {
    VoiceRejoin {
        user_id: CHARLIE,
        guild_id: guild,
        channel_id: channel,
        self_mute: true,
        self_deaf: false,
        at_ms: millis(RESTART),
        account: None,
    }
}

/// The next start: `stored` in the settings file, logged in at `now`; the effects of the
/// live `READY` (`ready` is the fixture's payload, possibly changed).
fn next_start(stored: Option<VoiceRejoin>, now: &str, ready: Value) -> (App, Vec<Effect>) {
    let mut local = settings();
    local.rejoin_voice = stored.map(Box::new);
    let mut app = logged_in(local, now);
    let effects = dispatch(&mut app, "READY", ready);
    (app, effects)
}

fn heading_for(app: &App) -> Option<Snowflake> {
    match &app.voice.connection {
        VoiceConnection::AwaitingServer { channel_id, .. } => Some(*channel_id),
        _ => None,
    }
}

// --- writing the intent ------------------------------------------------------------------

#[test]
fn an_update_restart_in_a_call_writes_the_intent_before_the_install() {
    let mut app = ready_in_a_call(LocalVoiceState {
        self_mute: true,
        self_deaf: false,
    });
    act(&mut app, UpdateAction::ButtonClicked);
    assert!(app.machine.update.confirm_restart, "asks first in a call");
    let effects = act(&mut app, UpdateAction::ConfirmRestart);
    assert!(
        apply_index(&effects, true).is_none(),
        "the feed is checked first"
    );
    assert_eq!(stored(&app), None, "nothing written before the install");

    let effects = checked(&mut app);
    let apply = apply_index(&effects, true).expect("installs and relaunches");
    let written = saves(&effects);
    let (index, settings) = written.first().expect("the settings are written");
    assert!(*index < apply, "written before the install: {effects:?}");
    let expected = VoiceRejoin {
        user_id: CHARLIE,
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
        self_mute: true,
        self_deaf: false,
        at_ms: millis(RESTART),
        account: Some(AccountKey::FIRST),
    };
    assert_eq!(settings.rejoin_voice.as_deref(), Some(&expected));
    assert_eq!(stored(&app), Some(expected));
}

#[test]
fn an_update_restart_outside_voice_writes_nothing() {
    let mut app = ready_in_a_call(LocalVoiceState::default());
    app.apply(CoreEvent::User(UserAction::LeaveVoice));
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(
        !app.machine.update.confirm_restart,
        "not in a call: no question"
    );
    assert!(saves(&effects).is_empty());
    let effects = checked(&mut app);
    assert!(apply_index(&effects, true).is_some(), "{effects:?}");
    assert!(
        saves(&effects)
            .iter()
            .all(|(_, settings)| settings.rejoin_voice.is_none()),
        "{effects:?}"
    );
    assert_eq!(stored(&app), None);
}

#[test]
fn quitting_in_a_call_never_writes_the_intent() {
    // The install on quit does not relaunch: an ordinary quit, and the next start is one
    // the user makes.
    let mut app = ready_in_a_call(LocalVoiceState::default());
    let effects = app.apply(CoreEvent::Update(UpdateEvent::Quitting));
    assert!(apply_index(&effects, false).is_some(), "installs on quit");
    assert!(
        saves(&effects)
            .iter()
            .all(|(_, settings)| settings.rejoin_voice.is_none())
    );
    assert_eq!(stored(&app), None);
}

#[test]
fn a_failed_install_forgets_the_intent() {
    let mut app = ready_in_a_call(LocalVoiceState::default());
    act(&mut app, UpdateAction::ButtonClicked);
    act(&mut app, UpdateAction::ConfirmRestart);
    checked(&mut app);
    assert!(stored(&app).is_some());
    let effects = app.apply(CoreEvent::Update(UpdateEvent::ApplyFailed(
        UpdateError::Apply("disk full".to_owned()),
    )));
    assert_eq!(stored(&app), None, "the app goes on running");
    assert!(
        saves(&effects)
            .last()
            .is_some_and(|(_, settings)| settings.rejoin_voice.is_none()),
        "{effects:?}"
    );
}

#[test]
fn a_logout_forgets_the_intent() {
    let (mut app, _) = next_start(None, NEXT_START, payload(READY));
    let settings = Arc::make_mut(&mut app.machine)
        .settings
        .as_mut()
        .expect("settings loaded");
    settings.rejoin_voice = Some(Box::new(intent(Some(FORKED), HANGOUT)));
    let effects = app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(stored(&app), None);
    assert!(
        saves(&effects)
            .last()
            .is_some_and(|(_, settings)| settings.rejoin_voice.is_none()),
        "{effects:?}"
    );
}

// --- the next start ----------------------------------------------------------------------

#[test]
fn a_normal_start_never_joins_voice() {
    let (app, effects) = next_start(None, NEXT_START, payload(READY));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
}

#[test]
fn the_next_start_joins_the_channel_again_with_the_same_switches() {
    let stored_intent = VoiceRejoin {
        self_mute: true,
        self_deaf: true,
        ..intent(Some(FORKED), HANGOUT)
    };
    let (app, effects) = next_start(Some(stored_intent), NEXT_START, payload(READY));
    assert_eq!(heading_for(&app), Some(HANGOUT));
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["guild_id"], json!(FORKED.0.to_string()));
    assert_eq!(sent[0]["channel_id"], json!(HANGOUT.0.to_string()));
    assert_eq!(sent[0]["self_mute"], json!(true));
    assert_eq!(sent[0]["self_deaf"], json!(true));
    assert_eq!(
        app.machine.voice.local,
        LocalVoiceState {
            self_mute: true,
            self_deaf: true
        }
    );
    // Consumed: written back without it, and the switches kept.
    assert_eq!(stored(&app), None);
    let written = saves(&effects);
    let (_, last) = written.last().expect("the settings are written");
    assert!(last.rejoin_voice.is_none());
    assert!(last.voice.self_deaf);
}

#[test]
fn the_intent_is_consumed_once() {
    let (mut app, _) = next_start(
        Some(intent(Some(FORKED), HANGOUT)),
        NEXT_START,
        payload(READY),
    );
    assert_eq!(heading_for(&app), Some(HANGOUT));
    app.apply(CoreEvent::User(UserAction::LeaveVoice));
    // A gateway reconnect brings another live READY: nothing joins again.
    let effects = dispatch(&mut app, "READY", payload(READY));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
}

#[test]
fn an_expired_intent_is_ignored() {
    let late = Timestamp::from_unix_millis(
        at(RESTART).unix_millis()
            + i64::try_from(REJOIN_EXPIRY.as_millis()).expect("small")
            + 1_000,
    )
    .expect("a time");
    let (app, effects) = next_start(
        Some(intent(Some(FORKED), HANGOUT)),
        &late.to_string(),
        payload(READY),
    );
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
    assert_eq!(stored(&app), None, "forgotten all the same");
    // Just within the expiry, it still joins.
    let in_time = Timestamp::from_unix_millis(
        at(RESTART).unix_millis() + i64::try_from(REJOIN_EXPIRY.as_millis()).expect("small"),
    )
    .expect("a time");
    let (app, _) = next_start(
        Some(intent(Some(FORKED), HANGOUT)),
        &in_time.to_string(),
        payload(READY),
    );
    assert_eq!(heading_for(&app), Some(HANGOUT));
}

#[test]
fn another_accounts_intent_is_ignored() {
    let other = VoiceRejoin {
        user_id: ADA,
        ..intent(Some(FORKED), HANGOUT)
    };
    let (app, effects) = next_start(Some(other), NEXT_START, payload(READY));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
    assert_eq!(stored(&app), None);
}

#[test]
fn a_user_already_in_voice_is_not_moved() {
    // Joined by hand from the cached store, before the live READY.
    let mut local = settings();
    local.rejoin_voice = Some(Box::new(intent(Some(FORKED), HANGOUT)));
    let mut app = logged_in(local, NEXT_START);
    let elsewhere = Snowflake(1_554_245_927_860_961_281);
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: elsewhere,
    }));
    let effects = dispatch(&mut app, "READY", payload(READY));
    // The connection's own op 4 may be sent again; none goes to Hangout.
    assert!(
        op4(&effects)
            .iter()
            .all(|sent| sent["channel_id"] != json!(HANGOUT.0.to_string())),
        "{:?}",
        op4(&effects)
    );
    assert_eq!(heading_for(&app), Some(elsewhere));
    assert_eq!(stored(&app), None, "forgotten");
}

#[test]
fn a_channel_gone_or_not_voice_is_not_joined() {
    let gone = Snowflake(1_554_245_927_860_961_999);
    for channel in [gone, GENERAL] {
        let (app, effects) = next_start(
            Some(intent(Some(FORKED), channel)),
            NEXT_START,
            payload(READY),
        );
        assert!(op4(&effects).is_empty(), "{channel}: {effects:?}");
        assert_eq!(app.voice.connection, VoiceConnection::Idle);
        assert!(
            flaxative_core::voice::voice_refusal(&app).is_none(),
            "nothing shown"
        );
        assert_eq!(stored(&app), None);
    }
}

#[test]
fn a_channel_the_user_may_no_longer_connect_to_is_not_joined() {
    // Forked now belongs to ada, and Hangout denies @everyone CONNECT.
    let mut ready = payload(READY);
    let guild = ready["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(FORKED.0.to_string()))
        .expect("Forked");
    guild["properties"]["owner_id"] = json!(ADA.0.to_string());
    let hangout = guild["channels"]
        .as_array_mut()
        .expect("channels")
        .iter_mut()
        .find(|channel| channel["id"] == json!(HANGOUT.0.to_string()))
        .expect("Hangout");
    hangout["permission_overwrites"] = json!([{
        "id": FORKED.0.to_string(),
        "type": 0,
        "allow": "0",
        "deny": (1_u64 << 20).to_string(),
    }]);
    let (app, effects) = next_start(Some(intent(Some(FORKED), HANGOUT)), NEXT_START, ready);
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
    assert!(
        flaxative_core::voice::voice_refusal(&app).is_none(),
        "nothing shown"
    );
    assert_eq!(stored(&app), None);
}

#[test]
fn the_cached_ready_does_not_join() {
    // A start with a stored token fills the store from the cached READY first; the join
    // waits for the live one, which is the first that can carry it.
    let ready: fluxer_proto::ReadyPayload =
        serde_json::from_value(payload(READY)).expect("the READY fixture");
    let mut local = settings();
    local.rejoin_voice = Some(Box::new(intent(Some(FORKED), HANGOUT)));
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.notif_settings.set_clock(Clock::Fixed(at(NEXT_START)));
    let effects = app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: Some(SecretString::from("stored-token")),
        settings: local,
        cached_ready: Some(Box::new(ready)),
    }));
    assert!(app.stale, "the cached READY is in");
    assert!(op4(&effects).is_empty());
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
    assert!(stored(&app).is_some(), "kept for the live READY");
}

#[test]
fn a_dm_call_is_joined_again_only_once_it_is_announced() {
    let (mut app, effects) = next_start(Some(intent(None, DM_ADA)), NEXT_START, payload(READY));
    assert!(op4(&effects).is_empty(), "no call known yet: {effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
    assert_eq!(stored(&app), None, "consumed from the file");
    let effects = dispatch(
        &mut app,
        "CALL_CREATE",
        json!({
            "channel_id": DM_ADA.0.to_string(),
            "message_id": "1554246065299914800",
            "region": "local",
            "ringing": [],
            "voice_states": [],
        }),
    );
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0]["guild_id"], Value::Null);
    assert_eq!(sent[0]["channel_id"], json!(DM_ADA.0.to_string()));
    assert_eq!(sent[0]["self_mute"], json!(true));
    assert_eq!(heading_for(&app), Some(DM_ADA));
}

#[test]
fn a_dm_call_announced_too_late_is_not_joined() {
    let (mut app, _) = next_start(Some(intent(None, DM_ADA)), NEXT_START, payload(READY));
    let late = Timestamp::from_unix_millis(
        at(RESTART).unix_millis()
            + i64::try_from(REJOIN_EXPIRY.as_millis()).expect("small")
            + 1_000,
    )
    .expect("a time");
    app.notif_settings.set_clock(Clock::Fixed(late));
    let effects = dispatch(
        &mut app,
        "CALL_CREATE",
        json!({
            "channel_id": DM_ADA.0.to_string(),
            "ringing": [],
            "voice_states": [],
        }),
    );
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
}

// --- a restart the app performs itself (#1261) ------------------------------------------

fn tray(app: &mut App, action: TrayAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Shell(ShellAction::Tray(
        action,
    ))))
}

fn restart_index(effects: &[Effect]) -> Option<usize> {
    effects
        .iter()
        .position(|effect| matches!(effect, Effect::Shell(ShellCommand::Restart)))
}

/// No settings write of these effects carries an intent, and the store holds none.
fn wrote_no_intent(app: &App, effects: &[Effect]) {
    assert!(
        saves(effects)
            .iter()
            .all(|(_, settings)| settings.rejoin_voice.is_none()),
        "{effects:?}"
    );
    assert_eq!(stored(app), None);
}

/// A second voice channel of Forked, "Quiet", next to Hangout.
const QUIET: Snowflake = Snowflake(1_554_245_927_860_961_290);

fn ready_with_quiet() -> Value {
    let mut ready = payload(READY);
    let guild = ready["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(FORKED.0.to_string()))
        .expect("Forked");
    let channels = guild["channels"].as_array_mut().expect("channels");
    let mut quiet = channels
        .iter()
        .find(|channel| channel["id"] == json!(HANGOUT.0.to_string()))
        .expect("Hangout")
        .clone();
    quiet["id"] = json!(QUIET.0.to_string());
    quiet["name"] = json!("Quiet");
    channels.push(quiet);
    ready
}

#[test]
fn the_tray_restart_in_a_call_writes_the_intent_before_the_restart() {
    let mut app = ready_in_a_call(LocalVoiceState {
        self_mute: true,
        self_deaf: false,
    });
    let effects = tray(&mut app, TrayAction::Restart);
    let restart = restart_index(&effects).expect("restarts");
    let written = saves(&effects);
    let (index, settings) = written.first().expect("the settings are written");
    assert!(*index < restart, "written before the restart: {effects:?}");
    let expected = VoiceRejoin {
        user_id: CHARLIE,
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
        self_mute: true,
        self_deaf: false,
        at_ms: millis(RESTART),
        account: Some(AccountKey::FIRST),
    };
    assert_eq!(settings.rejoin_voice.as_deref(), Some(&expected));
    assert_eq!(stored(&app), Some(expected));
}

#[test]
fn the_tray_restart_outside_voice_writes_nothing() {
    let mut app = ready_in_a_call(LocalVoiceState::default());
    app.apply(CoreEvent::User(UserAction::LeaveVoice));
    let effects = tray(&mut app, TrayAction::Restart);
    assert!(restart_index(&effects).is_some(), "{effects:?}");
    wrote_no_intent(&app, &effects);
}

#[test]
fn quitting_from_the_tray_in_a_call_writes_nothing() {
    let mut app = ready_in_a_call(LocalVoiceState::default());
    let effects = tray(&mut app, TrayAction::Quit);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Window(WindowCommand::Quit))),
        "{effects:?}"
    );
    wrote_no_intent(&app, &effects);
}

#[test]
fn the_quit_for_another_processs_update_relaunch_writes_nothing() {
    // A newer process took over after its own install (#754): this one quits
    // (`ShellCommand::Quit`), and joining voice is not its business.
    let mut app = ready_in_a_call(LocalVoiceState::default());
    let effects = app.apply(CoreEvent::Shell(ShellEvent::Instance(
        InstanceMessage::UpdateRelaunch,
    )));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Shell(ShellCommand::Quit))),
        "{effects:?}"
    );
    wrote_no_intent(&app, &effects);
}

#[test]
fn a_logout_in_a_call_writes_nothing() {
    let mut app = ready_in_a_call(LocalVoiceState::default());
    let effects = app.apply(CoreEvent::User(UserAction::Logout));
    wrote_no_intent(&app, &effects);
}

#[test]
fn a_restart_while_connecting_writes_the_channel_asked_for() {
    let mut app = logged_in(settings(), RESTART);
    dispatch(&mut app, "READY", payload(READY));
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    }));
    assert_eq!(
        heading_for(&app),
        Some(HANGOUT),
        "the server has not answered"
    );
    tray(&mut app, TrayAction::Restart);
    assert_eq!(
        stored(&app).map(|intent| (intent.guild_id, intent.channel_id)),
        Some((Some(FORKED), HANGOUT))
    );
}

#[test]
fn a_restart_mid_move_writes_the_channel_moved_to() {
    let mut app = ready_in_a_call_on(LocalVoiceState::default(), ready_with_quiet());
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: QUIET,
    }));
    assert!(
        matches!(
            app.voice.connection,
            VoiceConnection::AwaitingServer {
                channel_id: QUIET,
                moving: Some(_),
                ..
            }
        ),
        "a move, Hangout's room still up: {:?}",
        app.voice.connection
    );
    tray(&mut app, TrayAction::Restart);
    assert_eq!(
        stored(&app).map(|intent| (intent.guild_id, intent.channel_id)),
        Some((Some(FORKED), QUIET))
    );
}

#[test]
fn a_failed_install_on_the_way_out_of_a_restart_keeps_the_intent() {
    // The restart still relaunches when the install on quit fails (the runtime relaunches
    // after a failed install too), so the intent stays.
    let mut app = ready_in_a_call(LocalVoiceState::default());
    tray(&mut app, TrayAction::Restart);
    let effects = app.apply(CoreEvent::Update(UpdateEvent::Quitting));
    assert!(apply_index(&effects, false).is_some(), "installs on quit");
    app.apply(CoreEvent::Update(UpdateEvent::ApplyFailed(
        UpdateError::Apply("disk full".to_owned()),
    )));
    assert!(stored(&app).is_some(), "the app restarts all the same");
}

#[test]
fn the_start_after_a_tray_restart_joins_again_once_with_the_same_switches() {
    let mut app = ready_in_a_call(LocalVoiceState {
        self_mute: true,
        self_deaf: true,
    });
    let effects = tray(&mut app, TrayAction::Restart);
    let written = saves(&effects)
        .first()
        .and_then(|(_, settings)| settings.rejoin_voice.as_deref().copied());
    let (mut app, effects) = next_start(written, NEXT_START, payload(READY));
    assert_eq!(heading_for(&app), Some(HANGOUT));
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["self_mute"], json!(true));
    assert_eq!(sent[0]["self_deaf"], json!(true));
    assert_eq!(stored(&app), None, "consumed");
    app.apply(CoreEvent::User(UserAction::LeaveVoice));
    let effects = dispatch(&mut app, "READY", payload(READY));
    assert!(op4(&effects).is_empty(), "not a second time: {effects:?}");
}

#[test]
fn a_stale_or_other_accounts_restart_intent_never_joins() {
    let mut app = ready_in_a_call(LocalVoiceState::default());
    let effects = tray(&mut app, TrayAction::Restart);
    let written = saves(&effects)
        .first()
        .and_then(|(_, settings)| settings.rejoin_voice.as_deref().copied())
        .expect("the intent");
    let late = Timestamp::from_unix_millis(
        at(RESTART).unix_millis()
            + i64::try_from(REJOIN_EXPIRY.as_millis()).expect("small")
            + 1_000,
    )
    .expect("a time");
    let (app, effects) = next_start(Some(written), &late.to_string(), payload(READY));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
    let other = VoiceRejoin {
        user_id: ADA,
        ..written
    };
    let (app, effects) = next_start(Some(other), NEXT_START, payload(READY));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
}
