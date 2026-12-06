//! Channel reorder (Server administration plan, Task 18; spec §3.8, §6.2 "Reorder").
//!
//! The bodies are written from the original's `createChannelMoveOperation`
//! (`app/…/layout/utils/ChannelMoveOperation.ts`), with the drop results its
//! `ChannelReorderStateMachine.ts` and `NullSpaceDropIndicator.tsx` produce, and the request
//! from `feat/guild/commands/GuildCommands.ts` (`moveChannel`, `channelMovePayload`,
//! `retries: 5`).

use std::collections::BTreeSet;
use std::time::Duration;

use flaxative_core::admin::reorder::{self, CATEGORY_FULL_TEXT, MAX_CATEGORY_CHANNELS};
use flaxative_core::admin::{AdminAction, ChannelMove, MoveTarget};
use flaxative_core::ids::{EffectId, TimerId};
use flaxative_core::selectors::{SidebarSection, channel_tree, drop_accepted};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, UserAction,
};
use fluxer_proto::models::ChannelPosition;
use fluxer_proto::{
    GatewayEvent, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Snowflake, WellKnown,
};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user (Charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test guild and someone else who owns it when the user does not.
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const OTHER_OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);
/// The user's role when the user is not the owner.
const MY_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);

// The layout, in the original's order (`sortChannelsForOrdering`):
//   R1 (text, no category)
//   CAT_A: A1 (text), A2 (text), AV (voice)
//   CAT_B: B1 (text), BV (voice)
//   CAT_C: (empty)
const R1: Snowflake = Snowflake(1_533_700_000_000_000_001);
const CAT_A: Snowflake = Snowflake(1_533_700_000_000_000_010);
const A1: Snowflake = Snowflake(1_533_700_000_000_000_011);
const A2: Snowflake = Snowflake(1_533_700_000_000_000_012);
const AV: Snowflake = Snowflake(1_533_700_000_000_000_013);
const CAT_B: Snowflake = Snowflake(1_533_700_000_000_000_020);
const B1: Snowflake = Snowflake(1_533_700_000_000_000_021);
const BV: Snowflake = Snowflake(1_533_700_000_000_000_022);
const CAT_C: Snowflake = Snowflake(1_533_700_000_000_000_030);

const ALL: [Snowflake; 9] = [R1, CAT_A, A1, A2, AV, CAT_B, B1, BV, CAT_C];
const CATEGORIES: [Snowflake; 3] = [CAT_A, CAT_B, CAT_C];

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

/// A store that is logged in and has received `READY`.
fn ready_app() -> App {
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
    let ready: ReadyPayload = serde_json::from_value(frame(READY)).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// A guild channel as the server sends it (`ChannelResponse`).
fn channel(id: Snowflake, kind: u16, position: i32, parent: Option<Snowflake>) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": format!("channel-{}", id.0 % 1000),
        "topic": null,
        "type": kind,
        "position": position,
        "parent_id": parent.map(|parent| parent.0.to_string()),
        "last_message_id": null,
        "permission_overwrites": [],
        "nsfw": false,
        "rate_limit_per_user": 0
    })
}

fn layout() -> Vec<Value> {
    vec![
        channel(R1, 0, 0, None),
        channel(CAT_A, 4, 1, None),
        channel(A1, 0, 0, Some(CAT_A)),
        channel(A2, 0, 1, Some(CAT_A)),
        channel(AV, 2, 2, Some(CAT_A)),
        channel(CAT_B, 4, 2, None),
        channel(B1, 0, 0, Some(CAT_B)),
        channel(BV, 2, 1, Some(CAT_B)),
        channel(CAT_C, 4, 3, None),
    ]
}

