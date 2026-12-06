//! What read aloud says (plan Task 11): the original's formatter, the sentences and the
//! chunks, against the text-chat fixtures (logged in as charlie in "Forked" #general).

use flaxative_core::read_aloud::chunk::{
    FIRST_CHUNK, NATURAL_CHUNK, SAMPLE_CAP, SYSTEM_CHUNK, chunks, chunks_for_message, generic,
};
use flaxative_core::read_aloud::format::{SAMPLE_LINE, clean, speak_message_text, utterance};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, MessageRecord, UserAction};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const PIN: Snowflake = Snowflake(1_554_256_039_795_228_672);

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

const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);

fn msg(fields: Value) -> Message {
    message(
        1_554_262_300_000_000_000,
        CHARLIE,
        "2026-09-28T23:30:00Z",
        fields,
    )
}

#[test]
fn formatter_each_pattern() {
    let app = general();
    let g = Some(GUILD);
    let c = |text: &str| clean(&app, text, g);
    assert_eq!(c("a ```let x = 1;``` b"), "a code block b");
    assert_eq!(c("it is ||secret|| now"), "it is spoiler now");
    assert_eq!(c(&format!("hi <@{ADA}> and <@!{ADA}>")), "hi ada and ada");
    assert_eq!(c("hi <@123>"), "hi unknown user");
    let role = c(&format!("<@&{MODERATORS}>"));
    assert!(!role.contains('<') && role != "unknown role", "{role}");
    assert_eq!(c("<@&1>"), "unknown role");
    assert_eq!(
        clean(&app, &format!("<@&{MODERATORS}>"), None),
        "unknown role"
    );
    assert_eq!(c(&format!("in <#{GENERAL}>")), "in general");
    assert_eq!(c("in <#1>"), "in unknown channel");
    assert_eq!(c("<:wave:4> and <a:wave:4>"), "emoji wave and emoji wave");
    assert_eq!(c("run </ping:5>"), "run slash ping");
    let date = c("<t:0:D>");
    assert!(date.contains("1970") || date.contains("1969"), "{date}");
    assert!(!c("<t:0:R>").contains("<t:"));
    assert_eq!(c("`x` and [text](https://a.b)"), "x and text");
    assert_eq!(c("***a*** **b** __c__ ~~d~~ *e*"), "a b c d e");
    assert_eq!(c("> quoted\n# Title\n-# small"), "quoted Title small");
    assert_eq!(c("  lots   of\n\t space "), "lots of space");
}

#[test]
fn generic_step() {
    assert_eq!(generic("see https://x.y/z now", None), "see x.y now");
    // `truncateAtWordBoundary`: the space must be past half the cap (5 is not > 5).
    assert_eq!(generic("hello wonderful world", Some(10)), "hello wond");
    assert_eq!(generic("hello wonderful world", Some(9)), "hello");
    assert_eq!(generic("hi 😀 there", None), "hi 😀 there");
    assert_eq!(generic("abc", Some(0)), "");
    assert_eq!(
        generic(&"a".repeat(3000), Some(SAMPLE_CAP)).chars().count(),
        SAMPLE_CAP
    );
}

#[test]
fn sentences() {
    let app = general();
    let g = Some(GUILD);
    let sticker = msg(json!({"content": "", "stickers": [{"id": "1", "name": "s"}]}));
    assert_eq!(
        utterance(&app, &sticker, g).as_deref(),
        Some("Charlie sent a sticker")
    );
    let one = msg(
        json!({"content": "", "attachments": [{"id": "1", "filename": "a.png", "size": 1, "url": "https://x/a.png", "proxy_url": "https://x/a.png"}]}),
    );
    assert_eq!(
        utterance(&app, &one, g).as_deref(),
        Some("Charlie sent an attachment")
    );
    let attachment = json!({"id": "1", "filename": "a.png", "size": 1, "url": "https://x/a.png", "proxy_url": "https://x/a.png"});
    let three = msg(
        json!({"content": "", "attachments": [attachment.clone(), attachment.clone(), attachment]}),
    );
    assert_eq!(
        utterance(&app, &three, g).as_deref(),
        Some("Charlie sent 3 attachments")
    );
    let embed = msg(json!({"content": "", "embeds": [{"type": "rich", "title": "t"}]}));
    assert_eq!(
        utterance(&app, &embed, g).as_deref(),
        Some("Charlie sent an embed")
    );
    assert_eq!(utterance(&app, &msg(json!({"content": "  "})), g), None);
    assert_eq!(
        utterance(&app, &msg(json!({"content": "hi"})), g).as_deref(),
        Some("Charlie said: hi")
    );
    // A reply: the referenced message loaded in the store, then not.
    let loaded = msg(
        json!({"content": "hi", "type": 19, "message_reference": {"channel_id": GENERAL.to_string(), "message_id": PIN.to_string()}}),
    );
    let said = utterance(&app, &loaded, g).unwrap();
    assert!(
        said.starts_with("Replying to ") && said.ends_with(", Charlie said: hi"),
        "{said}"
    );
    let gone = msg(
        json!({"content": "hi", "type": 19, "message_reference": {"channel_id": GENERAL.to_string(), "message_id": "42"}}),
    );
    assert_eq!(
        utterance(&app, &gone, g).as_deref(),
        Some("Charlie said: hi")
    );
    // A pin system message says what the message list shows.
    let pin = &record(&app, GENERAL, PIN).message;
    assert_eq!(
        utterance(&app, pin, g).as_deref(),
        Some("Charlie pinned a message to this channel. See all pinned messages.")
    );
    // A system type with no text: the thread starter.
    let starter = msg(json!({"type": 21, "content": ""}));
    assert_eq!(utterance(&app, &starter, g), None);
}

