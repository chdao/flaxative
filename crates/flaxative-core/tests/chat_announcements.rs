//! Announcement channels (Text chat plan, Task 40; spec §18.2.4): who may publish
//! (`canCrosspostMessage`), the confirm Shift skips, "Published", the publish nudge under the
//! user's newest unpublished message, Follow and its targets, and the crosspost source card.
//! Driven only through `App::apply` and the selectors.

use flaxative_core::chat::announcements::{
    ALREADY_PUBLISHED, MESSAGE_PUBLISHED, SourceCard, announcement_actions, can_crosspost,
    can_follow, crosspost_card, crosspost_nudge, follow_targets,
};
use flaxative_core::chat::{Confirm, MessageAction};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    LocalSettings, PersistOp, PersistResult, UserAction,
};
use fluxer_proto::models::{CrosspostSource, FollowChannelRequest, FollowedChannel};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const CROSSPOST_MESSAGE: &str = include_str!("../../../fixtures/rest/crosspost_message.json");
const CROSSPOST_SOURCE: &str = include_str!("../../../fixtures/rest/crosspost_source.json");
const FOLLOWED_CHANNEL: &str = include_str!("../../../fixtures/rest/followed_channel.json");

const ME: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The announcement channel of the `READY` fixture.
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const VOICE: Snowflake = Snowflake(1_554_245_927_860_961_280);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
const M1: Snowflake = Snowflake(1_554_260_000_000_000_001);
const M2: Snowflake = Snowflake(1_554_260_000_000_000_002);
const M3: Snowflake = Snowflake(1_554_260_000_000_000_003);
const M4: Snowflake = Snowflake(1_554_260_000_000_000_004);

/// `@everyone` of the fixture: VIEW_CHANNEL, SEND_MESSAGES, READ_MESSAGE_HISTORY, CONNECT.
const EVERYONE: u64 = 1_117_184;
const VIEW_ONLY: u64 = 1024 | 65_536;
const MANAGE_MESSAGES: u64 = 1 << 13;
const MANAGE_WEBHOOKS: u64 = 1 << 29;

/// A `READY` where the user owns the guild, or is a member whose `@everyone` and moderator
/// role have these permissions.
fn ready(owner: bool, everyone: u64, moderators: u64) -> ReadyPayload {
    let mut frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let guild = &mut frame["d"]["guilds"][0];
    if !owner {
        guild["properties"]["owner_id"] = json!(ADA.to_string());
    }
    for role in guild["roles"].as_array_mut().expect("roles") {
        role["permissions"] = if role["id"] == json!(GUILD.to_string()) {
            json!(everyone.to_string())
        } else {
            json!(moderators.to_string())
        };
    }
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn app_with(ready: ReadyPayload) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    // A settings file, so "Don't show again" is saved.
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn owner() -> App {
    app_with(ready(true, EVERYONE, EVERYONE | MANAGE_MESSAGES))
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn message(id: Snowflake, channel: Snowflake, author: u64, extra: Value) -> Message {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {
            "id": author.to_string(),
            "username": format!("user{author}"),
            "discriminator": "0000",
        },
        "type": 0,
        "flags": 0,
        "content": format!("announcement {}", id.0 % 1000),
        "timestamp": "2026-11-12T10:00:00.000Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "embeds": [],
        "attachments": [],
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, field) in extra {
            base.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(value).expect("message")
}

/// Opens `channel` and answers its first page with `items` (given oldest first).
fn load(app: &mut App, channel: Snowflake, items: Vec<Message>) -> Vec<Effect> {
    app.apply(user(UserAction::SelectChannel(channel)));
    let mut items = items;
    items.reverse();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items,
    }))
}

fn api_requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

fn crossposts(effects: &[Effect]) -> Vec<(Snowflake, Snowflake)> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::Crosspost {
                channel_id,
                message_id,
            } => Some((*channel_id, *message_id)),
            _ => None,
        })
        .collect()
}