/// The test guild with `channels`; the user owns it, or (`owner == false`) holds one role
/// with `permissions`.
fn guild(channels: Vec<Value>, owner: bool, permissions: Permissions) -> GuildReadyData {
    let member = |id: Snowflake, roles: Vec<String>| {
        json!({
            "user": {
                "id": id.0.to_string(),
                "username": format!("user{}", id.0 % 1000),
                "discriminator": "0000",
                "global_name": null,
                "avatar": null,
                "avatar_color": null,
                "bot": false,
                "system": false,
                "flags": 0
            },
            "nick": null,
            "avatar": null,
            "roles": roles,
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
            "communication_disabled_until": null
        })
    };
    let role = |id: Snowflake, position: i32, permissions: Permissions| {
        json!({
            "id": id.0.to_string(),
            "name": format!("role-{}", id.0 % 1000),
            "color": 0,
            "position": position,
            "hoist_position": null,
            "permissions": permissions.bits().to_string(),
            "hoist": false,
            "mentionable": false,
            "icon": null,
            "unicode_emoji": null
        })
    };
    let owner_id = if owner { ME } else { OTHER_OWNER };
    let snapshot = json!({
        "id": GUILD.0.to_string(),
        "properties": {
            "id": GUILD.0.to_string(),
            "name": "Forked",
            "icon": null,
            "banner": null,
            "owner_id": owner_id.0.to_string(),
            "system_channel_id": null,
            "system_channel_flags": 0,
            "afk_channel_id": null,
            "afk_timeout": 300,
            "features": [],
            "verification_level": 0,
            "mfa_level": 0,
            "explicit_content_filter": 0,
            "default_message_notifications": 0
        },
        "roles": [
            role(GUILD, 0, Permissions::VIEW_CHANNEL),
            role(MY_ROLE, 1, permissions),
        ],
        "members": [
            member(ME, if owner { vec![] } else { vec![MY_ROLE.0.to_string()] }),
            member(OTHER_OWNER, vec![]),
        ],
        "channels": channels,
        "member_count": 2
    });
    serde_json::from_value(snapshot).expect("guild snapshot")
}

fn app_with(channels: Vec<Value>, owner: bool, permissions: Permissions) -> App {
    let mut app = ready_app();
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild(channels, owner, permissions),
    ))));
    app
}

/// The user owns the test guild with [`layout`].
fn owner_app() -> App {
    app_with(layout(), true, Permissions::empty())
}

fn mv(channel: Snowflake, target: MoveTarget) -> ChannelMove {
    ChannelMove { channel, target }
}

fn drop_channel(app: &mut App, channel: Snowflake, target: MoveTarget) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::MoveChannel(mv(channel, target)),
    )))
}

/// The positions requests among `effects`, with their ids.
fn position_requests(effects: &[Effect]) -> Vec<(EffectId, Snowflake, Vec<ChannelPosition>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::UpdateChannelPositions {
                        guild_id,
                        positions,
                    },
            } => Some((*id, *guild_id, positions.clone())),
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

/// The body the original sends, as JSON.
fn body(
    id: Snowflake,
    parent: Option<Snowflake>,
    preceding: Option<Snowflake>,
    position: i32,
) -> Value {
    json!({
        "id": id.0.to_string(),
        "parent_id": parent.map(|parent| parent.0.to_string()),
        "preceding_sibling_id": preceding.map(|preceding| preceding.0.to_string()),
        "lock_permissions": false,
        "position": position
    })
}

/// The sidebar as (category, rows).
fn tree(sections: &[SidebarSection]) -> Vec<(Option<Snowflake>, Vec<Snowflake>)> {
    sections
        .iter()
        .map(|section| {
            (
                section.category.as_ref().map(|category| category.id),
                section.channels.iter().map(|channel| channel.id).collect(),
            )
        })
        .collect()
}

fn store_tree() -> Vec<(Option<Snowflake>, Vec<Snowflake>)> {
    vec![
        (None, vec![R1]),
        (Some(CAT_A), vec![A1, A2, AV]),
        (Some(CAT_B), vec![B1, BV]),
        (Some(CAT_C), vec![]),
    ]
}

