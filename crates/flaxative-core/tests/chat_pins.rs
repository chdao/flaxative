//! The pins popout and the inbox (Text chat plan, Task 15; spec §3.7 and §6.2 "Message
//! actions"): pins paged by `pinned_at`, `CHANNEL_PINS_UPDATE`, the pins ack, bookmarks with
//! their limit, recent mentions.

use flaxative_core::chat::{InboxRefusal, InboxTab, PINS_PAGE_SIZE, limits};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, UserAction,
};
use fluxer_proto::models::{MentionsQuery, PinsPage, PinsQuery, SavedMessage};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, Timestamp, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PINS_PAGE: &str = include_str!("../../../fixtures/rest/pins_page.json");
const SAVED_MESSAGES: &str = include_str!("../../../fixtures/rest/saved_messages.json");
const MENTIONS: &str = include_str!("../../../fixtures/rest/mentions.json");
const CHANNEL_PINS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/channel_pins_update.json");
const SAVED_MESSAGE_CREATE: &str =
    include_str!("../../../fixtures/gateway/saved_message_create.json");
const SAVED_MESSAGE_DELETE: &str =
    include_str!("../../../fixtures/gateway/saved_message_delete.json");
const RECENT_MENTION_DELETE: &str =
    include_str!("../../../fixtures/gateway/recent_mention_delete.json");

const ME: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The message of `SAVED_MESSAGE_CREATE` / `SAVED_MESSAGE_DELETE`.
const SAVED: Snowflake = Snowflake(1_554_250_000_000_000_002);

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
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
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn dispatch(fixture: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("gateway fixture");
    let name = frame["t"].as_str().expect("dispatch name");
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("dispatch"))
}

fn message(id: Snowflake, channel: Snowflake, author: u64) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": author.to_string(), "username": "someone", "discriminator": "0000"},
        "type": 0,
        "content": "words",
        "timestamp": "2026-11-12T10:00:00.000Z",
    }))
    .expect("message")
}

fn timestamp(text: &str) -> Timestamp {
    serde_json::from_value(json!(text)).expect("timestamp")
}

/// A page of pins of `TEXT`, `pinned_at` one minute apart counting down from `newest`.
fn pins(first_id: u64, count: u64, newest_minute: u64, has_more: bool) -> PinsPage {
    let items: Vec<Value> = (0..count)
        .map(|n| {
            json!({
                "message": message(Snowflake(first_id + n), TEXT, ADA),
                "pinned_at": format!("2026-11-12T09:{:02}:00.000Z", newest_minute - n),
            })
        })
        .collect();
    serde_json::from_value(json!({"items": items, "has_more": has_more})).expect("pins page")
}

fn api_requests(effects: &[Effect]) -> Vec<ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req.clone()),
            _ => None,
        })
        .collect()
}

fn fetch_pins(effects: &[Effect]) -> Vec<(Snowflake, PinsQuery)> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::FetchPins { channel_id, query } => Some((channel_id, query)),
            _ => None,
        })
        .collect()
}

