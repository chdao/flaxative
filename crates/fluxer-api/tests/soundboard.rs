//! Soundboard endpoints and media download against `wiremock` (Voice plan, Task 2).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxer_api::{ApiClient, ApiError, Exchange, Observer, SoundUpload};
use fluxer_proto::{Snowflake, SoundboardSound, SoundboardSoundList, UpdateSoundboardSoundRequest};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SOUND: &str = include_str!("../../../fixtures/rest/soundboard_sound.json");
const SOUNDS: &str = include_str!("../../../fixtures/rest/soundboard_sounds.json");
const DEFAULT_SOUNDS: &str = include_str!("../../../fixtures/rest/soundboard_default_sounds.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const CHANNEL: Snowflake = Snowflake(1_554_245_927_860_961_280);
const SOUND_ID: Snowflake = Snowflake(1_554_260_000_000_000_101);
const SOUNDS_PATH: &str = "/api/v1/guilds/1554245914976059392/soundboard-sounds";
const SOUND_PATH: &str = "/api/v1/guilds/1554245914976059392/soundboard-sounds/1554260000000000101";
const SEND_PATH: &str = "/api/v1/channels/1554245927860961280/send-soundboard-sound";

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

fn fixture_sound() -> SoundboardSound {
    serde_json::from_str(SOUND).expect("soundboard_sound.json")
}

#[tokio::test]
async fn default_sounds_are_listed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/soundboard-default-sounds"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, DEFAULT_SOUNDS))
        .expect(1)
        .mount(&server)
        .await;

    let sounds = client(&server)
        .soundboard_default_sounds()
        .await
        .expect("default sounds");
    let expected: Vec<SoundboardSound> = serde_json::from_str(DEFAULT_SOUNDS).expect("fixture");
    assert_eq!(sounds, expected);
    assert_eq!(sounds[0].url, None);
}

#[tokio::test]
async fn guild_sounds_unwrap_the_items_list() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(SOUNDS_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, SOUNDS))
        .expect(1)
        .mount(&server)
        .await;

    let sounds = client(&server)
        .guild_soundboard_sounds(GUILD)
        .await
        .expect("guild sounds");
    let expected: SoundboardSoundList = serde_json::from_str(SOUNDS).expect("fixture");
    assert_eq!(sounds.len(), 2);
    assert_eq!(sounds, expected.items);
}

#[tokio::test]
async fn create_sound_sends_data_uri() {
    let server = MockServer::start().await;
    // "ID3" + three bytes that exercise base64 padding and the non-URL alphabet (`+`, `/`).
    let audio = [b'I', b'D', b'3', 0xfb, 0xff, 0xfe, 0x01];
    Mock::given(method("POST"))
        .and(path(SOUNDS_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "name": "airhorn",
            "sound": "data:audio/mpeg;base64,SUQz+//+AQ==",
            "volume": 0.8,
            "emoji_name": "📯"
        })))
        .respond_with(json_body(200, SOUND))
        .expect(1)
        .mount(&server)
        .await;

    let created = client(&server)
        .create_soundboard_sound(
            GUILD,
            &SoundUpload {
                name: "airhorn",
                content_type: "audio/mpeg",
                audio: &audio,
                volume: Some(0.8),
                emoji_id: None,
                emoji_name: Some("📯"),
            },
        )
        .await
        .expect("create");
    assert_eq!(created, fixture_sound());
}

#[tokio::test]
async fn create_sound_leaves_unset_options_out() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(SOUNDS_PATH))
        .and(body_json(json!({
            "name": "blip",
            "sound": "data:audio/ogg;base64,T2dnUw==",
            "emoji_id": "77"
        })))
        .respond_with(json_body(200, SOUND))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .create_soundboard_sound(
            GUILD,
            &SoundUpload {
                name: "blip",
                content_type: "audio/ogg",
                audio: b"OggS",
                volume: None,
                emoji_id: Some(Snowflake(77)),
                emoji_name: None,
            },
        )
        .await
        .expect("create");
}

#[tokio::test]
async fn create_sound_is_not_shown_to_the_observer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(SOUNDS_PATH))
        .respond_with(json_body(200, SOUND))
        .expect(1)
        .mount(&server)
        .await;

    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&seen);
    let observer: Observer = Arc::new(move |exchange: &Exchange<'_>| {
        sink.lock()
            .expect("lock")
            .push(format!("{} {}", exchange.method, exchange.url));
    });
    client(&server)
        .with_observer(observer)
        .create_soundboard_sound(
            GUILD,
            &SoundUpload {
                name: "blip",
                content_type: "audio/ogg",
                audio: b"OggS\x00\x02sound-bytes",
                volume: None,
                emoji_id: None,
                emoji_name: None,
            },
        )
        .await
        .expect("create");
    assert!(seen.lock().expect("lock").is_empty(), "{seen:?}");
}

