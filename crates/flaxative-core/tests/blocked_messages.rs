//! Messages from blocked users (Daily use 22b, spec §6.2 "Blocked messages", §12): consecutive
//! user messages from blocked authors collapse into one "{count} blocked messages" row that
//! reveals them on click, one group of a channel at a time, as the original's
//! `createChannelStream` (`feat/messaging/utils/MessageGroupingUtils.ts:97-104,170-260`) and
//! `feat/channel/components/BlockedMessageGroups.tsx`.

use flaxative_core::selectors::{MessageListItem, blocked_group_label, message_list, timeline};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::models::Relationship;
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// Blocked.
const EVE: Snowflake = Snowflake(1_554_240_000_000_000_013);
/// Also blocked.
const MAL: Snowflake = Snowflake(1_554_240_000_000_000_014);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#general`.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const BASE: u64 = 1_554_260_000_000_000_000;

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn partial(id: Snowflake, username: &str) -> Value {
    json!({
        "id": id.to_string(),
        "username": username,
        "discriminator": "0042",
        "global_name": null,
        "avatar": null,
        "avatar_color": null,
        "flags": 0
    })
}

/// A relationship as the server sends it (`RelationshipResponse`,
/// `S/user/UserResponseSchemas.ts:492`).
fn relationship(id: Snowflake, kind: u8, username: &str) -> Value {
    json!({
        "id": id.to_string(),
        "type": kind,
        "user": partial(id, username),
        "nickname": null,
        "share_voice_activity": false,
        "friend_shares_voice_activity": false
    })
}

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let list: Vec<Relationship> = serde_json::from_value(json!([
        relationship(ADA, 1, "ada"),
        relationship(EVE, 2, "eve"),
        relationship(MAL, 2, "mal"),
    ]))
    .expect("relationships");
    app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    app
}

fn id(n: u64) -> Snowflake {
    Snowflake(BASE + n)
}

/// Message `n` of `#general` by `author` at `time` (UTC), of `kind` (0 default, 19 reply).
fn message(n: u64, author: Snowflake, time: &str, kind: u8) -> Message {
    let name = match author {
        ADA => "ada",
        EVE => "eve",
        _ => "mal",
    };
    let mut value = json!({
        "id": id(n).to_string(),
        "channel_id": TEXT.to_string(),
        "guild_id": GUILD.to_string(),
        "author": partial(author, name),
        "type": kind,
        "content": format!("m{n}"),
        "timestamp": time,
    });
    if kind == 19 {
        value["message_reference"] = json!({
            "message_id": id(1).to_string(),
            "channel_id": TEXT.to_string(),
            "type": 0,
        });
    }
    serde_json::from_value(value).expect("message")
}

/// Opens `#general` with `messages` (oldest first) loaded.
fn load(app: &mut App, mut messages: Vec<Message>) {
    app.apply(user(UserAction::SelectChannel(TEXT)));
    messages.reverse();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: messages,
    }));
}

/// M1 Ada; M2, M3 Eve; M4 Ada; M5 Eve (reply); next day M6 Eve, M7 Mal.
fn conversation() -> Vec<Message> {
    vec![
        message(1, ADA, "2026-11-12T10:00:00.000Z", 0),
        message(2, EVE, "2026-11-12T10:01:00.000Z", 0),
        message(3, EVE, "2026-11-12T10:02:00.000Z", 0),
        message(4, ADA, "2026-11-12T10:03:00.000Z", 0),
        message(5, EVE, "2026-11-12T10:04:00.000Z", 19),
        message(6, EVE, "2026-11-13T09:00:00.000Z", 0),
        message(7, MAL, "2026-11-13T09:01:00.000Z", 0),
    ]
}

fn describe(items: &[MessageListItem<'_>]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            MessageListItem::DaySeparator(date) => format!("-- {date}"),
            MessageListItem::NewMessagesMarker => "-- new".to_owned(),
            MessageListItem::Message {
                record,
                grouped_with_previous,
                ..
            } => format!(
                "{}{}",
                record.message.content,
                if *grouped_with_previous { " +" } else { "" }
            ),
            MessageListItem::BlockedGroup {
                first_id,
                count,
                revealed,
            } => format!(
                "[{} x{count}{}]",
                first_id.0 - BASE,
                if *revealed { " open" } else { "" }
            ),
        })
        .collect()
}