#[test]
fn pins_paging_by_timestamp() {
    let mut app = app();
    assert_eq!(PINS_PAGE_SIZE, 25);

    // Opening the popout fetches the newest page.
    let effects = app.apply(user(UserAction::OpenPins(TEXT)));
    assert_eq!(app.chat.pins.open, Some(TEXT));
    assert_eq!(
        fetch_pins(&effects),
        [(
            TEXT,
            PinsQuery {
                limit: 25,
                before: None
            }
        )]
    );
    // Not twice while it is on its way.
    assert!(fetch_pins(&app.apply(user(UserAction::LoadMorePins))).is_empty());

    // The server's page (shaped like `ChannelPinsResponse`).
    let first: PinsPage = serde_json::from_str(PINS_PAGE).expect("pins fixture");
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: None,
        page: first.clone(),
    }));
    let list = &app.chat.pins.by_channel[&TEXT];
    assert_eq!(list.items, first.items);
    assert!(list.has_more);
    assert!(list.loading.is_none());

    // The next page is asked for before the oldest `pinned_at` shown.
    let oldest = first.items.last().expect("a pin").pinned_at;
    let effects = app.apply(user(UserAction::LoadMorePins));
    assert_eq!(
        fetch_pins(&effects),
        [(
            TEXT,
            PinsQuery {
                limit: 25,
                before: Some(oldest)
            }
        )]
    );
    // An answer for another cursor is dropped.
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: Some(timestamp("2020-01-01T00:00:00.000Z")),
        page: pins(1_554_260_000_000_000_900, 1, 1, true),
    }));
    assert_eq!(app.chat.pins.by_channel[&TEXT].items.len(), 1);

    let second = pins(1_554_260_000_000_000_001, 2, 30, false);
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: Some(oldest),
        page: second.clone(),
    }));
    let list = &app.chat.pins.by_channel[&TEXT];
    assert_eq!(list.items.len(), 3);
    assert_eq!(list.items[1..], second.items[..]);
    assert!(!list.has_more);
    // The end: nothing more to load.
    assert!(app.apply(user(UserAction::LoadMorePins)).is_empty());

    // Closing keeps the list; reopening shows it without asking again.
    app.apply(user(UserAction::ClosePins));
    assert!(app.chat.pins.open.is_none());
    assert!(fetch_pins(&app.apply(user(UserAction::OpenPins(TEXT)))).is_empty());
    assert_eq!(app.chat.pins.by_channel[&TEXT].items.len(), 3);

    // A failed page can be asked for again.
    let effects = app.apply(user(UserAction::OpenPins(STAFF)));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchPins { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("fetch");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("down".to_owned()),
    });
    assert!(
        app.chat
            .pins
            .by_channel
            .get(&STAFF)
            .is_none_or(|list| list.loading.is_none())
    );
    app.apply(user(UserAction::ClosePins));
    assert_eq!(
        fetch_pins(&app.apply(user(UserAction::OpenPins(STAFF)))).len(),
        1
    );
}

#[test]
fn pins_update_event() {
    let mut app = app();
    assert_eq!(app.channels.by_id[&TEXT].last_pin_timestamp, None);

    // The channel learns its newest pin.
    let pinned_at = timestamp("2026-11-12T09:41:00.000Z");
    let effects = app.apply(dispatch(CHANNEL_PINS_UPDATE));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        app.channels.by_id[&TEXT].last_pin_timestamp,
        Some(pinned_at)
    );

    // Opening the popout fetches and acks the pins (they are newer than the read state's).
    let effects = app.apply(user(UserAction::OpenPins(TEXT)));
    let requests = api_requests(&effects);
    assert!(
        requests
            .iter()
            .any(|req| matches!(req, ApiRequest::AckPins { channel_id } if *channel_id == TEXT)),
        "{requests:?}"
    );
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: None,
        page: pins(1_554_260_000_000_000_001, 2, 40, false),
    }));
    // Acked once.
    app.apply(user(UserAction::ClosePins));
    let effects = app.apply(user(UserAction::OpenPins(TEXT)));
    assert!(
        !api_requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::AckPins { .. }))
    );

    // While the popout is open an update reloads the newest page.
    let effects = app.apply(dispatch(CHANNEL_PINS_UPDATE));
    assert_eq!(
        fetch_pins(&effects),
        [(
            TEXT,
            PinsQuery {
                limit: 25,
                before: None
            }
        )]
    );
    let fresh = pins(1_554_260_000_000_000_010, 1, 45, false);
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: None,
        page: fresh.clone(),
    }));
    assert_eq!(app.chat.pins.by_channel[&TEXT].items, fresh.items);

    // An unpin answered by the server leaves the list at once.
    app.apply(CoreEvent::Api(ApiResult::Pinned {
        channel_id: TEXT,
        message_id: Snowflake(1_554_260_000_000_000_010),
        pinned: false,
    }));
    assert!(app.chat.pins.by_channel[&TEXT].items.is_empty());

    // Closed: an update drops what was loaded, so the next opening fetches.
    app.apply(user(UserAction::ClosePins));
    assert!(app.apply(dispatch(CHANNEL_PINS_UPDATE)).is_empty());
    assert!(!app.chat.pins.by_channel.contains_key(&TEXT));
    assert_eq!(
        fetch_pins(&app.apply(user(UserAction::OpenPins(TEXT)))).len(),
        1
    );

    // A deleted message leaves the pins too.
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: None,
        page: pins(1_554_260_000_000_000_020, 2, 50, false),
    }));
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageDelete {
        id: Snowflake(1_554_260_000_000_000_020),
        channel_id: TEXT,
        guild_id: None,
    }));
    assert_eq!(app.chat.pins.by_channel[&TEXT].items.len(), 1);
}

