//! The user's own status, custom status, idle and presence (Daily use plan, Task 14; spec
//! §3.3, §6.2 "Status"): the status and custom status writes (`PATCH /users/@me/settings`
//! with only their fields), the reset timer, idle and `afk` from `CoreEvent::Idle`, op 3
//! whenever the computed presence changes (never twice the same, never re-sent by the core
//! for a resume), and the selectors of the status popout, the custom status modal and the
//! rows that show custom statuses.

use std::time::Duration;

use flaxative_core::chat::EmojiRef;
use flaxative_core::notif_settings::Clock;
use flaxative_core::presence::{self, CustomStatusView, IDLE_AFTER};
use flaxative_core::selectors::{profile, sidebar};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, CustomStatusDraft, Effect,
    EffectId, GatewayState, IdleState, StatusDuration, TimerId, UserAction,
};
use fluxer_proto::gateway::{Opcode, PresenceUpdate};
use fluxer_proto::models::{CustomStatus, UserSettingsPatch};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Presence, ReadyPayload, Snowflake, Timestamp, UserSettings,
    UserStatus, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const STATUS_SETTINGS: &str = include_str!("../../../fixtures/rest/user_settings_status.json");
const PRESENCE_CUSTOM: &str =
    include_str!("../../../fixtures/gateway/presence_update_custom_status.json");

/// Ada, a friend of the `READY` fixture (idle there), and the DM with her.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The signed-in user of the `READY` fixture.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

/// The store's clock in these tests: 18:00 UTC (the store shows times in UTC when no local
/// settings are loaded).
fn now() -> Timestamp {
    at("2026-11-14T18:00:00.000Z")
}

fn ready_with(settings: Value) -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    ready.user_settings = UserSettings::from(settings);
    ready
}

/// The `READY` fixture's own settings (`online`, no custom status, no `afk_timeout`).
fn fixture_settings() -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    frame["d"]["user_settings"].clone()
}

/// A logged-in store whose clock reads [`now`], before `READY`.
fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.notif_settings.set_clock(Clock::Fixed(now()));
    app
}

/// A store that received `READY` with `settings` as the user's settings.
fn app_with(settings: Value) -> (App, Vec<Effect>) {
    let mut app = logged_in();
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(settings),
    ))));
    (app, effects)
}

fn fresh() -> App {
    app_with(fixture_settings()).0
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn idle_for(app: &mut App, seconds: u64) -> Vec<Effect> {
    app.apply(CoreEvent::Idle(IdleState {
        idle_for: Duration::from_secs(seconds),
    }))
}

/// The settings writes among `effects`.
fn patches(effects: &[Effect]) -> Vec<(EffectId, UserSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PatchUserSettings(patch),
            } => Some((*id, (**patch).clone())),
            _ => None,
        })
        .collect()
}

/// The `d` of every op 3 among `effects`.
fn op3s(effects: &[Effect]) -> Vec<PresenceUpdate> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(envelope) if envelope.op == Opcode::PresenceUpdate => Some(
                serde_json::from_value(envelope.d.clone().expect("op 3 has a d")).expect("op 3"),
            ),
            _ => None,
        })
        .collect()
}

/// The raw JSON of every op 3 among `effects`.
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

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn patch_json(patch: &UserSettingsPatch) -> Value {
    serde_json::to_value(patch).expect("patch serializes")
}

#[test]
fn ready_sends_the_settings_presence_once() {
    let (app, effects) = app_with(fixture_settings());
    assert_eq!(
        op3_json(&effects),
        vec![json!({"status": "online", "afk": false, "mobile": false, "custom_status": null})]
    );
    assert_eq!(app.presence.me.chosen, UserStatus::Online);
    assert!(patches(&effects).is_empty(), "READY writes nothing");
}

#[test]
fn invisible_until_settings_load() {
    let app = logged_in();
    assert_eq!(presence::own_frame(&app).status, UserStatus::Invisible);
    assert!(
        app.presence.me.last_sent.is_none(),
        "nothing sent before the settings"
    );
    // Idle input before `READY` sends nothing either.
    let mut app = logged_in();
    assert!(op3s(&idle_for(&mut app, 700)).is_empty());
}

