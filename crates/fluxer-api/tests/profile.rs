//! `PATCH /users/@me` for the profile (`update_profile`): only the members set in the patch
//! go out, `null` removes, the identity check's answer is merged into the body, the
//! identity check's token is sent and read as on the community routes, and every refusal reads
//! as the server's field message (a refusal naming fields keeps them, #1560).
//!
//! Server: `api/user/controllers/UserAccountController.ts:134-169` (the route, with
//! `SudoModeMiddleware`), `UserUpdateWithVerificationRequest`
//! (`pkg/schema/src/domains/user/UserRequestSchemas.ts:63-129`). The error bodies are the
//! fixtures `fixtures/errors/profile_*.json` (written from the server's source, not recorded).

use std::time::Duration;

use fluxer_api::{ApiClient, ApiError, SUDO_MODE_HEADER, SudoToken};
use fluxer_proto::models::{Secret, SudoVerification, UserPatch};
use fluxer_proto::{UserPrivate, errors};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const SUDO_JWT: &str = "eyJhbGciOiJIUzI1NiJ9.FIXTURE-sudo-token.not-a-real-signature";
const NEW_JWT: &str = "eyJhbGciOiJIUzI1NiJ9.FIXTURE-renewed-token.not-a-real-signature";
const PASSWORD: &str = "fixture-password-not-real";
const ME: &str = "/api/v1/users/@me";
const ME_PROFILE: &str = include_str!("../../../fixtures/rest/user_me_profile.json");
const PATCH_REQUEST: &str = include_str!("../../../fixtures/rest/user_patch_profile_request.json");
const SUDO_REQUIRED: &str = include_str!("../../../fixtures/rest/error_sudo_required.json");
const SUDO_INVALID: &str = include_str!("../../../fixtures/rest/error_sudo_invalid.json");

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_answer(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

/// Answers `PATCH /users/@me` with the private user, only when the body is exactly `body`.
async fn expect_body(server: &MockServer, body: Value) {
    Mock::given(method("PATCH"))
        .and(path(ME))
        .and(body_json(body))
        .respond_with(json_answer(200, ME_PROFILE))
        .expect(1)
        .mount(server)
        .await;
}

/// Answers `PATCH /users/@me` with `status` and `body`, once.
async fn refuse(server: &MockServer, status: u16, body: &str) {
    Mock::given(method("PATCH"))
        .and(path(ME))
        .respond_with(json_answer(status, body))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn text_change_sends_only_that_member() {
    let server = MockServer::start().await;
    expect_body(&server, json!({"bio": "Hello there."})).await;
    let patch = UserPatch {
        bio: Some(Some("Hello there.".into())),
        ..UserPatch::default()
    };
    client(&server)
        .update_profile(&patch, None)
        .await
        .expect("saved");
}

#[tokio::test]
async fn removal_sends_null() {
    let server = MockServer::start().await;
    expect_body(
        &server,
        json!({"avatar": null, "pronouns": null, "accent_color": null}),
    )
    .await;
    let patch = UserPatch {
        avatar: Some(None),
        pronouns: Some(None),
        accent_color: Some(None),
        ..UserPatch::default()
    };
    client(&server)
        .update_profile(&patch, None)
        .await
        .expect("saved");
}

#[tokio::test]
async fn image_member_is_sent_as_given() {
    let server = MockServer::start().await;
    let expected: Value = serde_json::from_str(PATCH_REQUEST).expect("fixture is JSON");
    expect_body(&server, expected).await;
    let patch: UserPatch = serde_json::from_str(PATCH_REQUEST).expect("fixture is a patch");
    // The `data:` URI is not touched: the server keeps what follows the first comma.
    assert!(matches!(&patch.avatar, Some(Some(uri)) if uri.starts_with("data:image/png;base64,")));
    client(&server)
        .update_profile(&patch, None)
        .await
        .expect("saved");
}

#[tokio::test]
async fn empty_answer_writes_nothing_more() {
    let server = MockServer::start().await;
    expect_body(&server, json!({"username": "new_name"})).await;
    let patch = UserPatch {
        username: Some("new_name".into()),
        ..UserPatch::default()
    };
    client(&server)
        .update_profile(&patch, Some(&SudoVerification::default()))
        .await
        .expect("saved");
}

#[tokio::test]
async fn username_with_password_merges_the_answer() {
    let server = MockServer::start().await;
    expect_body(
        &server,
        json!({"username": "new_name", "password": PASSWORD}),
    )
    .await;
    let patch = UserPatch {
        username: Some("new_name".into()),
        ..UserPatch::default()
    };
    let answer = SudoVerification::password(Secret::new(PASSWORD));
    client(&server)
        .update_profile(&patch, Some(&answer))
        .await
        .expect("saved");
}

#[tokio::test]
async fn username_with_a_code_merges_the_answer() {
    let server = MockServer::start().await;
    expect_body(
        &server,
        json!({"username": "new_name", "mfa_method": "totp", "mfa_code": "123456"}),
    )
    .await;
    let patch = UserPatch {
        username: Some("new_name".into()),
        ..UserPatch::default()
    };
    let answer = SudoVerification::totp(Secret::new("123456"));
    client(&server)
        .update_profile(&patch, Some(&answer))
        .await
        .expect("saved");
}

#[tokio::test]
async fn sudo_token_is_sent_and_the_renewed_one_kept() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ME))
        .and(header(SUDO_MODE_HEADER, SUDO_JWT))
        .respond_with(json_answer(200, ME_PROFILE).insert_header(SUDO_MODE_HEADER, NEW_JWT))
        .expect(1)
        .mount(&server)
        .await;
    let patch = UserPatch {
        username: Some("new_name".into()),
        ..UserPatch::default()
    };
    let saved = client(&server)
        .with_sudo_token(SudoToken::new(SUDO_JWT))
        .update_profile(&patch, None)
        .await
        .expect("saved");
    assert_eq!(saved.token, Some(SudoToken::new(NEW_JWT)));
    assert_eq!(saved.value.username, "charles");
}

