//! Entrance-sound, DM call and voice-region endpoints against `wiremock` (Voice plan, Task 2).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxer_api::{ApiClient, ApiError, Exchange, Observer};
use fluxer_proto::{
    CallEligibility, EntranceSound, EntranceSoundLibrary, EntranceSoundScope, RtcRegion, Snowflake,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ENTRANCE_SOUNDS: &str = include_str!("../../../fixtures/rest/entrance_sounds.json");
const RTC_REGIONS: &str = include_str!("../../../fixtures/rest/rtc_regions.json");
const ENTRANCE_SOUND_CREATED: &str =
    include_str!("../../../fixtures/rest/entrance_sound_created.json");
const ENTRANCE_QUOTA_REACHED: &str =
    include_str!("../../../fixtures/errors/entrance_sound_quota_reached.json");
const CALL_ELIGIBILITY: &str = include_str!("../../../fixtures/rest/call_eligibility.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const VOICE_CHANNEL: Snowflake = Snowflake(1_554_245_927_860_961_280);
const DM_CHANNEL: Snowflake = Snowflake(1_554_250_000_000_000_001);
const ENTRANCE_SOUND: Snowflake = Snowflake(1_554_261_000_000_000_201);
const CALL_PATH: &str = "/api/v1/channels/1554250000000000001/call";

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

#[tokio::test]
async fn post_entrance_sound_names_the_sound() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(
            "/api/v1/voice/channels/1554245927860961280/entrance-sound",
        ))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"sound_id": "1554261000000000201"})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .post_entrance_sound(VOICE_CHANNEL, ENTRANCE_SOUND)
        .await
        .expect("entrance sound");
}

#[tokio::test]
async fn post_entrance_sound_429_is_not_repeated() {
    let server = MockServer::start().await;
    // 3 per 30 s.
    Mock::given(method("POST"))
        .and(path(
            "/api/v1/voice/channels/1554245927860961280/entrance-sound",
        ))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "12"))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .post_entrance_sound(VOICE_CHANNEL, ENTRANCE_SOUND)
        .await
        .expect_err("rate limited");
    assert!(
        matches!(error, ApiError::RateLimited { retry_after } if retry_after == Duration::from_secs(12)),
        "{error:?}"
    );
}

#[tokio::test]
async fn entrance_sounds_returns_the_library() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me/entrance-sounds"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, ENTRANCE_SOUNDS))
        .expect(1)
        .mount(&server)
        .await;

    let library = client(&server).entrance_sounds().await.expect("library");
    let expected: EntranceSoundLibrary = serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture");
    assert_eq!(library, expected);
    assert_eq!(library.sounds.len(), 1);
    assert_eq!(library.selections.len(), 2);
}

#[tokio::test]
async fn call_eligibility_reads_ringable_and_silent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(CALL_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, CALL_ELIGIBILITY))
        .expect(1)
        .mount(&server)
        .await;

    let eligibility = client(&server)
        .call_eligibility(DM_CHANNEL)
        .await
        .expect("eligibility");
    assert_eq!(
        eligibility,
        CallEligibility {
            ringable: true,
            silent: false,
        }
    );
}

#[tokio::test]
async fn ring_and_stop_ringing_send_the_recipients() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{CALL_PATH}/ring")))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"recipients": ["1554240000000000002"]})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    // No list: the server rings every recipient of the channel. The body is still a JSON
    // object, which the server's validator needs.
    Mock::given(method("POST"))
        .and(path(format!("{CALL_PATH}/ring")))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{CALL_PATH}/stop-ringing")))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"recipients": ["1554240000000000002"]})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{CALL_PATH}/stop-ringing")))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let ada = [Snowflake(1_554_240_000_000_000_002)];
    api.ring(DM_CHANNEL, Some(&ada)).await.expect("ring ada");
    api.ring(DM_CHANNEL, None).await.expect("ring everyone");
    api.stop_ringing(DM_CHANNEL, Some(&ada))
        .await
        .expect("stop ringing ada");
    api.stop_ringing(DM_CHANNEL, None)
        .await
        .expect("stop ringing everyone");
}

#[tokio::test]
async fn ring_429_is_not_repeated() {
    let server = MockServer::start().await;
    // 5 per 10 s per channel.
    Mock::given(method("POST"))
        .and(path(format!("{CALL_PATH}/ring")))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0.05"))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .ring(DM_CHANNEL, None)
        .await
        .expect_err("rate limited");
    assert!(matches!(error, ApiError::RateLimited { .. }), "{error:?}");
}

#[tokio::test]
async fn end_call_accepts_204() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{CALL_PATH}/end")))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server).end_call(DM_CHANNEL).await.expect("end");
}

#[tokio::test]
async fn rtc_regions_are_listed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1554250000000000001/rtc-regions"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, RTC_REGIONS))
        .expect(1)
        .mount(&server)
        .await;

    let regions = client(&server)
        .rtc_regions(DM_CHANNEL)
        .await
        .expect("regions");
    let expected: Vec<RtcRegion> = serde_json::from_str(RTC_REGIONS).expect("fixture");
    assert_eq!(regions, expected);
    assert_eq!(regions[0].id, "us-east");
}

#[tokio::test]
async fn unauthorized_maps_to_relogin() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(CALL_PATH))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "code": "UNAUTHORIZED",
            "message": "Unauthorized"
        })))
        .mount(&server)
        .await;

    let error = client(&server)
        .call_eligibility(DM_CHANNEL)
        .await
        .expect_err("401");
    assert!(matches!(error, ApiError::Unauthorized), "{error:?}");
}