#[test]
fn bookmark_toggle_and_limit() {
    let mut app = app();

    // Not bookmarked: "Bookmark" saves it.
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: SAVED,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::SaveMessage { channel_id, message_id }] if *channel_id == TEXT && *message_id == SAVED
    ));
    // The server confirms with `SAVED_MESSAGE_CREATE` (its `d` is the message).
    app.apply(dispatch(SAVED_MESSAGE_CREATE));
    assert_eq!(app.chat.inbox.bookmarks.len(), 1);
    assert_eq!(app.chat.inbox.bookmarks[0].message_id, SAVED);
    // The REST answer for the same save adds nothing twice.
    app.apply(CoreEvent::Api(ApiResult::Saved {
        message_id: SAVED,
        saved: true,
    }));
    assert_eq!(app.chat.inbox.bookmarks.len(), 1);

    // Bookmarked: the toggle removes it.
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: SAVED,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::UnsaveMessage { message_id }] if *message_id == SAVED
    ));
    app.apply(dispatch(SAVED_MESSAGE_DELETE));
    assert!(app.chat.inbox.bookmarks.is_empty());

    // Opening the inbox fetches the bookmarks (pages of 50).
    let effects = app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)));
    assert_eq!(app.chat.inbox.open, Some(InboxTab::Bookmarks));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::FetchSavedMessages {
            limit: 50,
            before: None
        }]
    ));
    let fixture: Vec<SavedMessage> = serde_json::from_str(SAVED_MESSAGES).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::SavedMessages {
        before: None,
        items: fixture.clone(),
    }));
    assert_eq!(app.chat.inbox.bookmarks, fixture);
    // Opened again: not fetched again.
    app.apply(user(UserAction::CloseInbox));
    assert!(app.chat.inbox.open.is_none());
    assert!(api_requests(&app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)))).is_empty());

    // At the limit, a new bookmark is refused before asking the server.
    let max = limits(&app).max_bookmarks;
    let full: Vec<SavedMessage> = (0..u64::from(max))
        .map(|n| {
            SavedMessage::from_message(message(Snowflake(1_554_260_000_000_000_000 + n), TEXT, ADA))
        })
        .collect();
    app.chat.inbox.bookmarks = full;
    let new = Snowflake(1_554_270_000_000_000_000);
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: new,
    }));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        app.chat.inbox.refusal,
        Some(InboxRefusal::BookmarkLimit { max })
    );
    // Removing one is still possible, and clears the refusal.
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: Snowflake(1_554_260_000_000_000_000),
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::UnsaveMessage { .. }]
    ));
    assert!(app.chat.inbox.refusal.is_none());

    // The server's own refusal (`MAX_BOOKMARKS`) is shown the same way.
    app.chat.inbox.bookmarks.clear();
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: new,
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::SaveMessage { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("save");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("MAX_BOOKMARKS".to_owned()),
            message: "Maximum number of bookmarks reached".to_owned(),
        },
    });
    assert_eq!(
        app.chat.inbox.refusal,
        Some(InboxRefusal::BookmarkLimit { max })
    );
    app.apply(user(UserAction::CloseInbox));
    assert!(app.chat.inbox.refusal.is_none());
}