/// A click on the row of the group whose first message is `n`, closed.
fn toggle(app: &mut App, n: u64) {
    app.apply(user(UserAction::RevealBlockedGroup {
        channel_id: TEXT,
        message_id: Some(id(n)),
    }));
}

/// A click on the row of the open group.
fn hide(app: &mut App) {
    app.apply(user(UserAction::RevealBlockedGroup {
        channel_id: TEXT,
        message_id: None,
    }));
}

#[test]
fn consecutive_blocked_messages_group_and_count() {
    let mut app = app();
    load(&mut app, conversation());
    assert_eq!(
        describe(&message_list(&app, TEXT)),
        [
            "-- 2026-11-12",
            "m1",
            "[2 x2]",
            "m4",
            "[5 x1]",
            "-- 2026-11-13",
            "[6 x2]",
        ]
    );
    // The label, with the original's plural.
    assert_eq!(blocked_group_label(1), "1 blocked message");
    assert_eq!(blocked_group_label(2), "2 blocked messages");
    // The timeline of the Foundation keeps every message (the UI moves to `message_list`).
    assert_eq!(timeline(&app, TEXT).len(), 9);
}

#[test]
fn group_breaks_on_other_author_and_day_divider() {
    let mut app = app();
    load(&mut app, conversation());
    // Two blocked authors in a row are one group; Ada's message and the day break it.
    let items = describe(&message_list(&app, TEXT));
    assert!(items.contains(&"[6 x2]".to_owned()));
    assert!(items.contains(&"[2 x2]".to_owned()));
    assert!(items.contains(&"[5 x1]".to_owned()));
    // The message after a group starts its own group of messages, even by the same author
    // as the one before the group.
    let mut app = app_with(vec![
        message(1, ADA, "2026-11-12T10:00:00.000Z", 0),
        message(2, EVE, "2026-11-12T10:01:00.000Z", 0),
        message(3, ADA, "2026-11-12T10:02:00.000Z", 0),
        message(4, ADA, "2026-11-12T10:03:00.000Z", 0),
    ]);
    assert_eq!(
        describe(&message_list(&app, TEXT)),
        ["-- 2026-11-12", "m1", "[2 x1]", "m3", "m4 +"]
    );
    // Unblocked, Eve's messages are ordinary ones again.
    app.apply(CoreEvent::Gateway(GatewayEvent::RelationshipRemove {
        id: EVE,
        r#type: None,
    }));
    assert_eq!(
        describe(&message_list(&app, TEXT)),
        ["-- 2026-11-12", "m1", "m2", "m3", "m4 +"]
    );
}

fn app_with(messages: Vec<Message>) -> App {
    let mut app = app();
    load(&mut app, messages);
    app
}

#[test]
fn reveal_toggles_group() {
    let mut app = app();
    load(&mut app, conversation());
    toggle(&mut app, 2);
    assert_eq!(
        describe(&message_list(&app, TEXT)),
        [
            "-- 2026-11-12",
            "m1",
            "[2 x2 open]",
            "m2",
            "m3 +",
            "m4",
            "[5 x1]",
            "-- 2026-11-13",
            "[6 x2]",
        ]
    );
    // One group at a time, as the original's `unblurredMessageId`.
    toggle(&mut app, 6);
    assert_eq!(
        describe(&message_list(&app, TEXT)),
        [
            "-- 2026-11-12",
            "m1",
            "[2 x2]",
            "m4",
            "[5 x1]",
            "-- 2026-11-13",
            "[6 x2 open]",
            "m6",
            "m7",
        ]
    );
    // A second click hides it again.
    hide(&mut app);
    assert!(
        describe(&message_list(&app, TEXT)).contains(&"[6 x2]".to_owned()),
        "hidden again"
    );
    // A logout forgets what was revealed.
    toggle(&mut app, 2);
    app.apply(user(UserAction::Logout));
    assert!(app.ui.revealed_blocked.is_empty());
}

