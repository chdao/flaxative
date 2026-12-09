//! `flaxative_core::chat::system_text` (read aloud plan Task 2): the system-message text the
//! message list shows, built in core so narration says the same words.

use flaxative_core::chat::system_text::{self as system, Part};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, MessageRecord, UserAction};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const GROUP_DM: Snowflake = Snowflake(1_554_246_065_299_914_760);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const PIN: Snowflake = Snowflake(1_554_256_039_795_228_672);
const JOIN: Snowflake = Snowflake(1_554_256_291_453_468_672);
const THREAD_CREATED: Snowflake = Snowflake(1_554_257_046_428_188_672);
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
const RECIPIENT_ADD: Snowflake = Snowflake(1_554_260_066_327_068_672);

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

fn history() -> Vec<Message> {
    let value: Value = serde_json::from_str(HISTORY).expect("the history fixture");
    serde_json::from_value(value["messages"].clone()).expect("messages")
}

/// Logged in as charlie (a Moderator of "Forked") with `channel` open and the showcase
/// messages of that channel loaded.
fn app_in(guild: Option<Snowflake>, channel: Snowflake, extra: Vec<Message>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(&mut app, UserAction::SelectGuild(guild));
    user(&mut app, UserAction::SelectChannel(channel));
    let mut items: Vec<Message> = history()
        .into_iter()
        .filter(|message| message.channel_id == channel)
        .chain(extra)
        .collect();
    items.sort_by_key(|message| message.id);
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items: items.into_iter().rev().collect(),
    }));
    app
}

fn general() -> App {
    app_in(Some(GUILD), GENERAL, Vec::new())
}

fn record(app: &App, channel: Snowflake, id: Snowflake) -> &MessageRecord {
    app.messages
        .by_channel
        .get(&channel)
        .and_then(|messages| messages.items.get(&id))
        .unwrap_or_else(|| panic!("message {id} in {channel}"))
}