#[test]
fn set_dnd_1h_patch_and_op3() {
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: Some(StatusDuration::Hours(1)),
        },
    );
    let writes = patches(&effects);
    assert_eq!(writes.len(), 1, "{effects:?}");
    assert_eq!(
        patch_json(&writes[0].1),
        json!({
            "status": "dnd",
            "status_resets_at": "2026-11-14T19:00:00.000Z",
            "status_resets_to": "online",
        })
    );
    assert_eq!(
        op3s(&effects),
        vec![PresenceUpdate {
            status: UserStatus::Dnd,
            afk: false,
            mobile: false,
            custom_status: None,
            activities: None,
        }]
    );
    // Optimistic.
    assert_eq!(app.presence.me.chosen, UserStatus::Dnd);
    assert_eq!(
        app.presence.me.resets_at,
        Some(at("2026-11-14T19:00:00.000Z"))
    );
    // The reset is timed for an hour from now.
    assert!(
        timers(&effects)
            .iter()
            .any(|(_, after)| *after == Duration::from_secs(3600)),
        "{effects:?}"
    );

    // Until changed: both reset fields are written as null.
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Invisible,
            duration: None,
        },
    );
    assert_eq!(
        patch_json(&patches(&effects)[0].1),
        json!({"status": "invisible", "status_resets_at": null, "status_resets_to": null})
    );
    assert_eq!(op3s(&effects)[0].status, UserStatus::Invisible);
    assert_eq!(app.presence.me.resets_at, None);
}

#[test]
fn reset_timer_patches_back_to_online() {
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: Some(StatusDuration::Minutes(15)),
        },
    );
    let (timer, after) = timers(&effects)
        .into_iter()
        .find(|(_, after)| *after == Duration::from_secs(900))
        .expect("reset timer");
    assert_eq!(after, Duration::from_secs(900));
    // The server echoes the write.
    let mut echoed = fixture_settings();
    echoed["status"] = json!("dnd");
    echoed["status_resets_at"] = json!("2026-11-14T18:15:00.000Z");
    echoed["status_resets_to"] = json!("online");
    let written = patches(&effects)[0].0;
    let effects = app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: written,
        settings: Box::new(UserSettings::from(echoed)),
    }));
    assert!(patches(&effects).is_empty(), "{effects:?}");
    assert!(op3s(&effects).is_empty(), "nothing changed: {effects:?}");

    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:15:00.000Z")));
    let effects = app.apply(CoreEvent::Timer(timer));
    assert_eq!(
        patches(&effects)
            .iter()
            .map(|(_, patch)| patch_json(patch))
            .collect::<Vec<_>>(),
        vec![json!({"status": "online", "status_resets_at": null, "status_resets_to": null})]
    );
    assert_eq!(app.presence.me.chosen, UserStatus::Online);
    assert_eq!(op3s(&effects)[0].status, UserStatus::Online);
}

#[test]
fn reset_already_due_at_ready_patches_at_once() {
    // The fixture's DND reset at 19:00; the clock reads 19:30.
    let mut app = logged_in();
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T19:30:00.000Z")));
    let settings: Value = serde_json::from_str(STATUS_SETTINGS).expect("status settings fixture");
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(settings),
    ))));
    assert_eq!(
        patches(&effects)
            .iter()
            .map(|(_, patch)| patch_json(patch))
            .collect::<Vec<_>>(),
        vec![json!({"status": "online", "status_resets_at": null, "status_resets_to": null})]
    );
}

#[test]
fn failed_reset_is_not_rewritten_until_new_settings() {
    // The fixture's DND reset at 19:00 is due when `READY` arrives at 19:30.
    let mut app = logged_in();
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T19:30:00.000Z")));
    let settings: Value = serde_json::from_str(STATUS_SETTINGS).expect("status settings fixture");
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(settings.clone()),
    ))));
    let (id, _) = patches(&effects)[0].clone();
    // `StatusExpiry.handleExpiry` logs a failure and does not retry: no storm while offline.
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(
        patches(&effects).is_empty(),
        "a failed reset is not re-sent"
    );
    for _ in 0..5 {
        let effects = idle_for(&mut app, 0);
        assert!(patches(&effects).is_empty(), "a failed reset stays failed");
    }
    // New settings: the reset is due again, once.
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        UserSettings::from(settings),
    )));
    assert_eq!(
        patches(&effects)
            .iter()
            .map(|(_, patch)| patch_json(patch))
            .collect::<Vec<_>>(),
        vec![json!({"status": "online", "status_resets_at": null, "status_resets_to": null})]
    );
}