#[tokio::test]
async fn answer_without_a_token_has_none() {
    let server = MockServer::start().await;
    expect_body(&server, json!({"global_name": "C"})).await;
    let patch = UserPatch {
        global_name: Some(Some("C".into())),
        ..UserPatch::default()
    };
    let saved = client(&server)
        .update_profile(&patch, None)
        .await
        .expect("saved");
    assert_eq!(saved.token, None);
}

#[tokio::test]
async fn sudo_required_is_recognised() {
    let server = MockServer::start().await;
    refuse(&server, 403, SUDO_REQUIRED).await;
    let patch = UserPatch {
        username: Some("new_name".into()),
        ..UserPatch::default()
    };
    let refused = client(&server)
        .update_profile(&patch, None)
        .await
        .expect_err("asks for the identity check");
    assert!(refused.is_sudo_required(), "{refused:?}");
    assert!(!refused.is_sudo_verification_failure());
    assert_eq!(refused.code(), Some(errors::SUDO_MODE_REQUIRED));
}

#[tokio::test]
async fn wrong_password_is_a_verification_failure() {
    let server = MockServer::start().await;
    refuse(&server, 400, SUDO_INVALID).await;
    let patch = UserPatch {
        username: Some("new_name".into()),
        ..UserPatch::default()
    };
    let answer = SudoVerification::password(Secret::new(PASSWORD));
    let refused = client(&server)
        .update_profile(&patch, Some(&answer))
        .await
        .expect_err("wrong password");
    assert!(refused.is_sudo_verification_failure(), "{refused:?}");
    assert!(!refused.is_sudo_required());
    assert_eq!(refused.code(), Some(errors::validation::INVALID_PASSWORD));
}

/// The refusal in `fixture` reads as the server's message, which is what the form shows.
async fn refusal_message(fixture: &str) -> (Option<String>, String) {
    let server = MockServer::start().await;
    refuse(&server, 400, fixture).await;
    let patch = UserPatch {
        bio: Some(Some("x".into())),
        ..UserPatch::default()
    };
    match client(&server).update_profile(&patch, None).await {
        Err(ApiError::Http {
            status: 400,
            code,
            message,
        }) => (code, message),
        // A refusal naming fields keeps them, for the form to show under them (#1560).
        Err(ApiError::Invalid { message, fields }) => {
            assert!(!fields.is_empty());
            (Some("INVALID_FORM_BODY".to_owned()), message)
        }
        other => panic!("not a 400: {other:?}"),
    }
}