fn source_requests(effects: &[Effect]) -> Vec<(EffectId, Snowflake)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::CrosspostSource { message_id, .. },
            } => Some((*id, *message_id)),
            _ => None,
        })
        .collect()
}

#[test]
fn crosspost_rules_table() {
    let mut app = owner();
    let mine = message(M1, NEWS, ME, json!({}));
    let reply = message(M2, NEWS, ME, json!({"type": 19}));
    let copy = message(M3, NEWS, ME, json!({"flags": 2}));
    let forward = message(
        M4,
        NEWS,
        ME,
        json!({"content": "", "message_snapshots": [{"content": "fwd", "timestamp": "2026-11-12T10:00:00.000Z", "type": 0, "flags": 0, "embeds": [], "attachments": []}]}),
    );
    load(&mut app, NEWS, vec![mine, reply, copy, forward]);
    assert!(can_crosspost(&app, NEWS, M1), "own DEFAULT message");
    assert!(!can_crosspost(&app, NEWS, M2), "a reply is not DEFAULT");
    assert!(!can_crosspost(&app, NEWS, M3), "a crossposted copy");
    assert!(!can_crosspost(&app, NEWS, M4), "a forward has snapshots");
    assert!(!can_crosspost(&app, NEWS, Snowflake(42)), "unknown message");

    // Not an announcement channel.
    load(&mut app, TEXT, vec![message(M1, TEXT, ME, json!({}))]);
    assert!(!can_crosspost(&app, TEXT, M1));
    assert!(announcement_actions(&app, TEXT, M1).is_empty());

    // Someone else's message: MANAGE_MESSAGES decides.
    let mut member = app_with(ready(false, EVERYONE, EVERYONE));
    load(
        &mut member,
        NEWS,
        vec![
            message(M1, NEWS, ADA, json!({})),
            message(M2, NEWS, ME, json!({})),
        ],
    );
    assert!(!can_crosspost(&member, NEWS, M1), "not the author");
    assert!(can_crosspost(&member, NEWS, M2), "the author");
    let mut moderator = app_with(ready(false, EVERYONE, EVERYONE | MANAGE_MESSAGES));
    load(
        &mut moderator,
        NEWS,
        vec![message(M1, NEWS, ADA, json!({}))],
    );
    assert!(can_crosspost(&moderator, NEWS, M1), "MANAGE_MESSAGES");

    // Without SEND_MESSAGES nobody publishes.
    let mut mute = app_with(ready(false, VIEW_ONLY, VIEW_ONLY | MANAGE_MESSAGES));
    load(&mut mute, NEWS, vec![message(M1, NEWS, ME, json!({}))]);
    assert!(!can_crosspost(&mute, NEWS, M1));

    let items = announcement_actions(&app, NEWS, M1);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].action, MessageAction::Publish);
    assert!(items[0].enabled);
}

#[test]
fn publish_confirm_unless_shift() {
    let mut app = owner();
    load(&mut app, NEWS, vec![message(M1, NEWS, ME, json!({}))]);

    let effects = app.apply(user(UserAction::Crosspost {
        channel_id: NEWS,
        message_id: M1,
        confirmed: false,
    }));
    assert!(crossposts(&effects).is_empty(), "asks first");
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Crosspost {
            channel_id: NEWS,
            message_id: M1
        })
    );
    app.apply(user(UserAction::CloseConfirm));
    assert_eq!(app.chat.confirm, None);

    // "Publish" in the dialog, or Shift on the button.
    let effects = app.apply(user(UserAction::Crosspost {
        channel_id: NEWS,
        message_id: M1,
        confirmed: true,
    }));
    assert_eq!(crossposts(&effects), vec![(NEWS, M1)]);
    assert_eq!(app.chat.confirm, None);

    // Not in a text channel.
    load(&mut app, TEXT, vec![message(M2, TEXT, ME, json!({}))]);
    let effects = app.apply(user(UserAction::Crosspost {
        channel_id: TEXT,
        message_id: M2,
        confirmed: true,
    }));
    assert!(crossposts(&effects).is_empty());
}