#[test]
fn move_operations() {
    use MoveTarget::{After, Before, IntoCategory, NoCategory};
    let app = owner_app();
    // (what, dragged, target, body).
    let rows: Vec<(&str, Snowflake, MoveTarget, Value)> = vec![
        (
            "within a category, down",
            A1,
            After(A2),
            body(A1, Some(CAT_A), Some(A2), 1),
        ),
        (
            "within a category, to the first position",
            A2,
            Before(A1),
            body(A2, Some(CAT_A), None, 0),
        ),
        (
            "to another category, after a channel",
            A1,
            After(B1),
            body(A1, Some(CAT_B), Some(B1), 1),
        ),
        (
            "a voice channel dropped above a text channel lands after the text channels",
            AV,
            Before(B1),
            body(AV, Some(CAT_B), Some(B1), 1),
        ),
        (
            "onto a category: a text channel lands before its voice channels",
            A1,
            IntoCategory(CAT_B),
            body(A1, Some(CAT_B), Some(B1), 1),
        ),
        (
            "onto an empty category",
            A2,
            IntoCategory(CAT_C),
            body(A2, Some(CAT_C), None, 0),
        ),
        (
            "out of any category (the space above the first category)",
            A1,
            NoCategory,
            body(A1, None, None, 0),
        ),
        (
            "before a channel without a category",
            A1,
            Before(R1),
            body(A1, None, None, 0),
        ),
        (
            "after a channel without a category",
            A1,
            After(R1),
            body(A1, None, Some(R1), 1),
        ),
        (
            "a category before a category",
            CAT_C,
            Before(CAT_A),
            body(CAT_C, None, Some(R1), 1),
        ),
        (
            "a category after a category: after its channels",
            CAT_A,
            After(CAT_B),
            body(CAT_A, None, Some(CAT_B), 2),
        ),
        (
            "a category to the first position",
            CAT_A,
            NoCategory,
            body(CAT_A, None, None, 0),
        ),
        (
            "a category to the last position",
            CAT_A,
            After(CAT_C),
            body(CAT_A, None, Some(CAT_C), 3),
        ),
    ];
    for (what, dragged, target, expected) in rows {
        let operation = reorder::operation(&app, &mv(dragged, target))
            .unwrap_or_else(|| panic!("{what}: no operation"));
        assert_eq!(
            serde_json::to_value(operation).expect("body"),
            expected,
            "{what}"
        );
    }

    // Drops the original refuses (`getChannelDropBlockedReason`) or cannot place.
    let refused: [(&str, Snowflake, MoveTarget); 6] = [
        ("onto itself", A1, Before(A1)),
        ("a text channel next to a voice channel", A1, Before(AV)),
        (
            "a category next to a channel of a category",
            CAT_B,
            After(A1),
        ),
        ("a category into a category", CAT_C, IntoCategory(CAT_A)),
        (
            "into something that is not a category",
            A1,
            IntoCategory(R1),
        ),
        ("an unknown channel", Snowflake(42), NoCategory),
    ];
    for (what, dragged, target) in refused {
        assert_eq!(
            reorder::operation(&app, &mv(dragged, target)),
            None,
            "{what}"
        );
        assert!(!drop_accepted(&app, dragged, target), "{what}");
    }
    assert!(drop_accepted(&app, A1, After(A2)));
    assert!(drop_accepted(&app, AV, Before(B1)));
    assert!(drop_accepted(&app, CAT_A, After(CAT_B)));
}

#[test]
fn category_never_gets_a_parent() {
    let app = owner_app();
    let targets = ALL
        .iter()
        .flat_map(|&id| {
            [
                MoveTarget::Before(id),
                MoveTarget::After(id),
                MoveTarget::IntoCategory(id),
            ]
        })
        .chain([MoveTarget::NoCategory]);
    for target in targets {
        for category in CATEGORIES {
            if let Some(operation) = reorder::operation(&app, &mv(category, target)) {
                assert_eq!(operation.parent_id, Some(None), "{category:?} {target:?}");
            }
        }
    }
}