#[test]
fn status_and_reset_from_settings() {
    let settings: Value = serde_json::from_str(STATUS_SETTINGS).expect("status settings fixture");
    let (app, effects) = app_with(settings);
    assert_eq!(app.presence.me.chosen, UserStatus::Dnd);
    assert_eq!(
        app.presence.me.resets_at,
        Some(at("2026-11-14T19:00:00.000Z"))
    );
    assert!(
        timers(&effects)
            .iter()
            .any(|(_, after)| *after == Duration::from_secs(3600)),
        "{effects:?}"
    );
    let custom = app.presence.me.custom.clone().expect("custom status");
    assert_eq!(custom.text.as_deref(), Some("heads down"));
    // The op 3 of `READY` carries the whole custom status, `afk` from the settings' 300 s
    // timeout is still false.
    assert_eq!(
        op3_json(&effects),
        vec![json!({
            "status": "dnd",
            "afk": false,
            "mobile": false,
            "custom_status": {
                "text": "heads down",
                "expires_at": "2026-11-15T18:00:00.000Z",
                "emoji_id": "1554245950000000001",
                "emoji_name": "blobfocus",
                "emoji_animated": true,
            },
        })]
    );
    // A later `USER_SETTINGS_UPDATE` replaces it.
    let mut app = app;
    let mut cleared = fixture_settings();
    cleared["status"] = json!("idle");
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        UserSettings::from(cleared),
    )));
    assert_eq!(app.presence.me.chosen, UserStatus::Idle);
    assert_eq!(app.presence.me.custom, None);
    assert_eq!(op3s(&effects).len(), 1);
}

#[test]
fn custom_status_payload_unicode_and_custom_emoji() {
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "  Gone fishing  ".to_owned(),
            emoji: Some(EmojiRef::Unicode("👍🏽".to_owned())),
            clear_after: Some(StatusDuration::Hours(4)),
        })),
    );
    let writes = patches(&effects);
    assert_eq!(writes.len(), 1);
    assert_eq!(
        patch_json(&writes[0].1),
        json!({"custom_status": {
            "text": "Gone fishing",
            "expires_at": "2026-11-14T22:00:00.000Z",
            "emoji_name": "👍🏽",
        }})
    );
    assert_eq!(
        op3_json(&effects),
        vec![json!({
            "status": "online",
            "afk": false,
            "mobile": false,
            "custom_status": {
                "text": "Gone fishing",
                "expires_at": "2026-11-14T22:00:00.000Z",
                "emoji_name": "👍🏽",
            },
        })]
    );

    // A custom emoji goes by id only; the name stays local for the rows.
    let effects = user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: String::new(),
            emoji: Some(EmojiRef::Custom {
                id: Snowflake(1_554_245_950_000_000_001),
                name: "blobfocus".to_owned(),
                animated: true,
            }),
            clear_after: None,
        })),
    );
    assert_eq!(
        patch_json(&patches(&effects)[0].1),
        json!({"custom_status": {"emoji_id": "1554245950000000001"}})
    );
    assert_eq!(
        presence::custom_status(&app, ME),
        Some(CustomStatusView {
            text: None,
            emoji: Some(EmojiRef::Custom {
                id: Snowflake(1_554_245_950_000_000_001),
                name: "blobfocus".to_owned(),
                animated: true,
            }),
            expires_at: None,
        })
    );

    // `None` clears it.
    let effects = user(&mut app, UserAction::SetCustomStatus(None));
    assert_eq!(
        patch_json(&patches(&effects)[0].1),
        json!({"custom_status": null})
    );
    assert_eq!(op3_json(&effects)[0]["custom_status"], Value::Null);
    assert_eq!(presence::custom_status(&app, ME), None);

    // A draft with neither text nor emoji clears it too (as the original's normalising).
    let effects = user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "   ".to_owned(),
            emoji: None,
            clear_after: Some(StatusDuration::Hours(24)),
        })),
    );
    assert_eq!(
        patch_json(&patches(&effects)[0].1),
        json!({"custom_status": null})
    );
}

