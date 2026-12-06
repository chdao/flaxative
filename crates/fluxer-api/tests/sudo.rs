//! The identity check ("sudo") at the transport: the refusal that asks for it, the wrong
//! answer, the `X-Fluxer-Sudo-Mode-JWT` header sent and read, and nothing secret in `Debug`
//! output or errors.
//!
//! Server: `api/middleware/SudoModeMiddleware.ts` (the header's name),
//! `api/auth/services/SudoVerificationService.ts` (403 `SUDO_MODE_REQUIRED`, a 400
//! `INVALID_FORM_BODY` on `password`/`mfa_code`, the token set on the answer); client:
//! `feat/platform/transport/RestTransport.ts` (`isSudoRequiredFailure`,
//! `isSudoVerificationFailure`, the header read from the answer).

use std::sync::{Arc, Mutex};

use fluxer_api::{ApiClient, ApiError, Exchange, SUDO_MODE_HEADER, SudoToken};
use fluxer_proto::models::{
    GuildDeleteRequest, GuildUpdateRequest, RoleCreateRequest, Secret, SudoVerification,
    TransferOwnershipRequest,
};
use fluxer_proto::{Snowflake, errors};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{header, header_exists, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const SUDO_JWT: &str = "eyJhbGciOiJIUzI1NiJ9.FIXTURE-sudo-token.not-a-real-signature";
const NEW_JWT: &str = "eyJhbGciOiJIUzI1NiJ9.FIXTURE-renewed-token.not-a-real-signature";
const PASSWORD: &str = "fixture-password-not-real";
const SUDO_REQUIRED: &str = include_str!("../../../fixtures/rest/error_sudo_required.json");
const SUDO_INVALID: &str = include_str!("../../../fixtures/rest/error_sudo_invalid.json");
const GUILD_ADMIN: &str = include_str!("../../../fixtures/rest/guild_response_admin.json");
const ROLE: &str = include_str!("../../../fixtures/rest/role.json");
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const GUILD_PATH: &str = "/api/v1/guilds/1533494601170563073";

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

fn delete_with_password() -> GuildDeleteRequest {
    GuildDeleteRequest {
        sudo: SudoVerification::password(Secret::new(PASSWORD)),
    }
}

#[tokio::test]
async fn sudo_required_maps_to_typed_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/delete")))
        .respond_with(json_answer(403, SUDO_REQUIRED))
        .mount(&server)
        .await;

    let refused = client(&server)
        .delete_guild(GUILD, &GuildDeleteRequest::default())
        .await
        .expect_err("asks for the identity check");
    assert!(
        matches!(
            &refused,
            ApiError::Http { status: 403, code: Some(code), .. } if code == errors::SUDO_MODE_REQUIRED
        ),
        "{refused:?}"
    );
    assert!(refused.is_sudo_required());
    assert!(!refused.is_sudo_verification_failure());
    assert_eq!(refused.code(), Some(errors::SUDO_MODE_REQUIRED));
}

#[tokio::test]
async fn wrong_password_is_a_verification_failure() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/delete")))
        .respond_with(json_answer(400, SUDO_INVALID))
        .mount(&server)
        .await;

    let refused = client(&server)
        .delete_guild(GUILD, &delete_with_password())
        .await
        .expect_err("wrong password");
    // The field's own code and message, as the identity check shows them under the field.
    assert!(
        matches!(
            &refused,
            ApiError::Http { status: 400, code: Some(code), message }
                if code == errors::validation::INVALID_PASSWORD && message.starts_with("Check your email and password.")
        ),
        "{refused:?}"
    );
    assert!(refused.is_sudo_verification_failure());
    assert!(!refused.is_sudo_required());
}