#[tokio::test]
async fn update_sound_patches_only_what_is_set() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(SOUND_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"volume": 0.25, "emoji_name": null})))
        .respond_with(json_body(200, SOUND))
        .expect(1)
        .mount(&server)
        .await;

    let updated = client(&server)
        .update_soundboard_sound(
            GUILD,
            SOUND_ID,
            &UpdateSoundboardSoundRequest {
                volume: Some(0.25),
                emoji_name: Some(None),
                ..UpdateSoundboardSoundRequest::default()
            },
        )
        .await
        .expect("update");
    assert_eq!(updated, fixture_sound());
}

#[tokio::test]
async fn delete_sound_accepts_204() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(SOUND_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .delete_soundboard_sound(GUILD, SOUND_ID)
        .await
        .expect("delete");
}

#[tokio::test]
async fn send_sound_posts_the_sound_and_its_guild() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "sound_id": "1554260000000000101",
            "source_guild_id": "1554245914976059392"
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    // A default sound has no guild: the member is left out, as the app does.
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .and(body_json(json!({"sound_id": "1"})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.send_soundboard_sound(CHANNEL, SOUND_ID, Some(GUILD))
        .await
        .expect("send a guild sound");
    api.send_soundboard_sound(CHANNEL, Snowflake(1), None)
        .await
        .expect("send a default sound");
}

#[tokio::test]
async fn send_sound_429_exposes_retry_after() {
    let server = MockServer::start().await;
    // 10 sends per 10 s per user. The send is not repeated: the caller starts a cooldown.
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "2.5")
                .set_body_json(json!({
                    "code": "RATE_LIMITED",
                    "message": "You are being rate limited.",
                    "global": false,
                    "retry_after": 7.0
                })),
        )
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .send_soundboard_sound(CHANNEL, SOUND_ID, Some(GUILD))
        .await
        .expect_err("rate limited");
    assert!(
        matches!(error, ApiError::RateLimited { retry_after } if retry_after == Duration::from_millis(2500)),
        "{error:?}"
    );
}

#[tokio::test]
async fn send_sound_429_without_a_header_reads_the_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({
            "code": "RATE_LIMITED",
            "retry_after": 4
        })))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .send_soundboard_sound(CHANNEL, SOUND_ID, None)
        .await
        .expect_err("rate limited");
    assert!(
        matches!(error, ApiError::RateLimited { retry_after } if retry_after == Duration::from_secs(4)),
        "{error:?}"
    );
}

#[tokio::test]
async fn send_sound_permission_error_keeps_the_code() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "code": "MISSING_PERMISSIONS",
            "message": "Missing permissions"
        })))
        .mount(&server)
        .await;

    let error = client(&server)
        .send_soundboard_sound(CHANNEL, SOUND_ID, None)
        .await
        .expect_err("forbidden");
    assert!(
        matches!(&error, ApiError::Http { status: 403, code: Some(code), .. } if code == "MISSING_PERMISSIONS"),
        "{error:?}"
    );
}

#[tokio::test]
async fn fetch_media_downloads_without_credentials() {
    let server = MockServer::start().await;
    let audio: Vec<u8> = (0..=255).cycle().take(70_000).collect();
    Mock::given(method("GET"))
        .and(path("/soundboard-sounds/1554245914976059392/9f2c.mp3"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(audio.clone(), "audio/mpeg"))
        .expect(1)
        .mount(&server)
        .await;

    let url = format!(
        "{}/soundboard-sounds/1554245914976059392/9f2c.mp3",
        server.uri()
    );
    let bytes = client(&server).fetch_media(&url).await.expect("media");
    assert_eq!(&bytes[..], &audio[..]);

    // The URL comes from a dispatch and points at the media endpoint, another origin: neither
    // the token nor the installation id goes there.
    let requests = server.received_requests().await.expect("recorded requests");
    assert_eq!(requests.len(), 1);
    for name in ["authorization", "x-fluxer-client-installation-id"] {
        assert!(
            !requests[0].headers.contains_key(name),
            "{name} was sent to the media endpoint"
        );
    }
}

#[tokio::test]
async fn fetch_media_maps_failures() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gone.mp3"))
        .respond_with(ResponseTemplate::new(404).set_body_string("<html>not found</html>"))
        .mount(&server)
        .await;

    let api = client(&server);
    let error = api
        .fetch_media(&format!("{}/gone.mp3", server.uri()))
        .await
        .expect_err("404");
    assert!(
        matches!(
            error,
            ApiError::Http {
                status: 404,
                code: None,
                ..
            }
        ),
        "{error:?}"
    );

    // Not a URL at all (server data): an error, not a panic.
    for bad in [
        "",
        "not a url",
        "file:///etc/passwd",
        "data:audio/mpeg;base64,AAAA",
    ] {
        let error = api.fetch_media(bad).await.expect_err(bad);
        assert!(
            matches!(error, ApiError::Transport(_)),
            "{bad:?}: {error:?}"
        );
    }
}