#[test]
fn published_after_crossposted_flag() {
    let mut app = owner();
    load(
        &mut app,
        NEWS,
        vec![
            message(M1, NEWS, ME, json!({"flags": 1})),
            message(M2, NEWS, ME, json!({})),
        ],
    );
    let items = announcement_actions(&app, NEWS, M1);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].action, MessageAction::Published);
    assert!(!items[0].enabled);
    let effects = app.apply(user(UserAction::Crosspost {
        channel_id: NEWS,
        message_id: M1,
        confirmed: true,
    }));
    assert!(crossposts(&effects).is_empty(), "already published");

    // The answer marks the message published before its MESSAGE_UPDATE arrives.
    app.apply(user(UserAction::Crosspost {
        channel_id: NEWS,
        message_id: M2,
        confirmed: true,
    }));
    let published = message(M2, NEWS, ME, json!({"flags": 1}));
    let toasts = app.chat.announcements.toasts;
    app.apply(CoreEvent::Api(ApiResult::Crossposted(Box::new(published))));
    assert_eq!(
        announcement_actions(&app, NEWS, M2)[0].action,
        MessageAction::Published
    );
    assert_eq!(
        app.chat.announcements.toast.as_deref(),
        Some(MESSAGE_PUBLISHED)
    );
    // One toast put up, which the screen shows (#1552).
    assert_eq!(app.chat.announcements.toasts, toasts + 1);

    // "This message has already been published".
    let mut app = owner();
    load(&mut app, NEWS, vec![message(M3, NEWS, ME, json!({}))]);
    let effects = app.apply(user(UserAction::Crosspost {
        channel_id: NEWS,
        message_id: M3,
        confirmed: true,
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::Crosspost { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("crosspost request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("MESSAGE_ALREADY_CROSSPOSTED".to_owned()),
            message: "already".to_owned(),
        },
    });
    assert_eq!(
        app.chat.announcements.toast.as_deref(),
        Some(ALREADY_PUBLISHED)
    );
}

#[test]
fn nudge_newest_own_unpublished_and_dismiss_forever() {
    let mut app = owner();
    load(
        &mut app,
        NEWS,
        vec![
            message(M1, NEWS, ME, json!({})),
            message(M2, NEWS, ME, json!({})),
            message(M3, NEWS, ADA, json!({})),
        ],
    );
    assert_eq!(crosspost_nudge(&app, NEWS), Some(M2), "newest own message");
    assert_eq!(crosspost_nudge(&app, TEXT), None);

    // Dismissed: that message has no nudge any more; a newer one gets its own.
    app.apply(user(UserAction::DismissCrosspostNudge { forever: false }));
    assert_eq!(crosspost_nudge(&app, NEWS), None);
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message(M4, NEWS, ME, json!({})),
    ))));
    assert_eq!(crosspost_nudge(&app, NEWS), Some(M4));

    // A published message has none.
    app.apply(CoreEvent::Api(ApiResult::Crossposted(Box::new(message(
        M4,
        NEWS,
        ME,
        json!({"flags": 1}),
    )))));
    assert_eq!(crosspost_nudge(&app, NEWS), None);

    // "Don't show again" is a local setting, saved.
    let mut app = owner();
    load(&mut app, NEWS, vec![message(M1, NEWS, ME, json!({}))]);
    assert_eq!(crosspost_nudge(&app, NEWS), Some(M1));
    let effects = app.apply(user(UserAction::DismissCrosspostNudge { forever: true }));
    assert_eq!(crosspost_nudge(&app, NEWS), None);
    assert!(app.chat.announcements.hide_nudge);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) if settings.chat.hide_crosspost_nudge
    )));
}