#[test]
fn noop_sends_nothing() {
    let mut app = owner_app();
    let noops = [
        (A1, MoveTarget::Before(A2)),
        (A2, MoveTarget::After(A1)),
        (CAT_A, MoveTarget::After(R1)),
        (R1, MoveTarget::NoCategory),
        (B1, MoveTarget::IntoCategory(CAT_B)),
    ];
    for (dragged, target) in noops {
        assert_eq!(reorder::operation(&app, &mv(dragged, target)), None);
        let effects = drop_channel(&mut app, dragged, target);
        assert!(effects.is_empty(), "{dragged:?} {target:?}: {effects:?}");
        assert!(app.admin.reorder.is_none());
    }
}

#[test]
fn pending_order_shown_then_dropped_on_bulk_event() {
    let mut app = owner_app();
    assert_eq!(tree(&channel_tree(&app, GUILD)), store_tree());

    let effects = drop_channel(&mut app, A1, MoveTarget::After(B1));
    let requests = position_requests(&effects);
    assert_eq!(requests.len(), 1);
    let (_, guild_id, positions) = &requests[0];
    assert_eq!(*guild_id, GUILD);
    assert_eq!(
        serde_json::to_value(positions).expect("body"),
        json!([body(A1, Some(CAT_B), Some(B1), 1)])
    );
    // The new order is shown at once.
    let moved = vec![
        (None, vec![R1]),
        (Some(CAT_A), vec![A2, AV]),
        (Some(CAT_B), vec![B1, A1, BV]),
        (Some(CAT_C), vec![]),
    ];
    assert_eq!(tree(&channel_tree(&app, GUILD)), moved);
    // The store itself is unchanged until the server says so.
    assert_eq!(app.channels.by_id[&A1].parent_id, Some(CAT_A));

    // The 204 alone keeps the pending order.
    app.apply(CoreEvent::Api(ApiResult::ChannelPositionsUpdated {
        guild_id: GUILD,
    }));
    assert!(app.admin.reorder.is_some());

    // `CHANNEL_UPDATE_BULK` with the server's order replaces it.
    let bulk = json!({
        "channels": [
            channel(A1, 0, 1, Some(CAT_B)),
            channel(BV, 2, 2, Some(CAT_B)),
            channel(A2, 0, 0, Some(CAT_A)),
            channel(AV, 2, 1, Some(CAT_A)),
        ]
    });
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_UPDATE_BULK", bulk).expect("bulk event"),
    ));
    assert!(app.admin.reorder.is_none());
    assert_eq!(app.channels.by_id[&A1].parent_id, Some(CAT_B));
    assert_eq!(tree(&channel_tree(&app, GUILD)), moved);
}

#[test]
fn pending_order_dropped_after_ten_seconds() {
    let mut app = owner_app();
    let effects = drop_channel(&mut app, A1, MoveTarget::NoCategory);
    let timers = timers(&effects);
    assert_eq!(timers.len(), 1);
    let (timeout, after) = timers[0];
    assert_eq!(after, Duration::from_secs(10));
    assert_ne!(tree(&channel_tree(&app, GUILD)), store_tree());
    // Someone else's timer changes nothing.
    app.apply(CoreEvent::Timer(TimerId(timeout.0 + 1000)));
    assert!(app.admin.reorder.is_some());
    app.apply(CoreEvent::Timer(timeout));
    assert!(app.admin.reorder.is_none());
    assert_eq!(tree(&channel_tree(&app, GUILD)), store_tree());
    assert_eq!(app.admin.error, None);
}

#[test]
fn bulk_event_without_the_moved_channel_keeps_the_pending_order() {
    let mut app = owner_app();
    drop_channel(&mut app, A1, MoveTarget::NoCategory);
    let bulk = json!({ "channels": [channel(B1, 0, 0, Some(CAT_B))] });
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_UPDATE_BULK", bulk).expect("bulk event"),
    ));
    assert!(app.admin.reorder.is_some());
}

