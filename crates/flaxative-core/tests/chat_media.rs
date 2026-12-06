//! The lightbox (Text chat plan, Task 16; spec §6.3): it shows one media item of a message by
//! index. Audio attachments are tested in `chat_audio_player.rs` (Daily use 25).

use flaxative_core::chat::media::{
    LightboxItem, LightboxSource, embed_items, lightbox_items, media_count,
};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const ADA: u64 = 1_554_240_000_000_000_002;
/// Guild text channel of the `READY` fixture; its last message is `…0002`.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// A message with two voice clips, a file and three pictures.
const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_002);
const CLIP_A: Snowflake = Snowflake(1_554_250_000_000_000_101);
const CLIP_B: Snowflake = Snowflake(1_554_250_000_000_000_102);
const FILE: Snowflake = Snowflake(1_554_250_000_000_000_103);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn attachment(id: Snowflake, filename: &str, content_type: &str) -> serde_json::Value {
    json!({
        "id": id.to_string(),
        "filename": filename,
        "content_type": content_type,
        "size": 1000,
        "url": format!("https://media.example/attachments/{id}/{filename}"),
        "proxy_url": format!("https://media.example/attachments/{id}/{filename}"),
    })
}

fn rich_message() -> Message {
    serde_json::from_value(json!({
        "id": MESSAGE.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": [
            attachment(CLIP_A, "a.ogg", "audio/ogg"),
            attachment(Snowflake(1_554_250_000_000_000_201), "1.png", "image/png"),
            attachment(CLIP_B, "b.mp3", "audio/mpeg"),
            attachment(FILE, "notes.txt", "text/plain"),
            attachment(Snowflake(1_554_250_000_000_000_202), "2.mp4", "video/mp4"),
            attachment(Snowflake(1_554_250_000_000_000_203), "3.webp", "image/webp"),
        ],
    }))
    .expect("message")
}

/// Logged in, `READY` received, `TEXT` open with `rich_message` loaded.
fn app() -> App {
    app_with(vec![rich_message()])
}

/// Logged in, `READY` received, `TEXT` open with `items` loaded.
fn app_with(items: Vec<Message>) -> App {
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
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items,
    }));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

#[test]
fn lightbox_index_navigation() {
    let mut app = app();
    // Pictures and videos, in message order; the clips and the file are not media.
    assert_eq!(media_count(&rich_message()), 3);

    let open = |index| {
        user(UserAction::OpenMedia {
            channel_id: TEXT,
            message_id: MESSAGE,
            index,
        })
    };
    app.apply(open(0));
    let lightbox = app.chat.media.lightbox.expect("open");
    assert_eq!(
        (lightbox.channel_id, lightbox.message_id, lightbox.index),
        (TEXT, MESSAGE, 0)
    );
    // Next and previous are opens of the neighbouring index.
    app.apply(open(2));
    assert_eq!(app.chat.media.lightbox.map(|l| l.index), Some(2));
    app.apply(open(1));
    assert_eq!(app.chat.media.lightbox.map(|l| l.index), Some(1));
    // Past the end stays where it is.
    app.apply(open(3));
    assert_eq!(app.chat.media.lightbox.map(|l| l.index), Some(1));

    app.apply(user(UserAction::CloseMedia));
    assert!(app.chat.media.lightbox.is_none());

    // Nothing opens on an unknown message, or past the end.
    app.apply(user(UserAction::OpenMedia {
        channel_id: TEXT,
        message_id: Snowflake(42),
        index: 0,
    }));
    assert!(app.chat.media.lightbox.is_none());
    app.apply(open(3));
    assert!(app.chat.media.lightbox.is_none());

    // The message going away closes it.
    app.apply(open(2));
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageDelete {
        id: MESSAGE,
        channel_id: TEXT,
        guild_id: None,
    }));
    assert!(app.chat.media.lightbox.is_none());
}

/// An embed with a picture of its own.
fn embed(url: &str, image: Option<&str>) -> serde_json::Value {
    let mut embed = json!({"type": "rich", "url": url, "title": "A post"});
    if let Some(image) = image {
        embed["image"] = json!({
            "url": format!("https://pics.example/{image}"),
            "proxy_url": format!("https://media.example/external/{image}"),
            "width": 640,
            "height": 480,
        });
    }
    embed
}

const EMBEDS: Snowflake = Snowflake(1_554_250_000_000_000_003);

fn embed_message(embeds: Vec<serde_json::Value>) -> Message {
    serde_json::from_value(json!({
        "id": EMBEDS.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "https://site.example/post",
        "timestamp": "2026-11-11T14:01:00.000Z",
        "embeds": embeds,
    }))
    .expect("message")
}

/// The embeds sharing a URL make a gallery the lightbox steps through (#319); an embed
/// without one shows its own picture alone.
#[test]
fn embed_items_are_the_gallery_else_the_picture() {
    let gallery = embed_message(vec![
        embed("https://site.example/post", Some("1.png")),
        embed("https://site.example/post/", Some("2.png")),
        embed("https://site.example/post", Some("1.png")),
        embed("https://other.example/", Some("3.png")),
        embed("https://site.example/post", Some("4.png")),
    ]);
    let items = embed_items(&gallery.embeds, 0);
    let urls: Vec<(usize, &str)> = items
        .iter()
        .map(|item| (item.embed_index, item.picture.url.as_str()))
        .collect();
    // Repeats left out, another URL's embed not part of it.
    assert_eq!(
        urls,
        vec![
            (0, "https://pics.example/1.png"),
            (1, "https://pics.example/2.png"),
            (4, "https://pics.example/4.png"),
        ]
    );
    // The other URL's embed: its picture alone.
    let single = embed_items(&gallery.embeds, 3);
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].embed_index, 3);
    assert!(single[0].clip.is_none());
    // No picture, no gallery: nothing; an index past the end: nothing.
    let bare = embed_message(vec![embed("https://site.example/post", None)]);
    assert!(embed_items(&bare.embeds, 0).is_empty());
    assert!(embed_items(&bare.embeds, 5).is_empty());
    // The attachments' items are a separate list.
    assert!(lightbox_items(&gallery, LightboxSource::Attachments).is_empty());
    assert!(matches!(
        lightbox_items(&gallery, LightboxSource::Embed(0))[2],
        LightboxItem::Embed(item) if item.embed_index == 4
    ));
}

#[test]
fn embed_lightbox_steps_through_the_gallery() {
    let mut app = app_with(vec![embed_message(vec![
        embed("https://site.example/post", Some("1.png")),
        embed("https://site.example/post", Some("2.png")),
    ])]);
    let open = |index| {
        user(UserAction::OpenEmbedMedia {
            channel_id: TEXT,
            message_id: EMBEDS,
            embed_index: 0,
            index,
        })
    };
    app.apply(open(1));
    let lightbox = app.chat.media.lightbox.expect("open");
    assert_eq!(
        (lightbox.message_id, lightbox.index, lightbox.source),
        (EMBEDS, 1, LightboxSource::Embed(0))
    );
    // Past the gallery's end stays where it is.
    app.apply(open(2));
    assert_eq!(app.chat.media.lightbox.map(|l| l.index), Some(1));
    // An edit that drops the item closes it.
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageUpdate(Box::new(
        serde_json::from_value(json!({
            "id": EMBEDS.to_string(),
            "channel_id": TEXT.to_string(),
            "embeds": [embed("https://site.example/post", Some("1.png"))],
        }))
        .expect("update"),
    ))));
    assert!(app.chat.media.lightbox.is_none());
}
