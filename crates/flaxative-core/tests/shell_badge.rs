//! The app badge, the attention request and the sound gate (Desktop shell plan, Task 13;
//! spec §9), driven only through `App::apply` with the fixtures in `fixtures/`.
//!
//! The badge is `computeAppBadge` (`feat/app/components/AppBadgeCount.ts`): mentions plus
//! incoming friend requests as a count, else a dot for unread messages when "Enable unread
//! message badge" is on, else nothing.

use flaxative_core::shell::{
    BadgeState, ShellAction, ShellCommand, ShellEvent, ShellSettingChange, WindowRequest,
};
use flaxative_core::voice::{AudioCommand, Chime};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult, UserAction,
    WindowCommand,
};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const RELATIONSHIP_ADD: &str = include_str!("../../../fixtures/gateway/relationship_add.json");
const GUILD_SETTINGS: &str =
    include_str!("../../../fixtures/gateway/user_guild_settings_update.json");

// Ids of `fixtures/gateway/ready.json`.
const ME: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
/// Guild text channel "general": read up to `…001`, last message `…002`, one mention.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Guild text channel "staff": no message.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// Category "Lobby" of the guild.
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
/// The DM with Ada: read up to its last message `…003`.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// A channel no fixture knows.
const UNKNOWN: Snowflake = Snowflake(1_999_999_999_999_999_999);
/// Users that are not in `READY`.
const BOB: u64 = 1_554_240_000_000_000_042;
const EVE: u64 = 1_554_240_000_000_000_043;
/// Newer than any message of the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    assert!(
        !matches!(event, GatewayEvent::Unknown { .. }),
        "{t} is not a typed dispatch"
    );
    app.apply(CoreEvent::Gateway(event))
}

fn act(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn shell_event(app: &mut App, event: ShellEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Shell(event))
}

/// A store with its settings loaded and logged in, before `READY`.
fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    act(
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
    app
}

/// The `READY` fixture after `edit`, applied to a logged-in store; returns the store and
/// the effects of `READY`.
fn ready_with(edit: impl FnOnce(&mut Value)) -> (App, Vec<Effect>) {
    let mut app = logged_in();
    let mut ready = payload(READY);
    edit(&mut ready);
    let effects = dispatch(&mut app, "READY", ready);
    assert_eq!(app.session.user().map(|user| user.id), Some(Snowflake(ME)));
    (app, effects)
}

fn ready_app() -> App {
    ready_with(|_| {}).0
}

fn read_state(channel: Snowflake, last_read: Option<u64>, mentions: u32) -> Value {
    json!({
        "id": channel.0.to_string(),
        "mention_count": mentions,
        "last_message_id": last_read.map(|id| id.to_string()),
        "last_pin_timestamp": null,
    })
}

/// A relationship of `type` (1 friend, 3 incoming request, 4 outgoing request) as `READY`
/// carries it (`fixtures/gateway/ready.json`).
fn relationship(user: u64, kind: u8) -> Value {
    json!({
        "id": user.to_string(),
        "type": kind,
        "since": "2026-10-03T10:00:00.000Z",
        "nickname": null,
        "friend_shares_voice_activity": false,
        "share_voice_activity": false,
    })
}

/// "general" read to its last message, no mention: nothing unread anywhere.
const GENERAL_READ: u64 = 1_554_250_000_000_000_002;
/// The DM's last message.
const DM_LAST: u64 = 1_554_250_000_000_000_003;

fn set_read_states(ready: &mut Value, states: Vec<Value>) {
    ready["read_states"] = Value::Array(states);
}

fn badge_commands(effects: &[Effect]) -> Vec<BadgeState> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Shell(ShellCommand::SetBadge(badge)) => Some(*badge),
            _ => None,
        })
        .collect()
}

fn window_commands(effects: &[Effect]) -> Vec<&WindowCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Window(command) => Some(command),
            _ => None,
        })
        .collect()
}

fn attention(effects: &[Effect]) -> usize {
    window_commands(effects)
        .into_iter()
        .filter(|command| **command == WindowCommand::Attention)
        .count()
}

fn stop_attention(effects: &[Effect]) -> usize {
    window_commands(effects)
        .into_iter()
        .filter(|command| **command == WindowCommand::StopAttention)
        .count()
}

fn notifies(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Notify(_)))
        .count()
}