/// #1560: a refusal naming fields is `ApiError::Invalid` with its field paths.
#[tokio::test]
async fn field_refusal_keeps_its_paths() {
    const FIXTURE: &str = include_str!("../../../fixtures/errors/profile_bio_too_long.json");
    let server = MockServer::start().await;
    refuse(&server, 400, FIXTURE).await;
    let patch = UserPatch {
        bio: Some(Some("x".into())),
        ..UserPatch::default()
    };
    let error = client(&server)
        .update_profile(&patch, None)
        .await
        .expect_err("refused");
    let ApiError::Invalid { message, fields } = error else {
        panic!("expected field errors, got {error:?}");
    };
    assert_eq!(message, field_message(FIXTURE));
    let paths: Vec<&str> = fields.iter().map(|field| field.path.as_str()).collect();
    assert_eq!(paths, ["bio"]);
}

/// The message of the one `errors[]` entry of a fixture.
fn field_message(fixture: &str) -> String {
    let body: Value = serde_json::from_str(fixture).expect("fixture is JSON");
    body["errors"][0]["message"]
        .as_str()
        .expect("a field message")
        .to_owned()
}

macro_rules! field_refusal {
    ($name:ident, $file:literal) => {
        #[tokio::test]
        async fn $name() {
            const FIXTURE: &str = include_str!(concat!("../../../fixtures/errors/", $file));
            let (code, message) = refusal_message(FIXTURE).await;
            assert_eq!(message, field_message(FIXTURE));
            assert_eq!(code.as_deref(), Some("INVALID_FORM_BODY"));
        }
    };
}

field_refusal!(
    image_too_large_message_is_the_fields,
    "profile_image_too_large.json"
);
field_refusal!(
    invalid_image_message_is_the_fields,
    "profile_invalid_image.json"
);
field_refusal!(
    animated_avatar_message_is_the_fields,
    "profile_animated_avatar.json"
);
field_refusal!(
    banner_not_entitled_message_is_the_fields,
    "profile_banner_not_entitled.json"
);
field_refusal!(
    avatar_rate_message_is_the_fields,
    "profile_avatar_rate.json"
);
field_refusal!(bio_rate_message_is_the_fields, "profile_bio_rate.json");
field_refusal!(
    bio_too_long_message_is_the_fields,
    "profile_bio_too_long.json"
);
field_refusal!(
    global_name_invalid_message_is_the_fields,
    "profile_global_name_invalid.json"
);
field_refusal!(
    username_taken_message_is_the_fields,
    "profile_username_taken.json"
);
field_refusal!(
    username_rate_message_is_the_fields,
    "profile_username_rate.json"
);
field_refusal!(
    username_invalid_message_is_the_fields,
    "profile_username_invalid.json"
);

#[tokio::test]
async fn content_blocked_message_is_the_fields() {
    const FIXTURE: &str = include_str!("../../../fixtures/errors/profile_content_blocked.json");
    let (code, message) = refusal_message(FIXTURE).await;
    assert_eq!(code.as_deref(), Some("CONTENT_BLOCKED"));
    assert_eq!(message, "This content was blocked by safety systems.");
}

#[tokio::test]
async fn rate_limited_carries_the_wait() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ME))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "3")
                .set_body_raw(
                    r#"{"code":"RATE_LIMITED","message":"You are being rate limited.","retry_after":3,"global":false}"#,
                    "application/json",
                ),
        )
        // Never sent a second time: the wait is the caller's.
        .expect(1)
        .mount(&server)
        .await;
    let patch = UserPatch {
        pronouns: Some(Some("they/them".into())),
        ..UserPatch::default()
    };
    let refused = client(&server)
        .update_profile(&patch, None)
        .await
        .expect_err("rate limited");
    assert!(
        matches!(refused, ApiError::RateLimited { retry_after } if retry_after == Duration::from_secs(3)),
        "{refused:?}"
    );
}