#[test]
fn custom_status_text_clamped_128() {
    let mut app = fresh();
    let long: String = "é".repeat(200);
    let effects = user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: long,
            emoji: None,
            clear_after: None,
        })),
    );
    let (_, patch) = &patches(&effects)[0];
    let text = patch
        .custom_status
        .clone()
        .flatten()
        .and_then(|status| status.text)
        .expect("text");
    assert_eq!(text.chars().count(), 128);
}

#[test]
fn clear_after_labels_and_default_24h() {
    let app = fresh();
    let model = presence::custom_status_modal(&app);
    let labels: Vec<&str> = model
        .clear_after
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "Don't clear",
            "15 minutes (today at 6:15 PM)",
            "30 minutes (today at 6:30 PM)",
            "1 hour (today at 7:00 PM)",
            "3 hours (today at 9:00 PM)",
            "4 hours (today at 10:00 PM)",
            "8 hours (tomorrow at 2:00 AM)",
            "24 hours (tomorrow at 6:00 PM)",
            "3 days (Nov 17, 2026 at 6:00 PM)",
        ]
    );
    let durations: Vec<Option<StatusDuration>> = model
        .clear_after
        .iter()
        .map(|option| option.duration)
        .collect();
    let mut expected = vec![None];
    expected.extend(StatusDuration::ALL.map(Some));
    assert_eq!(durations, expected);
    assert_eq!(model.selected, Some(StatusDuration::Hours(24)));
    assert_eq!(model.text, "");
    assert_eq!(model.emoji, None);

    // With a custom status, the modal starts from it, and from the preset its expiry fits.
    let settings: Value = serde_json::from_str(STATUS_SETTINGS).expect("status settings fixture");
    let (app, _) = app_with(settings);
    let model = presence::custom_status_modal(&app);
    assert_eq!(model.text, "heads down");
    assert_eq!(model.selected, Some(StatusDuration::Hours(24)));
    let mut forever = fixture_settings();
    forever["custom_status"] = json!({"text": "here"});
    let (app, _) = app_with(forever);
    assert_eq!(presence::custom_status_modal(&app).selected, None);
}

#[test]
fn status_popout_rows_and_expiry_labels() {
    let mut app = fresh();
    user(&mut app, UserAction::OpenStatusPopout);
    let model = presence::status_popout(&app);
    assert!(model.open);
    let rows: Vec<(&str, Option<&str>, usize)> = model
        .rows
        .iter()
        .map(|row| (row.label.as_str(), row.description, row.expiry.len()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Online", None, 0),
            ("Idle", None, 9),
            (
                "Do not disturb",
                Some("You won't receive notifications on desktop"),
                9
            ),
            ("Invisible", Some("You'll appear offline"), 9),
        ]
    );
    let expiry: Vec<&str> = model.rows[2]
        .expiry
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(
        expiry,
        [
            "Until I change it",
            "For 15 minutes",
            "For 30 minutes",
            "For 1 hour",
            "For 3 hours",
            "For 4 hours",
            "For 8 hours",
            "For 24 hours",
            "For 3 days",
        ]
    );
    assert!(matches!(
        model.rows[2].expiry[3].action,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: Some(StatusDuration::Hours(1)),
        }
    ));
    assert!(matches!(
        model.rows[0].action,
        UserAction::SetStatus {
            status: UserStatus::Online,
            duration: None,
        }
    ));
    assert_eq!(model.current, UserStatus::Online);
    assert_eq!(model.custom_status, None);
    user(&mut app, UserAction::CloseStatusPopout);
    assert!(!presence::status_popout(&app).open);
}

#[test]
fn idle_only_over_online() {
    let mut app = fresh();
    assert!(op3s(&idle_for(&mut app, 599)).is_empty());
    let effects = idle_for(&mut app, IDLE_AFTER.as_secs());
    let sent = op3s(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].status, UserStatus::Idle);
    // `afk` follows the default 600 s timeout.
    assert!(sent[0].afk);
    assert!(app.presence.me.idle);
    assert_eq!(
        app.presence.me.chosen,
        UserStatus::Online,
        "the choice stays"
    );
    // Input again: back online.
    let sent = op3s(&idle_for(&mut app, 0));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].status, UserStatus::Online);
    assert!(!sent[0].afk);

    // Over DND, idle changes nothing but `afk`.
    let mut app = fresh();
    user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: None,
        },
    );
    let sent = op3s(&idle_for(&mut app, 700));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].status, UserStatus::Dnd);
    assert!(sent[0].afk);
}