fn chimes(effects: &[Effect]) -> Vec<Chime> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::PlayChime(chime)) => Some(*chime),
            _ => None,
        })
        .collect()
}

/// A message by Ada in `channel`, newer than anything in the fixtures.
fn message(channel: Snowflake) -> Message {
    serde_json::from_value(json!({
        "id": NEW.to_string(),
        "channel_id": channel.0.to_string(),
        "author": {
            "id": ADA.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": "Ada L.",
        },
        "type": 0,
        "content": "hello",
        "timestamp": "2026-11-17T14:00:00.000Z",
    }))
    .expect("message")
}

fn create(app: &mut App, channel: Snowflake) -> Vec<Effect> {
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message(channel),
    ))))
}

/// Mutes the guild of `READY` (`USER_GUILD_SETTINGS_UPDATE` shaped as
/// `fixtures/gateway/user_guild_settings_update.json`).
fn mute_guild(app: &mut App) {
    let mut d = payload(GUILD_SETTINGS);
    d["muted"] = json!(true);
    d["mute_config"] = Value::Null;
    d["channel_overrides"] = json!({});
    dispatch(app, "USER_GUILD_SETTINGS_UPDATE", d);
}

#[test]
fn badge_cases() {
    struct Case {
        name: &'static str,
        read_states: Option<Vec<Value>>,
        relationships: Option<Vec<Value>>,
        unread_badge: bool,
        expected: BadgeState,
    }
    let cases = [
        Case {
            name: "the fixture: one mention in general",
            read_states: None,
            relationships: None,
            unread_badge: true,
            expected: BadgeState::Count(1),
        },
        Case {
            name: "everything read",
            read_states: Some(vec![
                read_state(GENERAL, Some(GENERAL_READ), 0),
                read_state(DM, Some(DM_LAST), 0),
            ]),
            relationships: None,
            unread_badge: true,
            expected: BadgeState::None,
        },
        Case {
            name: "unread without mention: a dot",
            read_states: Some(vec![
                read_state(GENERAL, Some(1_554_250_000_000_000_001), 0),
                read_state(DM, Some(DM_LAST), 0),
            ]),
            relationships: None,
            unread_badge: true,
            expected: BadgeState::Dot,
        },
        Case {
            name: "unread without mention, unread badge off: nothing",
            read_states: Some(vec![
                read_state(GENERAL, Some(1_554_250_000_000_000_001), 0),
                read_state(DM, Some(DM_LAST), 0),
            ]),
            relationships: None,
            unread_badge: false,
            expected: BadgeState::None,
        },
        Case {
            name: "a count does not need the unread badge",
            read_states: None,
            relationships: None,
            unread_badge: false,
            expected: BadgeState::Count(1),
        },
        Case {
            name: "an unread DM without mention is not a dot (anyGuildUnread)",
            read_states: Some(vec![
                read_state(GENERAL, Some(GENERAL_READ), 0),
                read_state(DM, Some(1_554_250_000_000_000_001), 0),
            ]),
            relationships: None,
            unread_badge: true,
            expected: BadgeState::None,
        },
        Case {
            name: "mentions across guilds and DMs add up",
            read_states: Some(vec![
                read_state(GENERAL, Some(1_554_250_000_000_000_001), 2),
                read_state(DM, Some(1_554_250_000_000_000_001), 3),
            ]),
            relationships: None,
            unread_badge: true,
            expected: BadgeState::Count(5),
        },
        Case {
            name: "incoming friend requests count, friends and outgoing ones do not",
            read_states: Some(vec![
                read_state(GENERAL, Some(GENERAL_READ), 0),
                read_state(DM, Some(DM_LAST), 0),
            ]),
            relationships: Some(vec![
                relationship(ADA, 1),
                relationship(BOB, 3),
                relationship(EVE, 4),
            ]),
            unread_badge: true,
            expected: BadgeState::Count(1),
        },
        Case {
            name: "mentions plus incoming requests",
            read_states: Some(vec![
                read_state(GENERAL, Some(1_554_250_000_000_000_001), 2),
                read_state(DM, Some(DM_LAST), 0),
            ]),
            relationships: Some(vec![relationship(BOB, 3), relationship(EVE, 3)]),
            unread_badge: true,
            expected: BadgeState::Count(4),
        },
        Case {
            name: "mentions of unknown channels and categories do not count",
            read_states: Some(vec![
                read_state(GENERAL, Some(GENERAL_READ), 0),
                read_state(DM, Some(DM_LAST), 0),
                read_state(UNKNOWN, None, 7),
                read_state(LOBBY, None, 4),
            ]),
            relationships: None,
            unread_badge: true,
            expected: BadgeState::None,
        },
        Case {
            name: "a channel without messages is not unread",
            read_states: Some(vec![
                read_state(GENERAL, Some(GENERAL_READ), 0),
                read_state(DM, Some(DM_LAST), 0),
                read_state(STAFF, None, 0),
            ]),
            relationships: None,
            unread_badge: true,
            expected: BadgeState::None,
        },
    ];
    for case in cases {
        let (mut app, _) = ready_with(|ready| {
            if let Some(states) = case.read_states {
                set_read_states(ready, states);
            }
            if let Some(relationships) = case.relationships {
                ready["relationships"] = Value::Array(relationships);
            }
        });
        if !case.unread_badge {
            act(
                &mut app,
                UserAction::Shell(ShellAction::SetSetting(ShellSettingChange::UnreadBadge(
                    false,
                ))),
            );
        }
        assert_eq!(
            flaxative_core::shell::badge::badge(&flaxative_core::ClientView::solo(&app)),
            case.expected,
            "{}",
            case.name
        );
        assert_eq!(
            app.machine.shell.badge, case.expected,
            "{}: the state",
            case.name
        );
    }
}