/// A message of `author` in #general, from JSON fields over a plain message.
fn message(id: u64, author: Snowflake, timestamp: &str, fields: Value) -> Message {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {"id": author.to_string(), "username": format!("user{author}"), "discriminator": "0000"},
        "type": 0,
        "content": "hello",
        "timestamp": timestamp,
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), fields.as_object()) {
        for (key, field) in extra {
            base.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(value).expect("a message")
}
/// The text of the system message `id` in `channel`.
fn system_text(app: &App, channel: Snowflake, guild: Option<Snowflake>, id: Snowflake) -> String {
    system::model(app, &record(app, channel, id).message, guild)
        .unwrap_or_else(|| panic!("a system message: {id}"))
        .text()
}

#[test]
fn model_text_matches_ui_table() {
    let app = general();
    let guild = Some(GUILD);
    assert_eq!(
        system_text(&app, GENERAL, guild, PIN),
        "Charlie pinned a message to this channel. See all pinned messages."
    );
    assert_eq!(
        system_text(&app, GENERAL, guild, THREAD_CREATED),
        "ada started a thread Release checklist. See all threads"
    );
    assert_eq!(
        system::model(&app, &record(&app, GENERAL, THREAD).message, guild),
        None,
        "a plain message is not a system message"
    );

    // Each type, from synthetic messages of grace in #general.
    let cases: [(u16, Value, &str); 9] = [
        (
            4,
            json!({"content": "release-talk"}),
            "Grace H. changed the channel name to release-talk.",
        ),
        (
            4,
            json!({"content": ""}),
            "Grace H. changed the channel name.",
        ),
        (5, json!({}), "Grace H. changed the channel icon."),
        (3, json!({}), "Grace H. started a call."),
        (
            1,
            json!({"mentions": [{"id": ADA.to_string(), "username": "ada", "discriminator": "0000"}]}),
            "Grace H. added ada to the group.",
        ),
        (
            1,
            json!({"mentions": []}),
            "Grace H. added someone to the group.",
        ),
        (
            2,
            json!({"mentions": [{"id": GRACE.to_string(), "username": "grace", "discriminator": "0000"}]}),
            "Grace H. has left the group.",
        ),
        (
            2,
            json!({"mentions": [{"id": ADA.to_string(), "username": "ada", "discriminator": "0000"}]}),
            "Grace H. removed ada from the group.",
        ),
        (
            12,
            json!({"content": "Fluxer News #announcements"}),
            "Grace H. followed Fluxer News #announcements into this channel. Messages published there will appear here.",
        ),
    ];
    let messages: Vec<Message> = cases
        .iter()
        .enumerate()
        .map(|(n, (kind, fields, _))| {
            let mut fields = fields.clone();
            fields["type"] = json!(kind);
            fields["author"] = json!({"id": GRACE.to_string(), "username": "grace", "discriminator": "0000", "global_name": "Grace H."});
            message(1_554_262_100_000_000_000 + n as u64, GRACE, "2026-09-28T23:10:00Z", fields)
        })
        .collect();
    let app = app_in(Some(GUILD), GENERAL, messages.clone());
    for (message, (_, _, expected)) in messages.iter().zip(cases) {
        assert_eq!(system_text(&app, GENERAL, guild, message.id), expected);
    }

    // The group DM's recipient add, with the added user from the store.
    let dm = app_in(None, GROUP_DM, Vec::new());
    assert_eq!(
        system_text(&dm, GROUP_DM, None, RECIPIENT_ADD),
        "Charlie added Grace H. to the group."
    );

    // Not drawn by the system row: plain, reply and the thread starter (Text chat 44).
    for kind in [0u16, 19, 21] {
        let plain = message(
            1_554_262_200_000_000_000,
            GRACE,
            "2026-09-28T23:20:00Z",
            json!({"type": kind}),
        );
        assert_eq!(system::model(&app, &plain, guild), None, "type {kind}");
    }
}

#[test]
fn user_part_carries_raw_role_color() {
    let mut app = general();
    let record = app.guilds.by_id.get_mut(&GUILD).expect("the guild");
    let green = Snowflake(9_000_000_000_000_001);
    let red = Snowflake(9_000_000_000_000_002);
    for (id, color, position) in [(green, 0x00ff00, 2), (red, 0xff0000, 1)] {
        record.roles.insert(
            id,
            serde_json::from_value(
                json!({"id": id.to_string(), "name": "r", "color": color, "position": position}),
            )
            .expect("a role"),
        );
    }
    let member = record
        .members
        .get_mut(&CHARLIE)
        .expect("charlie is a member");
    member.roles = vec![red, green];
    assert_eq!(
        system::author_color(&app, Some(GUILD), CHARLIE),
        Some(0x00ff00)
    );
    let pin = system::model(&app, &record_of(&app, PIN).message, Some(GUILD)).expect("pin");
    let color = pin.parts.iter().find_map(|part| match part {
        Part::User { color, .. } => Some(*color),
        _ => None,
    });
    assert_eq!(color, Some(Some(0x00ff00)));

    let record = app.guilds.by_id.get_mut(&GUILD).expect("the guild");
    record.members.get_mut(&CHARLIE).expect("charlie").roles = Vec::new();
    assert_eq!(system::author_color(&app, Some(GUILD), CHARLIE), None);
    assert_eq!(system::author_color(&app, None, CHARLIE), None);
}

fn record_of(app: &App, id: Snowflake) -> &MessageRecord {
    record(app, GENERAL, id)
}

#[test]
fn call_duration_units() {
    for (seconds, expected) in [
        (0, "a few seconds"),
        (59, "a few seconds"),
        (60, "a minute"),
        (61, "2 minutes"),
        (12 * 60, "12 minutes"),
        (3_600, "1 hour"),
        (3_660, "1 hour and a minute"),
        (3_700, "1 hour and 2 minutes"),
        (2 * 86_400, "2 days"),
        (90_060, "1 day, 1 hour, and a minute"),
        (8 * 86_400, "1 week and 1 day"),
        (31_536_000, "1 year"),
    ] {
        assert_eq!(system::call_duration(seconds), expected, "{seconds} s");
    }
}

#[test]
fn join_index_is_stable() {
    for id in [JOIN, PIN, Snowflake(1), Snowflake(u64::MAX >> 1)] {
        let index = system::join_message_index(id);
        assert_eq!(index, system::join_message_index(id));
        assert!(index < system::JOIN_MESSAGES.len());
    }
    assert_eq!(system::JOIN_MESSAGES.len(), 17);
}

/// A guild channel's new name and a thread's name are channel names: their custom emoji
/// tokens are images where drawn (`Part::Channel`) and `:name:` in the text read aloud; a
/// group DM's new name is text.
#[test]
fn channel_names_in_system_messages_are_channel_parts() {
    let token = "<a:party:1554247100000000002>";
    let rename = message(
        1_554_262_300_000_000_000,
        GRACE,
        "2026-09-28T23:30:00Z",
        json!({"type": 4, "content": format!("{token} lobby")}),
    );
    let mut app = app_in(Some(GUILD), GENERAL, vec![rename.clone()]);
    let model = system::model(&app, &rename, Some(GUILD)).expect("a rename");
    assert!(
        model.parts.contains(&Part::Channel {
            name: format!("{token} lobby"),
            link: None,
        }),
        "{:?}",
        model.parts
    );
    assert!(
        model
            .text()
            .ends_with("changed the channel name to :party: lobby.")
    );

    // The thread's name, a link to it.
    app.channels.by_id.get_mut(&THREAD).map_or_else(
        || {
            let thread = app.chat.threads.by_id.get_mut(&THREAD).expect("the thread");
            thread.name = Some(format!("{token} checklist"));
        },
        |thread| thread.name = Some(format!("{token} checklist")),
    );
    let started = system::model(&app, &record_of(&app, THREAD_CREATED).message, Some(GUILD))
        .expect("thread created");
    assert!(
        started
            .parts
            .iter()
            .any(|part| matches!(part, Part::Channel { name, .. } if name.starts_with(token))),
        "{:?}",
        started.parts
    );
    assert!(
        started.text().contains(":party: checklist"),
        "{}",
        started.text()
    );

    // In a group DM the new name is text, token and all.
    let dm_rename = message(
        1_554_262_300_000_000_001,
        GRACE,
        "2026-09-28T23:31:00Z",
        json!({"type": 4, "content": format!("{token} pals")}),
    );
    let dm = system::model(&app, &dm_rename, None).expect("a rename");
    assert!(dm.parts.contains(&Part::Name(format!("{token} pals"))));
    assert!(dm.text().contains(token));
}