#[tokio::test]
async fn answer_is_the_private_user_with_profile_fields() {
    let server = MockServer::start().await;
    expect_body(&server, json!({"accent_color": 4_604_377})).await;
    let patch = UserPatch {
        accent_color: Some(Some(4_604_377)),
        ..UserPatch::default()
    };
    let saved = client(&server)
        .update_profile(&patch, None)
        .await
        .expect("saved");
    let expected: UserPrivate = serde_json::from_str(ME_PROFILE).expect("fixture");
    assert_eq!(saved.value, expected);
    assert_eq!(
        saved.value.bio.as_deref(),
        Some("Building a native client. :wave:")
    );
    assert_eq!(saved.value.pronouns.as_deref(), Some("he/him"));
    assert_eq!(saved.value.banner.as_deref(), Some("e47d52a8"));
    assert_eq!(saved.value.banner_color, Some(15_548_997));
    assert_eq!(saved.value.accent_color, Some(4_604_377));
    assert_eq!(saved.value.traits, vec!["premium".to_owned()]);
}

#[tokio::test]
async fn no_request_body_in_error_or_debug() {
    const BIO_MARK: &str = "BIO-MARK-7f3a";
    const NAME_MARK: &str = "NAME-MARK-7f3a";
    const IMAGE_MARK: &str = "SU1BR0UtTUFSSy03ZjNh";
    let patch = UserPatch {
        username: Some(NAME_MARK.into()),
        global_name: Some(Some(NAME_MARK.into())),
        pronouns: Some(Some(BIO_MARK.into())),
        bio: Some(Some(BIO_MARK.into())),
        avatar: Some(Some(format!("data:image/png;base64,{IMAGE_MARK}"))),
        banner: Some(Some(format!("data:image/gif;base64,{IMAGE_MARK}"))),
        ..UserPatch::default()
    };
    let answer = SudoVerification::password(Secret::new(PASSWORD));
    let marks = [BIO_MARK, NAME_MARK, IMAGE_MARK, PASSWORD, "base64"];

    let mut failures = Vec::new();
    // A refusal, a 5xx without a JSON body, a rate limit and an unreachable server.
    for (status, body) in [
        (
            400,
            include_str!("../../../fixtures/errors/profile_bio_too_long.json"),
        ),
        (500, "<html>Internal Server Error</html>"),
        (429, r#"{"retry_after":1}"#),
    ] {
        let server = MockServer::start().await;
        refuse(&server, status, body).await;
        failures.push(
            client(&server)
                .update_profile(&patch, Some(&answer))
                .await
                .expect_err("refused"),
        );
    }
    let gone = MockServer::start().await;
    let unreachable = client(&gone);
    drop(gone);
    failures.push(
        unreachable
            .update_profile(&patch, Some(&answer))
            .await
            .expect_err("unreachable"),
    );
    // A success whose body cannot be read.
    let server = MockServer::start().await;
    refuse(&server, 200, "not json").await;
    failures.push(
        client(&server)
            .update_profile(&patch, Some(&answer))
            .await
            .expect_err("undecodable"),
    );

    for failure in &failures {
        for text in [format!("{failure:?}"), format!("{failure}")] {
            for mark in marks {
                assert!(!text.contains(mark), "{mark} leaked into an error");
            }
        }
    }
    // The patch itself shows lengths only for the profile's content.
    let shown = format!("{patch:?}");
    for mark in [BIO_MARK, NAME_MARK, IMAGE_MARK] {
        assert!(
            !shown.contains(mark),
            "{mark} leaked into Debug of the patch"
        );
    }
}

/// #1095: the badge preview posts the settings and reads every own badge.
#[tokio::test]
async fn badge_preview_posts_the_settings() {
    use fluxer_proto::models::ProfileBadgePreviewRequest;
    const PREVIEW: &str = include_str!("../../../fixtures/rest/profile_badge_preview.json");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/profile-badges/preview"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "hidden_profile_badges": ["premium"],
            "premium_badge_masked": false,
            "premium_badge_timestamp_hidden": true,
            "operator_pass_badge_timestamp_hidden": false,
            "operator_pass_badge_count_hidden": false,
        })))
        .respond_with(json_answer(200, PREVIEW))
        .expect(1)
        .mount(&server)
        .await;
    let request = ProfileBadgePreviewRequest {
        hidden_profile_badges: vec!["premium".to_owned()],
        premium_badge_timestamp_hidden: true,
        ..ProfileBadgePreviewRequest::default()
    };
    let preview = client(&server)
        .preview_profile_badges(&request)
        .await
        .expect("previewed");
    assert_eq!(preview.own_badges.len(), 3);
    assert!(preview.own_badges[1].hidden);
}