#[test]
fn speak_message_has_no_frame() {
    let app = general();
    let g = Some(GUILD);
    let mention = msg(json!({"content": format!("<@{ADA}> hi")}));
    assert_eq!(
        speak_message_text(&app, &mention, g).as_deref(),
        Some("ada hi")
    );
    let forward = msg(
        json!({"content": "", "message_snapshots": [{"content": "**fwd**", "timestamp": "2026-09-28T23:30:00Z", "type": 0}]}),
    );
    assert_eq!(
        speak_message_text(&app, &forward, g).as_deref(),
        Some("fwd")
    );
    assert_eq!(
        speak_message_text(&app, &msg(json!({"content": ""})), g),
        None
    );
    assert!(SAMPLE_LINE.starts_with("Doc, I'm from the future."));
}

fn paragraph() -> String {
    "The quick brown fox jumps over the lazy dog, again and again; nobody told it to stop. "
        .repeat(8)
}

#[test]
fn chunking() {
    let text = paragraph();
    assert!(text.chars().count() >= 600);
    for limit in [NATURAL_CHUNK, SYSTEM_CHUNK] {
        let parts = chunks(&text, limit);
        assert!(
            parts
                .iter()
                .all(|c| c.chars().count() <= limit && !c.is_empty())
        );
        assert!(parts.len() >= 3);
        // Split after punctuation where there is one past half the limit.
        for part in &parts[..parts.len() - 1] {
            assert!(part.ends_with([',', ';', '.']), "{part}");
        }
        let joined: String = parts.join(" ");
        assert_eq!(
            joined.split_whitespace().collect::<Vec<_>>(),
            text.split_whitespace().collect::<Vec<_>>()
        );
    }
    assert!(chunks("", 140).is_empty());
    assert_eq!(chunks(&"a".repeat(300), 140).len(), 3);
}

#[test]
fn first_chunk_is_short_at_a_break() {
    let text = paragraph();
    for limit in [NATURAL_CHUNK, SYSTEM_CHUNK] {
        let parts = chunks_for_message(&text, limit);
        assert!(parts[0].chars().count() <= FIRST_CHUNK, "{}", parts[0]);
        assert!(
            parts[0].ends_with([',', ';']),
            "a `;` or `,` is the break within 70: {}",
            parts[0]
        );
        assert!(parts[1..].iter().all(|c| c.chars().count() <= limit));
        let joined = parts.join(" ");
        assert_eq!(
            joined.split_whitespace().count(),
            text.split_whitespace().count()
        );
    }
    // A sentence end wins over a comma when one is past half.
    let sentences = "This first sentence is a little longer than half. Then a second, longer, much longer one follows.";
    assert_eq!(
        chunks_for_message(sentences, 140)[0],
        "This first sentence is a little longer than half."
    );
    // No punctuation: a word boundary.
    let words = "word ".repeat(30);
    let parts = chunks_for_message(&words, 140);
    assert!(parts[0].chars().count() <= FIRST_CHUNK && parts[0].ends_with("word"));
    // A short message is one chunk; an empty one none.
    assert_eq!(
        chunks_for_message("Ann said: hi", 140),
        vec!["Ann said: hi"]
    );
    assert!(chunks_for_message("   ", 140).is_empty());
    // One long word: a hard cut at 70.
    let long = "x".repeat(200);
    assert_eq!(
        chunks_for_message(&long, 140)[0].chars().count(),
        FIRST_CHUNK
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    #[test]
    fn hostile_text_never_panics(text in ".{0,4000}") {
        let app = App::new(CoreConfig::new(Url::parse("https://fluxer.example/").unwrap()));
        let cleaned = clean(&app, &text, None);
        let prepared = generic(&cleaned, Some(SAMPLE_CAP));
        for limit in [NATURAL_CHUNK, SYSTEM_CHUNK] {
            for parts in [chunks(&prepared, limit), chunks_for_message(&prepared, limit)] {
                for part in parts {
                    prop_assert!(!part.is_empty());
                    prop_assert!(part.chars().count() <= limit);
                }
            }
        }
    }
}