/// #724: on a sudo-capable route, a refusal naming one of the identity check's fields is a
/// refused answer whatever its code (none, or a schema code), as the original decides by path.
#[tokio::test]
async fn refusal_on_a_verification_field_is_a_failure_whatever_its_code() {
    let cases = [
        (
            r#"{"code":"INVALID_FORM_BODY","message":"Input Validation Error","errors":[{"path":"password","message":"Wrong password."}]}"#,
            errors::validation::INVALID_PASSWORD,
            "Wrong password.",
        ),
        (
            r#"{"code":"INVALID_FORM_BODY","message":"Input Validation Error","errors":[{"path":"password","code":"STRING_LENGTH_INVALID","message":"Must be between 8 and 256 characters."}]}"#,
            errors::validation::INVALID_PASSWORD,
            "Must be between 8 and 256 characters.",
        ),
        (
            r#"{"code":"INVALID_FORM_BODY","message":"Input Validation Error","errors":[{"path":"mfa_code","code":"STRING_LENGTH_INVALID","message":"Must be 6 characters."}]}"#,
            errors::validation::INVALID_MFA_CODE,
            "Must be 6 characters.",
        ),
        (
            r#"{"code":"INVALID_FORM_BODY","message":"Input Validation Error","errors":[{"path":"mfa_method","message":"Invalid value."}]}"#,
            errors::validation::INVALID_MFA_CODE,
            "Invalid value.",
        ),
    ];
    for (body, code, text) in cases {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(format!("{GUILD_PATH}/delete")))
            .respond_with(json_answer(400, body))
            .mount(&server)
            .await;
        let refused = client(&server)
            .delete_guild(GUILD, &delete_with_password())
            .await
            .expect_err("refused");
        assert!(
            refused.is_sudo_verification_failure(),
            "{body}: {refused:?}"
        );
        assert_eq!(refused.code(), Some(code), "{body}");
        assert!(
            matches!(&refused, ApiError::Http { status: 400, message, .. } if message == text),
            "{body}: {refused:?}"
        );
    }
}

/// #724: a refusal of the request's own fields stays what it was, and so does a refusal on
/// `password` at a route that is not sudo-capable (the original asks again only when the
/// request carried an answer).
#[tokio::test]
async fn other_refusals_are_not_verification_failures() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/delete")))
        .respond_with(json_answer(
            400,
            r#"{"code":"INVALID_FORM_BODY","message":"Input Validation Error","errors":[{"path":"name","message":"Too long."}]}"#,
        ))
        .mount(&server)
        .await;
    let refused = client(&server)
        .delete_guild(GUILD, &delete_with_password())
        .await
        .expect_err("refused");
    assert!(!refused.is_sudo_verification_failure(), "{refused:?}");
    assert_eq!(refused.code(), Some(errors::INVALID_FORM_BODY));

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/roles")))
        .respond_with(json_answer(
            400,
            r#"{"code":"INVALID_FORM_BODY","message":"Input Validation Error","errors":[{"path":"password","message":"Not here."}]}"#,
        ))
        .mount(&server)
        .await;
    let refused = client(&server)
        .create_role(GUILD, &RoleCreateRequest::named("Role".to_owned()))
        .await
        .expect_err("refused");
    assert!(!refused.is_sudo_verification_failure(), "{refused:?}");
}