#[test]
fn afk_after_timeout() {
    let mut settings = fixture_settings();
    settings["afk_timeout"] = json!(300);
    let (mut app, _) = app_with(settings);
    assert!(op3s(&idle_for(&mut app, 299)).is_empty());
    let sent = op3s(&idle_for(&mut app, 300));
    assert_eq!(
        sent,
        vec![PresenceUpdate {
            status: UserStatus::Online,
            afk: true,
            mobile: false,
            custom_status: None,
            activities: None,
        }]
    );
    assert!(app.presence.me.afk);
    assert!(!app.presence.me.idle);
}

#[test]
fn op3_not_sent_twice() {
    let mut app = fresh();
    let first = op3s(&idle_for(&mut app, 700));
    assert_eq!(first.len(), 1);
    // The runtime reports every 15 s: the same presence is not sent again.
    assert!(op3s(&idle_for(&mut app, 715)).is_empty());
    assert!(op3s(&idle_for(&mut app, 730)).is_empty());
    // Picking the status already chosen writes it, but op 3 is the same.
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Online,
            duration: None,
        },
    );
    assert_eq!(patches(&effects).len(), 1);
    assert!(op3s(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.presence.me.last_sent.as_ref(), first.last());
}

/// #1169: the server echoes each settings write on the gateway with the settings of its
/// answer, and an echo may come after the answer to a later write. A custom status set and
/// cleared, with both echoes late, never comes back: no op 3 shows it again.
#[test]
fn late_echoes_of_own_writes_change_nothing() {
    let mut app = fresh();
    let with = |custom: Value| {
        let mut settings = fixture_settings();
        settings["custom_status"] = custom;
        UserSettings::from(settings)
    };
    let raiding = with(
        json!({ "text": "raiding", "expires_at": null, "emoji_id": null,
        "emoji_name": null }),
    );
    let cleared = with(Value::Null);
    let set = user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "raiding".to_owned(),
            emoji: None,
            clear_after: None,
        })),
    );
    assert_eq!(op3s(&set).len(), 1);
    let answered = app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: patches(&set)[0].0,
        settings: Box::new(raiding.clone()),
    }));
    assert!(op3s(&answered).is_empty(), "{answered:?}");
    let clear = user(&mut app, UserAction::SetCustomStatus(None));
    let cleared_op = op3s(&clear);
    assert_eq!(cleared_op.len(), 1);
    assert_eq!(cleared_op[0].custom_status, None);
    let answered = app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: patches(&clear)[0].0,
        settings: Box::new(cleared.clone()),
    }));
    assert!(op3s(&answered).is_empty(), "{answered:?}");

    // The echo of the first write, after the answer to the second: older than that answer.
    let late = app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        raiding,
    )));
    assert!(
        op3s(&late).is_empty(),
        "the cleared status came back: {late:?}"
    );
    assert_eq!(app.presence.me.custom, None);
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        cleared,
    )));
    assert!(op3s(&effects).is_empty(), "{effects:?}");

    // Another device's change afterwards is taken as before.
    let phone = with(
        json!({ "text": "on the phone", "expires_at": null, "emoji_id": null,
        "emoji_name": null }),
    );
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(phone)));
    let ops = op3s(&effects);
    assert_eq!(ops.len(), 1, "{effects:?}");
    assert_eq!(
        ops[0]
            .custom_status
            .as_ref()
            .and_then(|custom| custom.text.as_deref()),
        Some("on the phone")
    );
}

