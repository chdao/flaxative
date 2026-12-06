//! Channel message endpoints against `wiremock` (Foundation plan, Task 6).

use fluxer_api::ApiClient;
use fluxer_proto::models::TypingCooldowns;
use fluxer_proto::{EditMessageRequest, Message, MessagesQuery, SendMessageRequest, Snowflake};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MESSAGES_PAGE: &str = include_str!("../../../fixtures/rest/messages_page.json");
const MESSAGE_DEFAULT: &str = include_str!("../../../fixtures/rest/message_default.json");
const TYPING_COOLDOWN: &str = include_str!("../../../fixtures/rest/typing_cooldown.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const CHANNEL: Snowflake = Snowflake(1_533_494_601_355_112_451);
const MESSAGE: Snowflake = Snowflake(1_569_823_346_768_498_692);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn fixture_message() -> Message {
    serde_json::from_str(MESSAGE_DEFAULT).expect("message_default.json")
}

#[tokio::test]
async fn messages_query_encodes_before_and_limit() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1533494601355112451/messages"))
        .and(query_param("limit", "50"))
        .and(query_param("before", "1569823346768498692"))
        .and(query_param_is_missing("after"))
        .and(query_param_is_missing("around"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, MESSAGES_PAGE))
        .expect(1)
        .mount(&server)
        .await;

    let page = client(&server)
        .messages(
            CHANNEL,
            &MessagesQuery {
                limit: 50,
                before: Some(MESSAGE),
                after: None,
                around: None,
            },
        )
        .await
        .expect("messages");

    let expected: Vec<Message> = serde_json::from_str(MESSAGES_PAGE).expect("messages_page.json");
    assert!(!page.is_empty());
    // The server's order (newest first) is passed through untouched.
    assert_eq!(page, expected);
}

#[tokio::test]
async fn send_message_posts_content_and_nonce() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/messages"))
        .and(body_json(json!({"content": "hello", "nonce": "n-0001"})))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, MESSAGE_DEFAULT))
        .expect(1)
        .mount(&server)
        .await;

    let message = client(&server)
        .send_message(
            CHANNEL,
            &SendMessageRequest {
                content: "hello".to_owned(),
                nonce: "n-0001".to_owned(),
                ..SendMessageRequest::default()
            },
        )
        .await
        .expect("send_message");

    assert_eq!(message, fixture_message());
}

#[tokio::test]
async fn edit_message_patches_content() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/channels/1533494601355112451/messages/1569823346768498692",
        ))
        .and(body_json(json!({"content": "edited"})))
        .respond_with(json_body(200, MESSAGE_DEFAULT))
        .expect(1)
        .mount(&server)
        .await;

    let message = client(&server)
        .edit_message(
            CHANNEL,
            MESSAGE,
            &EditMessageRequest {
                content: Some("edited".to_owned()),
                ..EditMessageRequest::default()
            },
        )
        .await
        .expect("edit_message");

    assert_eq!(message, fixture_message());
}

#[tokio::test]
async fn delete_message_accepts_204() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(
            "/api/v1/channels/1533494601355112451/messages/1569823346768498692",
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .delete_message(CHANNEL, MESSAGE)
        .await
        .expect("delete_message");
}

#[tokio::test]
async fn typing_accepts_204() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/typing"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let cooldowns = client(&server).typing(CHANNEL).await.expect("typing");
    assert_eq!(cooldowns, TypingCooldowns::default(), "no slowmode");
}

/// With slowmode the server answers 200 and the cooldowns, which are read (#307).
#[tokio::test]
async fn typing_reads_the_slowmode_cooldowns() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/typing"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(TYPING_COOLDOWN, "application/json"))
        .expect(1)
        .mount(&server)
        .await;

    let cooldowns = client(&server).typing(CHANNEL).await.expect("typing");
    assert_eq!(
        cooldowns,
        TypingCooldowns {
            message_send_cooldown_ms: 4000,
            thread_create_cooldown_ms: 0,
        }
    );
}

/// A 200 whose body is not the cooldowns object is no cooldown, not an error: the typing
/// indicator went out.
#[tokio::test]
async fn typing_ignores_an_unexpected_200_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/typing"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!(["not", "an", "object"])))
        .expect(1)
        .mount(&server)
        .await;

    let cooldowns = client(&server).typing(CHANNEL).await.expect("typing");
    assert_eq!(cooldowns, TypingCooldowns::default());
}

/// The server validates a JSON body on ack (`MessageAckRequest`, all fields optional), so
/// an empty object is sent rather than no body.
#[tokio::test]
async fn ack_posts_an_empty_json_object() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(
            "/api/v1/channels/1533494601355112451/messages/1569823346768498692/ack",
        ))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .ack(CHANNEL, MESSAGE, &fluxer_proto::models::AckBody::default())
        .await
        .expect("ack");
}

/// `POST /users/@me/preload-messages` (#1259): the channel ids in the body, the newest message
/// of each in the answer, `null` kept as "none".
#[tokio::test]
async fn preload_messages_posts_the_channels_and_reads_the_map() {
    const PRELOAD: &str = include_str!("../../../fixtures/rest/preload_messages.json");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/preload-messages"))
        .and(body_json(
            json!({"channels": ["1533494601355112451", "1534267176632991745"]}),
        ))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, PRELOAD))
        .expect(1)
        .mount(&server)
        .await;

    let answer = client(&server)
        .preload_messages(&[CHANNEL, Snowflake(1_534_267_176_632_991_745)])
        .await
        .expect("preloaded messages");

    assert_eq!(
        answer.0.into_iter().collect::<Vec<_>>(),
        vec![
            (CHANNEL, Some(fixture_message())),
            (Snowflake(1_534_267_176_632_991_745), None),
        ]
    );
}