#[tokio::test]
async fn sudo_header_sent_when_token_set_and_only_on_sudo_methods() {
    let server = MockServer::start().await;
    for (verb, route) in [
        ("PATCH", GUILD_PATH.to_owned()),
        ("POST", format!("{GUILD_PATH}/delete")),
        ("POST", format!("{GUILD_PATH}/transfer-ownership")),
    ] {
        let answer = if route.ends_with("/delete") {
            ResponseTemplate::new(204)
        } else {
            json_answer(200, GUILD_ADMIN)
        };
        Mock::given(method(verb))
            .and(path(route))
            .respond_with(answer)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/roles")))
        .respond_with(json_answer(200, ROLE))
        .mount(&server)
        .await;

    let plain = client(&server);
    let with_token = plain.with_sudo_token(SudoToken::new(SUDO_JWT));
    let rename = GuildUpdateRequest {
        name: Some("Renamed".into()),
        ..GuildUpdateRequest::default()
    };
    let transfer = TransferOwnershipRequest {
        new_owner_id: Snowflake(1_533_771_692_336_222_210),
        sudo: SudoVerification::default(),
    };

    // Without a token: no header anywhere.
    plain.update_guild(GUILD, &rename).await.expect("updated");
    // With one: on the three sudo-capable methods, and not on a role write.
    with_token
        .update_guild(GUILD, &rename)
        .await
        .expect("updated");
    with_token
        .delete_guild(GUILD, &GuildDeleteRequest::default())
        .await
        .expect("deleted");
    with_token
        .transfer_ownership(GUILD, &transfer)
        .await
        .expect("transferred");
    with_token
        .create_role(GUILD, &RoleCreateRequest::named("New role".into()))
        .await
        .expect("created");

    let sent = server.received_requests().await.expect("recorded");
    let carried: Vec<Option<&str>> = sent
        .iter()
        .map(|request| {
            request
                .headers
                .get(SUDO_MODE_HEADER)
                .and_then(|value| value.to_str().ok())
        })
        .collect();
    assert_eq!(
        carried,
        vec![None, Some(SUDO_JWT), Some(SUDO_JWT), Some(SUDO_JWT), None]
    );
    // The signed-in token still goes as `Authorization` alongside it.
    assert!(sent.iter().all(|r| r.headers.contains_key("authorization")));
}

#[tokio::test]
async fn sudo_token_read_from_answer() {
    let server = MockServer::start().await;
    // The replay with the password is answered with a fresh token.
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/delete")))
        .respond_with(ResponseTemplate::new(204).insert_header(SUDO_MODE_HEADER, SUDO_JWT))
        .mount(&server)
        .await;
    // A request that sent a token gets it (or a renewed one) back.
    Mock::given(method("PATCH"))
        .and(path(GUILD_PATH))
        .and(header(SUDO_MODE_HEADER, SUDO_JWT))
        .respond_with(json_answer(200, GUILD_ADMIN).insert_header(SUDO_MODE_HEADER, NEW_JWT))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/transfer-ownership")))
        .and(header_exists(SUDO_MODE_HEADER))
        .respond_with(json_answer(200, GUILD_ADMIN))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let deleted = api
        .delete_guild(GUILD, &delete_with_password())
        .await
        .expect("deleted");
    let token = deleted.token.expect("the answer's token");
    assert_eq!(token, SudoToken::new(SUDO_JWT));

    let api = api.with_sudo_token(token);
    let updated = api
        .update_guild(
            GUILD,
            &GuildUpdateRequest {
                name: Some("Renamed".into()),
                ..GuildUpdateRequest::default()
            },
        )
        .await
        .expect("updated");
    assert_eq!(updated.token, Some(SudoToken::new(NEW_JWT)));

    // An answer without the header reports none.
    let transferred = api
        .transfer_ownership(
            GUILD,
            &TransferOwnershipRequest {
                new_owner_id: Snowflake(1_533_771_692_336_222_210),
                sudo: SudoVerification::default(),
            },
        )
        .await
        .expect("transferred");
    assert_eq!(transferred.token, None);
}

#[tokio::test]
async fn token_and_password_absent_from_debug_and_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/delete")))
        .respond_with(json_answer(400, SUDO_INVALID).insert_header(SUDO_MODE_HEADER, SUDO_JWT))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/transfer-ownership")))
        .respond_with(json_answer(200, GUILD_ADMIN).insert_header(SUDO_MODE_HEADER, NEW_JWT))
        .mount(&server)
        .await;

    // What an observer (`--record`) sees: no header at all, so never the token.
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&seen);
    let observer = Arc::new(move |exchange: &Exchange<'_>| {
        sink.lock()
            .expect("observer lock")
            .push(format!("{exchange:?}"));
    });
    let api = client(&server)
        .with_sudo_token(SudoToken::new(SUDO_JWT))
        .with_observer(observer);

    let token = SudoToken::new(SUDO_JWT);
    let request = delete_with_password();
    let transfer = TransferOwnershipRequest {
        new_owner_id: Snowflake(1_533_771_692_336_222_210),
        sudo: SudoVerification::totp(Secret::new("424242")),
    };
    let error = api
        .delete_guild(GUILD, &request)
        .await
        .expect_err("wrong password");
    let answer = api
        .transfer_ownership(GUILD, &transfer)
        .await
        .expect("transferred");

    let printed = [
        format!("{token:?}"),
        format!("{api:?}"),
        format!("{request:?}"),
        format!("{transfer:?}"),
        format!("{error:?}"),
        error.to_string(),
        format!("{answer:?}"),
    ];
    for text in &printed {
        for secret in [SUDO_JWT, NEW_JWT, PASSWORD, "424242", TOKEN] {
            assert!(!text.contains(secret), "{secret} leaked in {text}");
        }
    }
    for exchange in seen.lock().expect("observer lock").iter() {
        assert!(!exchange.contains(SUDO_JWT), "{exchange}");
        assert!(!exchange.contains(NEW_JWT), "{exchange}");
    }
}