#[test]
fn failure_restores_order_and_shows_text() {
    let mut app = owner_app();
    let effects = drop_channel(&mut app, A1, MoveTarget::IntoCategory(CAT_B));
    let (id, _, _) = position_requests(&effects)[0].clone();
    assert_ne!(tree(&channel_tree(&app, GUILD)), store_tree());
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("MAX_CATEGORY_CHANNELS".to_owned()),
            message: "Maximum number of channels in category reached".to_owned(),
        },
    });
    assert!(position_requests(&effects).is_empty());
    assert!(app.admin.reorder.is_none());
    assert_eq!(tree(&channel_tree(&app, GUILD)), store_tree());
    assert_eq!(
        app.admin.error.as_deref(),
        Some("This category already contains the maximum of 50 channels.")
    );
    assert_eq!(app.admin.error.as_deref(), Some(CATEGORY_FULL_TEXT));

    // Any other refusal restores the order without a text, as the original (it rethrows).
    app.admin.error = None;
    let effects = drop_channel(&mut app, A1, MoveTarget::NoCategory);
    let (id, _, _) = position_requests(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some("MISSING_PERMISSIONS".to_owned()),
            message: "Missing permissions".to_owned(),
        },
    });
    assert!(app.admin.reorder.is_none());
    assert_eq!(tree(&channel_tree(&app, GUILD)), store_tree());
    assert_eq!(app.admin.error, None);
}

#[test]
fn retries_up_to_five() {
    let mut app = owner_app();
    let effects = drop_channel(&mut app, A1, MoveTarget::After(B1));
    let (mut id, _, first) = position_requests(&effects)[0].clone();
    let mut delays = Vec::new();
    for attempt in 1..=5 {
        let effects = app.apply(CoreEvent::EffectFailed {
            id,
            error: if attempt == 3 {
                CoreError::Http {
                    status: 502,
                    code: None,
                    message: "Bad Gateway".to_owned(),
                }
            } else {
                CoreError::Network("connection reset".to_owned())
            },
        });
        assert!(position_requests(&effects).is_empty(), "waits first");
        assert!(
            app.admin.reorder.is_some(),
            "still pending on attempt {attempt}"
        );
        let retry = timers(&effects);
        assert_eq!(retry.len(), 1);
        delays.push(retry[0].1);
        let effects = app.apply(CoreEvent::Timer(retry[0].0));
        let requests = position_requests(&effects);
        assert_eq!(requests.len(), 1, "resent on attempt {attempt}");
        assert_eq!(requests[0].2, first, "the same body");
        id = requests[0].0;
    }
    // The original's backoff (`RestTransport.ts` `computeBackoffMs`, without its jitter).
    assert_eq!(delays, [1, 2, 4, 8, 16].map(Duration::from_secs).to_vec());
    // The sixth failure is final.
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection reset".to_owned()),
    });
    assert!(position_requests(&effects).is_empty());
    assert!(timers(&effects).is_empty());
    assert!(app.admin.reorder.is_none());
    assert_eq!(tree(&channel_tree(&app, GUILD)), store_tree());

    // A rate limit waits what the server asked.
    let effects = drop_channel(&mut app, A1, MoveTarget::After(B1));
    let (id, _, _) = position_requests(&effects)[0].clone();
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: Duration::from_millis(2500),
        },
    });
    assert_eq!(timers(&effects)[0].1, Duration::from_millis(2500));

    // A refusal is not retried.
    let mut app = owner_app();
    let effects = drop_channel(&mut app, A1, MoveTarget::After(B1));
    let (id, _, _) = position_requests(&effects)[0].clone();
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "Invalid form body".to_owned(),
        },
    });
    assert!(timers(&effects).is_empty());
    assert!(app.admin.reorder.is_none());
}