#[test]
fn recent_mentions_tab() {
    let mut app = app();
    let effects = app.apply(user(UserAction::OpenInbox(InboxTab::Mentions)));
    assert_eq!(app.chat.inbox.open, Some(InboxTab::Mentions));
    // The original's query: 50, every filter at the server's default.
    assert_eq!(
        api_requests(&effects)
            .into_iter()
            .filter_map(|req| match req {
                ApiRequest::FetchRecentMentions(query) => Some(query),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [MentionsQuery {
            limit: 50,
            before: None,
            roles: None,
            everyone: None,
            guilds: None,
        }]
    );
    let mentions: Vec<Message> = serde_json::from_str(MENTIONS).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::RecentMentions(mentions.clone())));
    assert_eq!(app.chat.inbox.mentions, mentions);

    // `RECENT_MENTION_DELETE` takes one out.
    let gone = Snowflake(1_554_250_000_000_000_003);
    assert!(mentions.iter().any(|message| message.id == gone));
    app.apply(dispatch(RECENT_MENTION_DELETE));
    assert!(
        app.chat
            .inbox
            .mentions
            .iter()
            .all(|message| message.id != gone)
    );

    // Switching tabs fetches the other list once.
    let effects = app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)));
    assert_eq!(api_requests(&effects).len(), 1);
    let effects = app.apply(user(UserAction::OpenInbox(InboxTab::Mentions)));
    assert!(api_requests(&effects).is_empty());

    // Logging out forgets it all.
    let _ = ME;
    app.apply(user(UserAction::Logout));
    assert!(app.chat.inbox.mentions.is_empty());
    assert!(app.chat.inbox.open.is_none());
}

/// The inbox's lists load page after page while the last page was full (`loadMore`, #395),
/// and a mention's X removes it at once and tells the server.
#[test]
fn inbox_pages_and_remove_mention() {
    let mut app = app();
    app.apply(user(UserAction::OpenInbox(InboxTab::Mentions)));
    // A full page of 50 mentions, ids 1..=50 newest first.
    let page = |from: u64| -> Vec<Message> {
        (0..50)
            .map(|at| message(Snowflake(1_554_260_000_000_000_000 - from - at), TEXT, ADA))
            .collect()
    };
    let first = page(0);
    app.apply(CoreEvent::Api(ApiResult::RecentMentions(first.clone())));
    assert!(app.chat.inbox.mentions_more);
    // The next page, before the last mention.
    let effects = app.apply(user(UserAction::LoadMoreInbox));
    let before = api_requests(&effects)
        .into_iter()
        .find_map(|req| match req {
            ApiRequest::FetchRecentMentions(query) => Some(query.before),
            _ => None,
        })
        .expect("a next page");
    assert_eq!(before, Some(first[49].id));
    // Once on its way, not again.
    assert!(api_requests(&app.apply(user(UserAction::LoadMoreInbox))).is_empty());
    let mut second = page(50);
    second.truncate(10);
    app.apply(CoreEvent::Api(ApiResult::RecentMentions(second.clone())));
    assert_eq!(app.chat.inbox.mentions.len(), 60);
    assert_eq!(app.chat.inbox.mentions[50].id, second[0].id);
    // A short page was the last.
    assert!(!app.chat.inbox.mentions_more);
    assert!(api_requests(&app.apply(user(UserAction::LoadMoreInbox))).is_empty());

    // "Remove mention".
    let gone = first[3].id;
    let effects = app.apply(user(UserAction::RemoveRecentMention(gone)));
    assert!(api_requests(&effects).iter().any(
        |req| matches!(req, ApiRequest::DeleteRecentMention { message_id } if *message_id == gone)
    ));
    assert!(
        app.chat
            .inbox
            .mentions
            .iter()
            .all(|message| message.id != gone)
    );
    // Not known: nothing asked.
    assert!(api_requests(&app.apply(user(UserAction::RemoveRecentMention(gone)))).is_empty());

    // Bookmarks: a full page asks for the next before the last bookmark's message.
    app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)));
    let saved: Vec<SavedMessage> = (0..50)
        .map(|at| {
            SavedMessage::from_message(message(
                Snowflake(1_554_270_000_000_000_000 - at),
                TEXT,
                ADA,
            ))
        })
        .collect();
    app.apply(CoreEvent::Api(ApiResult::SavedMessages {
        before: None,
        items: saved.clone(),
    }));
    assert!(app.chat.inbox.bookmarks_more);
    let effects = app.apply(user(UserAction::LoadMoreInbox));
    assert!(api_requests(&effects).iter().any(|req| matches!(
        req,
        ApiRequest::FetchSavedMessages { before: Some(before), .. } if *before == saved[49].message_id
    )));
}