// --- Entrance-sound library (Text chat 55) ---

const NEW_SOUND: Snowflake = Snowflake(1_554_261_000_000_000_202);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);

#[tokio::test]
async fn upload_entrance_sound_posts_base64_and_parses_201() {
    let server = MockServer::start().await;
    let audio = b"OggS\x00\x02entrance-bytes";
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/entrance-sounds"))
        .and(header("authorization", TOKEN))
        // Bare base64, no `data:` prefix (`readBlobAsBase64NoPrefix`).
        .and(body_json(json!({
            "name": "Door",
            "audio": "T2dnUwACZW50cmFuY2UtYnl0ZXM=",
        })))
        .respond_with(json_body(201, ENTRANCE_SOUND_CREATED))
        .expect(1)
        .mount(&server)
        .await;

    let sound = client(&server)
        .upload_entrance_sound("Door", audio)
        .await
        .expect("upload");
    let expected: EntranceSound = serde_json::from_str(ENTRANCE_SOUND_CREATED).expect("fixture");
    assert_eq!(sound, expected);
    assert_eq!(sound.id, NEW_SOUND);
}

#[tokio::test]
async fn rename_entrance_sound_patches_name() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/users/@me/entrance-sounds/1554261000000000202",
        ))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"name": "Knock"})))
        .respond_with(json_body(200, ENTRANCE_SOUND_CREATED))
        .expect(1)
        .mount(&server)
        .await;

    let sound = client(&server)
        .rename_entrance_sound(NEW_SOUND, "Knock")
        .await
        .expect("rename");
    assert_eq!(sound.id, NEW_SOUND);
}

#[tokio::test]
async fn delete_entrance_sound_expects_204() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(
            "/api/v1/users/@me/entrance-sounds/1554261000000000202",
        ))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .delete_entrance_sound(NEW_SOUND)
        .await
        .expect("delete");
}

#[tokio::test]
async fn set_selection_puts_scope_and_null() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/users/@me/entrance-sound-selections"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "scope_id": "guild:1554245914976059392",
            "sound_id": "1554261000000000202",
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    // Clearing: the key is required and carries `null`.
    Mock::given(method("PUT"))
        .and(path("/api/v1/users/@me/entrance-sound-selections"))
        .and(body_json(json!({"scope_id": "dms", "sound_id": null})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.set_entrance_sound_selection(&EntranceSoundScope::Guild(GUILD), Some(NEW_SOUND))
        .await
        .expect("select");
    api.set_entrance_sound_selection(&EntranceSoundScope::Dms, None)
        .await
        .expect("clear");
}

#[tokio::test]
async fn quota_reached_is_a_validation_error_with_its_code() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/entrance-sounds"))
        .respond_with(json_body(400, ENTRANCE_QUOTA_REACHED))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .upload_entrance_sound("Door", b"RIFF")
        .await
        .expect_err("quota");
    match error {
        ApiError::Http {
            status,
            code,
            message,
        } => {
            assert_eq!(status, 400);
            assert_eq!(code.as_deref(), Some("ENTRANCE_SOUND_QUOTA_REACHED"));
            assert_eq!(message, "You can save at most 8 entrance sounds.");
        }
        other => panic!("{other:?}"),
    }

    // The other codes the service throws come back the same way.
    for code in [
        "ENTRANCE_SOUND_SIZE_EXCEEDS_LIMIT",
        "ENTRANCE_SOUND_DURATION_EXCEEDS_LIMIT",
        "ENTRANCE_SOUND_INVALID_FORMAT",
    ] {
        let server = MockServer::start().await;
        let body = ENTRANCE_QUOTA_REACHED.replace("ENTRANCE_SOUND_QUOTA_REACHED", code);
        Mock::given(method("POST"))
            .and(path("/api/v1/users/@me/entrance-sounds"))
            .respond_with(json_body(400, &body))
            .mount(&server)
            .await;
        let error = client(&server)
            .upload_entrance_sound("Door", b"RIFF")
            .await
            .expect_err(code);
        assert!(
            matches!(&error, ApiError::Http { status: 400, code: Some(got), .. } if got == code),
            "{error:?}"
        );
    }

    // A validation error about anything else keeps the server's top-level code.
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/users/@me/entrance-sounds/1554261000000000202",
        ))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "INVALID_FORM_BODY",
            "message": "Input Validation Error",
            "errors": [{"path": "name", "message": "Too long", "code": "STRING_LENGTH_INVALID"}],
        })))
        .mount(&server)
        .await;
    let error = client(&server)
        .rename_entrance_sound(NEW_SOUND, "x")
        .await
        .expect_err("name");
    assert!(
        matches!(&error, ApiError::Http { status: 400, code: Some(got), .. } if got == "INVALID_FORM_BODY"),
        "{error:?}"
    );
}

#[tokio::test]
async fn entrance_upload_is_not_shown_to_the_observer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/entrance-sounds"))
        .respond_with(json_body(201, ENTRANCE_SOUND_CREATED))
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
        .upload_entrance_sound("Door", b"OggS\x00\x02entrance-bytes")
        .await
        .expect("upload");
    assert!(seen.lock().expect("lock").is_empty(), "{seen:?}");
}