#[test]
fn category_full_refused_locally() {
    assert_eq!(MAX_CATEGORY_CHANNELS, 50);
    let mut channels = layout();
    // CAT_C holds the maximum.
    for index in 0..50 {
        channels.push(channel(
            Snowflake(1_533_800_000_000_000_000 + index),
            0,
            i32::try_from(index).expect("index"),
            Some(CAT_C),
        ));
    }
    let mut app = app_with(channels, true, Permissions::empty());
    let effects = drop_channel(&mut app, A1, MoveTarget::IntoCategory(CAT_C));
    assert!(position_requests(&effects).is_empty(), "{effects:?}");
    assert!(app.admin.reorder.is_none());
    assert_eq!(app.admin.error.as_deref(), Some(CATEGORY_FULL_TEXT));

    // Moving inside the full category is still allowed.
    app.admin.error = None;
    let first = Snowflake(1_533_800_000_000_000_000);
    let second = Snowflake(1_533_800_000_000_000_001);
    let effects = drop_channel(&mut app, first, MoveTarget::After(second));
    assert_eq!(position_requests(&effects).len(), 1);
    assert_eq!(app.admin.error, None);
}

#[test]
fn not_draggable_without_manage_channels() {
    // A member without MANAGE_CHANNELS: nothing is draggable and a drop sends nothing.
    let mut app = app_with(layout(), false, Permissions::empty());
    let sections = channel_tree(&app, GUILD);
    assert_eq!(tree(&sections), store_tree());
    for section in &sections {
        assert!(!section.category_draggable);
        assert!(section.draggable.is_empty());
    }
    assert!(!reorder::draggable(&app, A1));
    assert!(!drop_accepted(&app, A1, MoveTarget::After(A2)));
    let effects = drop_channel(&mut app, A1, MoveTarget::After(A2));
    assert!(effects.is_empty());
    assert!(app.admin.reorder.is_none());

    // With MANAGE_CHANNELS every row and category is draggable.
    let app = app_with(layout(), false, Permissions::MANAGE_CHANNELS);
    for section in &channel_tree(&app, GUILD) {
        assert!(section.category.is_none() || section.category_draggable);
        let rows: BTreeSet<Snowflake> = section.channels.iter().map(|row| row.id).collect();
        assert_eq!(section.draggable, rows);
    }

    // MANAGE_CHANNELS through one channel's override makes that row alone draggable
    // (`ChannelItem.tsx`: `Permission.can(MANAGE_CHANNELS, channel)`).
    let mut channels = layout();
    channels[3]["permission_overwrites"] = json!([{
        "id": MY_ROLE.0.to_string(),
        "type": 0,
        "allow": Permissions::MANAGE_CHANNELS.bits().to_string(),
        "deny": "0"
    }]);
    let mut app = app_with(channels, false, Permissions::empty());
    let draggable: BTreeSet<Snowflake> = channel_tree(&app, GUILD)
        .iter()
        .flat_map(|section| section.draggable.iter().copied())
        .collect();
    assert_eq!(draggable, BTreeSet::from([A2]));
    assert!(reorder::draggable(&app, A2));
    assert!(!reorder::draggable(&app, A1));
    let effects = drop_channel(&mut app, A2, MoveTarget::Before(A1));
    assert_eq!(position_requests(&effects).len(), 1);
}

/// One drop of the property test: indexes into [`ALL`].
#[derive(Clone, Copy, Debug)]
struct Dropped {
    dragged: usize,
    kind: u8,
    target: usize,
}

fn target_of(drop: Dropped, ids: &[Snowflake]) -> MoveTarget {
    let target = ids[drop.target % ids.len()];
    match drop.kind % 4 {
        0 => MoveTarget::Before(target),
        1 => MoveTarget::After(target),
        2 => MoveTarget::IntoCategory(target),
        _ => MoveTarget::NoCategory,
    }
}