/// #1169: the answer to another writer's settings `PATCH` (a chat setting here) does not end
/// a custom status write still on its way. Before, any answer dropped the oldest presence
/// write, so the status shown went back to the server's older word (an op 3 without it)
/// until its own answer came.
#[test]
fn another_writers_answer_leaves_a_pending_custom_status() {
    let mut app = fresh();
    let set = user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "raiding".to_owned(),
            emoji: None,
            clear_after: None,
        })),
    );
    let ops = op3s(&set);
    assert_eq!(ops.len(), 1, "{set:?}");
    let status_write = patches(&set)[0].0;
    // A chat setting while the status is on its way, answered first, by settings that do
    // not have the status yet.
    let other = user(
        &mut app,
        UserAction::SetChatSetting(flaxative_core::chat::ChatSettingChange::RenderEmbeds(false)),
    );
    let (other_write, patch) = patches(&other)
        .into_iter()
        .next()
        .expect("the chat setting's write");
    assert_eq!(patch.render_embeds, Some(false));
    assert_ne!(other_write, status_write);
    let mut before = UserSettings::from(fixture_settings());
    before.apply(&patch);
    let answered = app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: other_write,
        settings: Box::new(before.clone()),
    }));
    assert!(
        op3s(&answered).is_empty(),
        "the custom status flickered: {answered:?}"
    );
    assert_eq!(
        app.presence
            .me
            .custom
            .as_ref()
            .and_then(|custom| custom.text.as_deref()),
        Some("raiding")
    );
    // Its own answer ends it, with nothing new to send.
    let mut after = before;
    after.apply(&patches(&set)[0].1);
    let answered = app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: status_write,
        settings: Box::new(after),
    }));
    assert!(op3s(&answered).is_empty(), "{answered:?}");
    assert_eq!(
        app.presence
            .me
            .custom
            .as_ref()
            .and_then(|custom| custom.text.as_deref()),
        Some("raiding")
    );
    // A failure of its write would no longer undo it: it is the server's word now.
    let failed = app.apply(CoreEvent::EffectFailed {
        id: status_write,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(op3s(&failed).is_empty(), "{failed:?}");
}

#[test]
fn op3_not_resent_by_core_on_resume() {
    let mut app = fresh();
    for event in [
        CoreEvent::GatewayState(GatewayState::Reconnecting),
        CoreEvent::GatewayState(GatewayState::Resuming),
        CoreEvent::Gateway(GatewayEvent::Resumed),
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: "s2".to_owned(),
        }),
    ] {
        let effects = app.apply(event.clone());
        assert!(op3s(&effects).is_empty(), "{event:?}: {effects:?}");
    }
    // A new session with the same settings: the gateway machine identified with the
    // remembered presence, but a frame handed over after IDENTIFY and before READY never
    // reached the server, so the core sends its frame once after every READY (#1154), and
    // only once.
    let before = app.presence.me.last_sent.clone();
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(fixture_settings()),
    ))));
    assert_eq!(op3s(&effects).len(), 1, "{effects:?}");
    assert_eq!(app.presence.me.last_sent, before, "the same frame");
    let effects = app.apply(CoreEvent::Idle(IdleState {
        idle_for: Duration::ZERO,
    }));
    assert!(op3s(&effects).is_empty(), "only once: {effects:?}");

    // A change while disconnected is still handed to the gateway (which remembers it).
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Idle,
            duration: None,
        },
    );
    assert_eq!(op3s(&effects).len(), 1);
}

#[test]
fn expired_custom_status_hidden() {
    let mut settings: Value =
        serde_json::from_str(STATUS_SETTINGS).expect("status settings fixture");
    // No status reset to get in the way.
    settings["status_resets_at"] = Value::Null;
    settings["status_resets_to"] = Value::Null;
    let (mut app, effects) = app_with(settings);
    assert!(presence::custom_status(&app, ME).is_some());
    // Timed for its expiry (2026-11-15T18:00Z, a day later).
    let (timer, _) = timers(&effects)
        .into_iter()
        .find(|(_, after)| *after == Duration::from_secs(86_400))
        .expect("custom status expiry timer");
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-15T18:00:00.000Z")));
    assert_eq!(presence::custom_status(&app, ME), None);
    // The timer re-renders and the presence follows; nothing is written.
    let effects = app.apply(CoreEvent::Timer(timer));
    assert!(patches(&effects).is_empty(), "{effects:?}");
    assert_eq!(op3_json(&effects)[0]["custom_status"], Value::Null);

    // Someone else's, from their presence.
    let frame: Value = serde_json::from_str(PRESENCE_CUSTOM).expect("presence fixture");
    let ada: Presence = serde_json::from_value(frame["d"].clone()).expect("presence");
    let mut app = fresh();
    app.apply(CoreEvent::Gateway(GatewayEvent::PresenceUpdate(Box::new(
        ada,
    ))));
    assert_eq!(
        presence::custom_status(&app, ADA),
        Some(CustomStatusView {
            text: Some("heads down".to_owned()),
            emoji: Some(EmojiRef::Custom {
                id: Snowflake(1_554_245_950_000_000_001),
                name: "blobfocus".to_owned(),
                animated: true,
            }),
            expires_at: Some(at("2026-11-15T18:00:00.000Z")),
        })
    );
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-15T18:00:00.001Z")));
    assert_eq!(presence::custom_status(&app, ADA), None);
}

