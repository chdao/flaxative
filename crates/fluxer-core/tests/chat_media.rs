//! The lightbox (Text chat plan, Task 16; spec §6.3): it shows one media item of a message by
//! index. Audio attachments are tested in `chat_audio_player.rs` (Daily use 25).

use fluxer_core::chat::media::media_count;
use fluxer_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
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
        items: vec![rich_message()],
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