#[test]
fn logged_out_has_no_badge() {
    let app = logged_in();
    assert_eq!(
        flaxative_core::shell::badge::badge(&flaxative_core::ClientView::solo(&app)),
        BadgeState::None
    );
    let mut app = ready_app();
    assert_eq!(app.machine.shell.badge, BadgeState::Count(1));
    let effects = act(&mut app, UserAction::Logout);
    assert_eq!(badge_commands(&effects), vec![BadgeState::None]);
}

#[test]
fn muted_channels_do_not_count() {
    // As the read-state selectors: a muted channel's unread makes no dot …
    let (mut app, _) = ready_with(|ready| {
        set_read_states(
            ready,
            vec![
                read_state(GENERAL, Some(1_554_250_000_000_000_001), 0),
                read_state(DM, Some(DM_LAST), 0),
            ],
        );
    });
    assert_eq!(app.machine.shell.badge, BadgeState::Dot);
    mute_guild(&mut app);
    assert_eq!(
        flaxative_core::shell::badge::badge(&flaxative_core::ClientView::solo(&app)),
        BadgeState::None
    );
    assert_eq!(app.machine.shell.badge, BadgeState::None);

    // … but its mentions still count (`resolveGuildReadStateContribution`:
    // `mentionAllowed` ignores the mute).
    let mut app = ready_app();
    mute_guild(&mut app);
    assert_eq!(app.machine.shell.badge, BadgeState::Count(1));
}

#[test]
fn badge_emitted_only_on_change() {
    let (mut app, effects) = ready_with(|_| {});
    assert_eq!(badge_commands(&effects), vec![BadgeState::Count(1)]);

    // Nothing that changes the badge: nothing sent.
    let effects = act(&mut app, UserAction::WindowFocus(false));
    assert!(badge_commands(&effects).is_empty(), "{effects:?}");
    let effects = act(&mut app, UserAction::WindowFocus(true));
    assert!(badge_commands(&effects).is_empty(), "{effects:?}");

    // An incoming friend request (`fixtures/gateway/relationship_add.json`, Bob) raises it
    // once.
    let add = payload(RELATIONSHIP_ADD);
    let effects = dispatch(&mut app, "RELATIONSHIP_ADD", add.clone());
    assert_eq!(badge_commands(&effects), vec![BadgeState::Count(2)]);
    let effects = dispatch(&mut app, "RELATIONSHIP_ADD", add);
    assert!(badge_commands(&effects).is_empty(), "{effects:?}");

    // Turning the unread badge off while there is a count changes nothing.
    let effects = act(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(ShellSettingChange::UnreadBadge(
            false,
        ))),
    );
    assert!(badge_commands(&effects).is_empty(), "{effects:?}");
}