#[test]
fn follow_needs_manage_webhooks_targets_text_only() {
    let mut app = owner();
    assert!(can_follow(&app));
    let targets = follow_targets(&app);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].0, GUILD);
    assert!(targets[0].1.contains(&TEXT));
    assert!(targets[0].1.contains(&STAFF));
    assert!(!targets[0].1.contains(&NEWS), "text channels only");
    assert!(!targets[0].1.contains(&VOICE));

    let effects = app.apply(user(UserAction::FollowChannel {
        channel_id: NEWS,
        target_channel_id: TEXT,
    }));
    assert!(api_requests(&effects).iter().any(|req| matches!(
        req,
        ApiRequest::FollowChannel {
            channel_id,
            request: FollowChannelRequest { webhook_channel_id },
        } if *channel_id == NEWS && *webhook_channel_id == TEXT
    )));
    let followed: FollowedChannel =
        serde_json::from_str(FOLLOWED_CHANNEL).expect("followed fixture");
    app.apply(CoreEvent::Api(ApiResult::Followed(followed)));

    // Not into an announcement channel, and only from one.
    let effects = app.apply(user(UserAction::FollowChannel {
        channel_id: NEWS,
        target_channel_id: NEWS,
    }));
    assert!(api_requests(&effects).is_empty());
    let effects = app.apply(user(UserAction::FollowChannel {
        channel_id: TEXT,
        target_channel_id: STAFF,
    }));
    assert!(api_requests(&effects).is_empty());

    // Without MANAGE_WEBHOOKS anywhere, no Follow.
    let mut member = app_with(ready(false, EVERYONE, EVERYONE));
    assert!(!can_follow(&member));
    assert!(follow_targets(&member).is_empty());
    let effects = member.apply(user(UserAction::FollowChannel {
        channel_id: NEWS,
        target_channel_id: TEXT,
    }));
    assert!(api_requests(&effects).is_empty());

    let webhooks = app_with(ready(false, EVERYONE, EVERYONE | MANAGE_WEBHOOKS));
    assert!(can_follow(&webhooks));
}

#[test]
fn crosspost_card_fetched_once() {
    let mut app = owner();
    let mut copy: Message = serde_json::from_str(CROSSPOST_MESSAGE).expect("crosspost fixture");
    copy.channel_id = TEXT;
    copy.id = M1;
    let plain = message(M2, TEXT, ADA, json!({}));
    assert_eq!(crosspost_card(&app, &plain), None);

    let effects = load(&mut app, TEXT, vec![copy.clone(), plain]);
    let requests = source_requests(&effects);
    assert_eq!(requests.len(), 1, "one request for the one copy");
    assert_eq!(requests[0].1, M1);
    let card = crosspost_card(&app, &copy).expect("a card");
    assert_eq!(card.card, SourceCard::Loading);
    assert_eq!(
        card.source_guild,
        Some(Snowflake(1_569_950_000_000_000_900))
    );

    // The same message again (an echo, another page): no second request.
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        copy.clone(),
    ))));
    assert!(source_requests(&effects).is_empty());

    let source: CrosspostSource = serde_json::from_str(CROSSPOST_SOURCE).expect("source fixture");
    app.apply(CoreEvent::Api(ApiResult::CrosspostSource {
        channel_id: TEXT,
        message_id: M1,
        source,
    }));
    let card = crosspost_card(&app, &copy).expect("a card");
    let SourceCard::Ready(guild) = &card.card else {
        panic!("ready card, got {card:?}");
    };
    assert_eq!(guild.name, "Fluxer HQ");
    assert_eq!(guild.approximate_presence_count, Some(312));
    assert!(!card.joined);

    // A source the user may not see is "unavailable"; anything else failed.
    let mut other = copy.clone();
    other.id = M3;
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        other.clone(),
    ))));
    let (id, _) = source_requests(&effects)[0];
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 404,
            code: None,
            message: "Unknown message".to_owned(),
        },
    });
    assert_eq!(
        crosspost_card(&app, &other).map(|card| card.card),
        Some(SourceCard::Unavailable)
    );
    let mut third = copy;
    third.id = M4;
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        third.clone(),
    ))));
    let (id, _) = source_requests(&effects)[0];
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(
        crosspost_card(&app, &third).map(|card| card.card),
        Some(SourceCard::Failed)
    );
}