#[test]
fn jump_target_inside_group_opens_it() {
    let mut app = app();
    load(&mut app, conversation());
    app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: id(3),
    }));
    let items = message_list(&app, TEXT);
    assert_eq!(
        describe(&items)[..5],
        ["-- 2026-11-12", "m1", "[2 x2 open]", "m2", "m3 +"]
    );
    // The jumped-to message is highlighted inside the open group.
    assert!(items.iter().any(|item| matches!(
        item,
        MessageListItem::Message { record, highlighted: true, .. } if record.message.id == id(3)
    )));
    // Its row closes it like any other.
    hide(&mut app);
    assert!(describe(&message_list(&app, TEXT)).contains(&"[2 x2]".to_owned()));
}

#[test]
fn unread_divider_opens_the_group() {
    // The first unread message inside a closed group: the divider comes before the group's
    // row (`hasUnread`), and inside it, before that message, once it is open.
    let mut app = app();
    load(&mut app, conversation());
    app.chat.nav.markers.insert(TEXT, id(2));
    assert_eq!(
        describe(&message_list(&app, TEXT))[..4],
        ["-- 2026-11-12", "m1", "-- new", "[2 x2]"]
    );
    toggle(&mut app, 2);
    assert_eq!(
        describe(&message_list(&app, TEXT))[..6],
        ["-- 2026-11-12", "m1", "[2 x2 open]", "m2", "-- new", "m3 +"]
    );
    // The group's first message unread: the divider stays before the row.
    let mut app = app_with(conversation());
    app.chat.nav.markers.insert(TEXT, id(1));
    toggle(&mut app, 2);
    assert_eq!(
        describe(&message_list(&app, TEXT))[..5],
        ["-- 2026-11-12", "m1", "-- new", "[2 x2 open]", "m2"]
    );
}

/// "Hide messages from blocked users" (Settings plan Task 20, spec §12): the machine-local
/// `[chat] hide_blocked_messages`, turned on through its switch.
fn hide_blocked(app: &mut App, on: bool) {
    use flaxative_core::settings::{LocalChange, SettingsAction};
    if app.local_settings().is_none() {
        let (machine, local) =
            flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "status-token".to_owned())
                .split();
        std::sync::Arc::make_mut(&mut app.machine).settings = Some(machine);
        app.local = Some(local);
    }
    app.apply(user(UserAction::Settings(SettingsAction::Local(
        LocalChange::HideBlockedMessages(on),
    ))));
}

#[test]
fn hidden_blocked_messages_are_absent_not_collapsed() {
    let mut app = app();
    load(&mut app, conversation());
    hide_blocked(&mut app, true);
    // No row stands for them, and the day with only blocked messages has no separator
    // (`MessageGroupingUtils.ts:171` skips them before the divider).
    assert_eq!(
        describe(&message_list(&app, TEXT)),
        ["-- 2026-11-12", "m1", "m4 +"]
    );
    // Ada's messages around the hidden ones group as if nothing were between them; the
    // new-messages divider moves to the first unread message shown.
    app.chat.nav.markers.insert(TEXT, id(1));
    assert_eq!(
        describe(&message_list(&app, TEXT)),
        ["-- 2026-11-12", "m1", "-- new", "m4 +"]
    );
    // Off again: the groups are back.
    hide_blocked(&mut app, false);
    assert!(describe(&message_list(&app, TEXT)).contains(&"[2 x2]".to_owned()));
}

#[test]
fn a_jump_target_from_a_blocked_user_is_shown() {
    let mut app = app();
    load(&mut app, conversation());
    hide_blocked(&mut app, true);
    app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: id(3),
    }));
    // The message jumped to stays, in its own group, open; the others are dropped.
    let items = message_list(&app, TEXT);
    assert_eq!(
        describe(&items),
        ["-- 2026-11-12", "m1", "[3 x1 open]", "m3", "m4"]
    );
    assert!(items.iter().any(|item| matches!(
        item,
        MessageListItem::Message { record, highlighted: true, .. } if record.message.id == id(3)
    )));
    // A jump to a message of the next day shows that day's separator with it.
    app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: id(7),
    }));
    assert_eq!(
        describe(&message_list(&app, TEXT)),
        [
            "-- 2026-11-12",
            "m1",
            "m4 +",
            "-- 2026-11-13",
            "[7 x1 open]",
            "m7"
        ]
    );
}