#[test]
fn unread_badge_setting_switches_the_dot() {
    let (mut app, _) = ready_with(|ready| {
        set_read_states(
            ready,
            vec![
                read_state(GENERAL, Some(1_554_250_000_000_000_001), 0),
                read_state(DM, Some(DM_LAST), 0),
            ],
        );
    });
    assert_eq!(app.machine.shell.badge, BadgeState::Dot);
    let off = act(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(ShellSettingChange::UnreadBadge(
            false,
        ))),
    );
    assert_eq!(badge_commands(&off), vec![BadgeState::None]);
    let on = act(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(ShellSettingChange::UnreadBadge(
            true,
        ))),
    );
    assert_eq!(badge_commands(&on), vec![BadgeState::Dot]);
}

#[test]
fn attention_on_notification_when_unfocused_or_hidden() {
    // Focused, looking elsewhere: a notification, no attention.
    let mut app = ready_app();
    let effects = create(&mut app, DM);
    assert_eq!(notifies(&effects), 1, "{effects:?}");
    assert_eq!(attention(&effects), 0, "{effects:?}");

    // Unfocused: the notification asks for attention.
    let mut app = ready_app();
    act(&mut app, UserAction::WindowFocus(false));
    let effects = create(&mut app, DM);
    assert_eq!(notifies(&effects), 1, "{effects:?}");
    assert_eq!(attention(&effects), 1, "{effects:?}");

    // Hidden (closed to the tray), whatever the focus said last.
    let mut app = ready_app();
    act(
        &mut app,
        UserAction::Shell(ShellAction::Window(WindowRequest::Hidden)),
    );
    let effects = create(&mut app, DM);
    assert_eq!(notifies(&effects), 1, "{effects:?}");
    assert_eq!(attention(&effects), 1, "{effects:?}");

    // Shown again and focused: no attention.
    act(
        &mut app,
        UserAction::Shell(ShellAction::Window(WindowRequest::Shown)),
    );
    let effects = create(&mut app, GENERAL);
    assert_eq!(attention(&effects), 0, "{effects:?}");

    // No notification, no attention.
    let mut app = ready_app();
    act(&mut app, UserAction::WindowFocus(false));
    let effects = act(&mut app, UserAction::WindowFocus(false));
    assert_eq!(attention(&effects), 0, "{effects:?}");
}

#[test]
fn focus_stops_attention() {
    let mut app = ready_app();
    // Focus without a pending request sends nothing.
    act(&mut app, UserAction::WindowFocus(false));
    let effects = act(&mut app, UserAction::WindowFocus(true));
    assert_eq!(stop_attention(&effects), 0, "{effects:?}");

    act(&mut app, UserAction::WindowFocus(false));
    create(&mut app, DM);
    let effects = act(&mut app, UserAction::WindowFocus(true));
    assert_eq!(stop_attention(&effects), 1, "{effects:?}");
    // Once.
    act(&mut app, UserAction::WindowFocus(false));
    let effects = act(&mut app, UserAction::WindowFocus(true));
    assert_eq!(stop_attention(&effects), 0, "{effects:?}");
}

/// `d` of a `CALL_CREATE` where Ada rings the user in their DM
/// (`fixtures/gateway/voice_call_create.json`).
fn ring() -> Value {
    json!({
        "channel_id": DM.0.to_string(),
        "message_id": "1554260000000000001",
        "region": "default",
        "ringing": [ME.to_string()],
        "voice_states": [{"user_id": ADA.to_string(), "channel_id": DM.0.to_string()}],
    })
}

#[test]
fn sound_gate_blocks_sounds_not_notifications() {
    let mut app = ready_app();
    assert!(app.machine.shell.sound_allowed, "true until told");
    let effects = dispatch(&mut app, "CALL_CREATE", ring());
    assert_eq!(chimes(&effects), vec![Chime::IncomingCall]);

    let mut app = ready_app();
    shell_event(&mut app, ShellEvent::SoundAllowed(false));
    assert!(!app.machine.shell.sound_allowed);
    let effects = dispatch(&mut app, "CALL_CREATE", ring());
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.voice.calls.incoming,
        Some(DM),
        "the call itself still rings"
    );
    act(&mut app, UserAction::WindowFocus(false));
    let effects = create(&mut app, GENERAL);
    assert_eq!(
        notifies(&effects),
        1,
        "notifications still show: {effects:?}"
    );
    assert_eq!(attention(&effects), 1, "{effects:?}");

    shell_event(&mut app, ShellEvent::SoundAllowed(true));
    assert!(app.machine.shell.sound_allowed);
}