/// What the server announces after a reorder: every channel with the order the sidebar
/// showed (root rows, then categories, each section numbered from 0).
fn server_bulk(sections: &[SidebarSection]) -> Value {
    let mut channels = Vec::new();
    let mut root = 0;
    for section in sections {
        let parent = section.category.as_ref().map(|category| category.id);
        if let Some(category) = &section.category {
            channels.push(channel(category.id, 4, root, None));
            root += 1;
        }
        for (index, row) in section.channels.iter().enumerate() {
            let position = match parent {
                Some(_) => i32::try_from(index).expect("index"),
                None => {
                    root += 1;
                    root - 1
                }
            };
            channels.push(channel(row.id, u16::from(row.r#type), position, parent));
        }
    }
    json!({ "channels": channels })
}

proptest! {
    #[test]
    fn any_sequence_of_drops_yields_a_valid_order(
        drops in proptest::collection::vec(
            (0usize..9, 0u8..4, 0usize..9).prop_map(|(dragged, kind, target)| Dropped {
                dragged,
                kind,
                target,
            }),
            1..12,
        )
    ) {
        let mut app = owner_app();
        for drop in drops {
            let dragged = ALL[drop.dragged];
            let target = target_of(drop, &ALL);
            let effects = drop_channel(&mut app, dragged, target);
            let requests = position_requests(&effects);
            prop_assert!(requests.len() <= 1);
            let sections = channel_tree(&app, GUILD);
            // Every channel is listed exactly once, categories as headers.
            let mut seen: Vec<Snowflake> = Vec::new();
            for section in &sections {
                if let Some(category) = &section.category {
                    seen.push(category.id);
                }
                // Text-like rows come before voice rows.
                let kinds: Vec<bool> = section
                    .channels
                    .iter()
                    .map(|row| row.r#type == fluxer_proto::ChannelType::GuildVoice)
                    .collect();
                let mut sorted = kinds.clone();
                sorted.sort_unstable();
                prop_assert_eq!(kinds, sorted);
                seen.extend(section.channels.iter().map(|row| row.id));
            }
            seen.sort_unstable();
            let mut all = ALL.to_vec();
            all.sort_unstable();
            prop_assert_eq!(&seen, &all);
            if let Some((_, _, positions)) = requests.first() {
                let position = positions[0];
                prop_assert_eq!(position.id, dragged);
                prop_assert_eq!(position.lock_permissions, Some(false));
                // The sidebar shows the moved channel where the body puts it.
                let Some(Some(parent)) = position.parent_id else {
                    prop_assert!(position.parent_id == Some(None));
                    let shown = sections
                        .iter()
                        .find(|section| section.category.as_ref().is_some_and(|c| c.id == dragged)
                            || (section.category.is_none()
                                && section.channels.iter().any(|row| row.id == dragged)));
                    prop_assert!(shown.is_some());
                    app.apply(CoreEvent::Gateway(
                        GatewayEvent::from_dispatch("CHANNEL_UPDATE_BULK", server_bulk(&sections))
                            .expect("bulk event"),
                    ));
                    prop_assert!(app.admin.reorder.is_none());
                    continue;
                };
                let section = sections
                    .iter()
                    .find(|section| section.category.as_ref().is_some_and(|c| c.id == parent));
                prop_assert!(section.is_some());
                let rows: Vec<Snowflake> =
                    section.into_iter().flat_map(|s| s.channels.iter().map(|row| row.id)).collect();
                let index = rows.iter().position(|row| *row == dragged);
                prop_assert!(index.is_some());
                let index = index.unwrap_or_default();
                let preceding = index.checked_sub(1).map(|before| rows[before]);
                prop_assert_eq!(position.preceding_sibling_id, Some(preceding));
                prop_assert_eq!(position.position, Some(i32::try_from(index).unwrap_or(-1)));
                app.apply(CoreEvent::Gateway(
                    GatewayEvent::from_dispatch("CHANNEL_UPDATE_BULK", server_bulk(&sections))
                        .expect("bulk event"),
                ));
                prop_assert!(app.admin.reorder.is_none());
                prop_assert_eq!(tree(&channel_tree(&app, GUILD)), tree(&sections));
            }
        }
    }
}