#[test]
fn failure_reverts_status() {
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: Some(StatusDuration::Hours(1)),
        },
    );
    let (id, _) = patches(&effects)[0].clone();
    assert_eq!(app.presence.me.chosen, UserStatus::Dnd);
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(app.presence.me.chosen, UserStatus::Online);
    assert_eq!(app.presence.me.resets_at, None);
    assert_eq!(op3s(&effects)[0].status, UserStatus::Online);
    assert!(patches(&effects).is_empty(), "a failure is not retried");

    // A custom status too.
    let effects = user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "brb".to_owned(),
            emoji: None,
            clear_after: None,
        })),
    );
    let (id, _) = patches(&effects)[0].clone();
    assert!(presence::custom_status(&app, ME).is_some());
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(presence::custom_status(&app, ME), None);
}

#[test]
fn custom_status_in_rows() {
    let frame: Value = serde_json::from_str(PRESENCE_CUSTOM).expect("presence fixture");
    let ada: Presence = serde_json::from_value(frame["d"].clone()).expect("presence");
    let mut app = fresh();
    app.apply(CoreEvent::Gateway(GatewayEvent::PresenceUpdate(Box::new(
        ada,
    ))));
    let view = presence::custom_status(&app, ADA);
    assert!(view.is_some());
    // The DM row and the profile popout carry it.
    assert_eq!(
        sidebar::dm_row(&app, DM).expect("dm row").custom_status,
        view
    );
    user(
        &mut app,
        UserAction::OpenProfile {
            user_id: ADA,
            guild_id: None,
            anchor: flaxative_core::ProfileAnchor::default(),
        },
    );
    let popout = profile::popout(&app).expect("profile popout");
    assert_eq!(popout.custom_status, view);
    // A presence without one clears it.
    let mut plain: Presence = serde_json::from_value(frame["d"].clone()).expect("presence");
    plain.custom_status = None;
    app.apply(CoreEvent::Gateway(GatewayEvent::PresenceUpdate(Box::new(
        plain,
    ))));
    assert_eq!(presence::custom_status(&app, ADA), None);
    // Going offline forgets it.
    let mut gone: Presence = serde_json::from_value(frame["d"].clone()).expect("presence");
    gone.status = UserStatus::Offline;
    app.apply(CoreEvent::Gateway(GatewayEvent::PresenceUpdate(Box::new(
        gone,
    ))));
    assert_eq!(presence::custom_status(&app, ADA), None);
}

#[test]
fn own_status_shows_idle() {
    let mut app = fresh();
    idle_for(&mut app, 700);
    assert_eq!(
        flaxative_core::selectors::members::status_of(&app, ME),
        UserStatus::Idle
    );
}

#[test]
fn logout_forgets_own_presence() {
    let mut app = fresh();
    user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: None,
        },
    );
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.presence.me, flaxative_core::OwnPresence::default());
    assert!(app.presence.custom_by_user.is_empty());
}

#[test]
fn malformed_settings_never_panic() {
    for settings in [
        json!({"status": 7, "custom_status": "nope", "status_resets_at": "yesterday"}),
        json!({"custom_status": {"text": 5, "emoji_id": "x"}, "afk_timeout": -3}),
        json!(null),
        json!([]),
    ] {
        let (app, _) = app_with(settings);
        let _ = presence::status_popout(&app);
        let _ = presence::custom_status_modal(&app);
        let _ = presence::custom_status(&app, ME);
    }
    let _ = CustomStatus::default();
}
