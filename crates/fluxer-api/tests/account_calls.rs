//! The account, security, session and data-request calls (Settings spec §8, §9): one test per
//! function asserting the method, the path, the body sent and that the answer decodes; the
//! identity check's refusal; no call sent twice; and no body in any error text.
//!
//! Bodies are the request fixtures of `fixtures/rest/account/` (Settings 3), decoded into the
//! request type and compared, as JSON, with what reached the mock server.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fluxer_api::{ApiClient, ApiError, SUDO_MODE_HEADER, SudoToken};
use fluxer_proto::models::{
    AccountDeleteResponse, BackupCodesRequest, BulkDeleteMyMessagesRequest, HarvestStatus,
    LogoutSessionsRequest, MessageFilter, PasskeyRenameRequest, PasswordChangeRequest,
    RevokeAuthorizationsRequest, Secret, SudoVerification, TotpDisableRequest, TotpEnableRequest,
    VoiceActivitySharingRequest,
};
use fluxer_proto::{Snowflake, errors};
use secrecy::{ExposeSecret, SecretString};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const SUDO_JWT: &str = "eyJhbGciOiJIUzI1NiJ9.FIXTURE-sudo-token.not-a-real-signature";
const HARVEST: Snowflake = Snowflake(1_533_494_601_170_563_090);

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/rest/{name}"))
}

/// The text of `fixtures/rest/account/<name>`.
fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(&format!("account/{name}")))
        .unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn fixture_json(name: &str) -> Value {
    serde_json::from_str(&fixture(name)).expect("fixture is JSON")
}

/// A request fixture, decoded into its request type.
fn request<T: DeserializeOwned>(name: &str) -> T {
    serde_json::from_str(&fixture(name)).expect("request fixture decodes")
}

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

/// Mounts the one route the test calls, expected exactly once, answering `answer`.
async fn route(server: &MockServer, verb: &str, route: &str, answer: ResponseTemplate) {
    Mock::given(method(verb))
        .and(path(format!("/api/v1{route}")))
        .respond_with(answer)
        .expect(1)
        .mount(server)
        .await;
}

/// The one request the server received: its method, path, and body as JSON (`None` when
/// empty).
async fn sent(server: &MockServer) -> (String, String, Option<Value>) {
    let received = server.received_requests().await.expect("recorded");
    assert_eq!(received.len(), 1, "exactly one request");
    let only = &received[0];
    let body = (!only.body.is_empty())
        .then(|| serde_json::from_slice(&only.body).expect("the body sent is JSON"));
    (only.method.to_string(), only.url.path().to_owned(), body)
}

async fn assert_sent(server: &MockServer, verb: &str, route: &str, body: Option<Value>) {
    let (sent_method, sent_path, sent_body) = sent(server).await;
    assert_eq!(sent_method, verb);
    assert_eq!(sent_path, format!("/api/v1{route}"));
    assert_eq!(sent_body, body);
}

#[tokio::test]
async fn change_password() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/password",
        json_answer(200, &fixture("password_change.json")),
    )
    .await;
    let req: PasswordChangeRequest = request("password_change_request.json");
    let answer = client(&server)
        .change_password(&req)
        .await
        .expect("changed");
    assert_eq!(answer.value.token.expose_secret(), "EXAMPLE-SESSION-TOKEN");
    assert_eq!(
        answer.value.auth_session_id_hash.expose_secret(),
        "EXAMPLE-SESSION-HASH-NEW"
    );
    assert_sent(
        &server,
        "POST",
        "/users/@me/password",
        Some(fixture_json("password_change_request.json")),
    )
    .await;
}

#[tokio::test]
async fn recovery_kit_status() {
    let server = MockServer::start().await;
    route(
        &server,
        "GET",
        "/users/@me/recovery-kit",
        json_answer(200, &fixture("recovery_kit_status.json")),
    )
    .await;
    let status = client(&server).recovery_kit_status().await.expect("status");
    assert!(status.has_recovery_kit);
    assert!(status.created_at.is_some());
    assert_sent(&server, "GET", "/users/@me/recovery-kit", None).await;
}

#[tokio::test]
async fn create_recovery_kit() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/recovery-kit",
        json_answer(200, &fixture("recovery_kit_created.json"))
            .insert_header(SUDO_MODE_HEADER, SUDO_JWT),
    )
    .await;
    let answer = client(&server)
        .create_recovery_kit(&SudoVerification::password(Secret::new("EXAMPLE-PASSWORD")))
        .await
        .expect("created");
    assert_eq!(
        answer.value.recovery_key.expose_secret(),
        "EXAMPLE-RECOVERY-KEY"
    );
    assert_eq!(answer.token, Some(SudoToken::new(SUDO_JWT)));
    assert_sent(
        &server,
        "POST",
        "/users/@me/recovery-kit",
        Some(json!({"password": "EXAMPLE-PASSWORD"})),
    )
    .await;
}

#[tokio::test]
async fn sessions() {
    let server = MockServer::start().await;
    route(
        &server,
        "GET",
        "/auth/sessions",
        json_answer(200, &fixture("sessions.json")),
    )
    .await;
    let sessions = client(&server).sessions().await.expect("sessions");
    let expected = fixture_json("sessions.json");
    assert_eq!(sessions.len(), expected.as_array().expect("a list").len());
    assert_eq!(sessions.iter().filter(|session| session.current).count(), 1);
    assert_sent(&server, "GET", "/auth/sessions", None).await;
}

#[tokio::test]
async fn logout_sessions() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/auth/sessions/logout",
        ResponseTemplate::new(204),
    )
    .await;
    let req: LogoutSessionsRequest = request("sessions_logout_request.json");
    let answer = client(&server)
        .logout_sessions(&req)
        .await
        .expect("signed out");
    assert_eq!(answer.token, None);
    assert_sent(
        &server,
        "POST",
        "/auth/sessions/logout",
        Some(fixture_json("sessions_logout_request.json")),
    )
    .await;
}

#[tokio::test]
async fn enable_totp() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/mfa/totp/enable",
        json_answer(200, &fixture("backup_codes.json")),
    )
    .await;
    let req: TotpEnableRequest = request("totp_enable_request.json");
    let answer = client(&server).enable_totp(&req).await.expect("enabled");
    assert_eq!(answer.value.backup_codes.len(), 10);
    assert_eq!(
        answer.value.backup_codes[0].code.expose_secret(),
        "test-0001"
    );
    assert_sent(
        &server,
        "POST",
        "/users/@me/mfa/totp/enable",
        Some(fixture_json("totp_enable_request.json")),
    )
    .await;
}

#[tokio::test]
async fn disable_totp() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/mfa/totp/disable",
        ResponseTemplate::new(204),
    )
    .await;
    let req: TotpDisableRequest = request("totp_disable_request.json");
    client(&server).disable_totp(&req).await.expect("disabled");
    assert_sent(
        &server,
        "POST",
        "/users/@me/mfa/totp/disable",
        Some(fixture_json("totp_disable_request.json")),
    )
    .await;
}

#[tokio::test]
async fn backup_codes() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/mfa/backup-codes",
        json_answer(200, &fixture("backup_codes.json")),
    )
    .await;
    let req: BackupCodesRequest = request("backup_codes_request.json");
    let answer = client(&server).backup_codes(&req).await.expect("codes");
    assert_eq!(answer.value.backup_codes.len(), 10);
    assert!(answer.value.backup_codes[2].consumed);
    assert_sent(
        &server,
        "POST",
        "/users/@me/mfa/backup-codes",
        Some(fixture_json("backup_codes_request.json")),
    )
    .await;
}

#[tokio::test]
async fn passkeys() {
    let server = MockServer::start().await;
    route(
        &server,
        "GET",
        "/users/@me/mfa/webauthn/credentials",
        json_answer(200, &fixture("passkeys.json")),
    )
    .await;
    let passkeys = client(&server).passkeys().await.expect("passkeys");
    assert_eq!(passkeys.len(), 2);
    assert_eq!(passkeys[0].id, "EXAMPLE-CREDENTIAL-ID-1");
    assert_eq!(passkeys[1].last_used_at, None);
    assert_sent(&server, "GET", "/users/@me/mfa/webauthn/credentials", None).await;
}

#[tokio::test]
async fn rename_passkey() {
    let server = MockServer::start().await;
    let route_path = "/users/@me/mfa/webauthn/credentials/EXAMPLE-CREDENTIAL-ID-1";
    route(&server, "PATCH", route_path, ResponseTemplate::new(204)).await;
    let req: PasskeyRenameRequest = request("passkey_rename_request.json");
    client(&server)
        .rename_passkey("EXAMPLE-CREDENTIAL-ID-1", &req)
        .await
        .expect("renamed");
    assert_sent(
        &server,
        "PATCH",
        route_path,
        Some(fixture_json("passkey_rename_request.json")),
    )
    .await;
}

#[tokio::test]
async fn delete_passkey() {
    let server = MockServer::start().await;
    let route_path = "/users/@me/mfa/webauthn/credentials/EXAMPLE-CREDENTIAL-ID-2";
    route(&server, "DELETE", route_path, ResponseTemplate::new(204)).await;
    client(&server)
        .delete_passkey("EXAMPLE-CREDENTIAL-ID-2", &SudoVerification::default())
        .await
        .expect("deleted");
    // A first try sends `{}`, as the web client does.
    assert_sent(&server, "DELETE", route_path, Some(json!({}))).await;
}

#[tokio::test]
async fn passkey_id_is_one_path_segment() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    client(&server)
        .delete_passkey("a/b?c", &SudoVerification::default())
        .await
        .expect("deleted");
    let (_, sent_path, _) = sent(&server).await;
    assert_eq!(
        sent_path,
        "/api/v1/users/@me/mfa/webauthn/credentials/a%2Fb%3Fc"
    );
}

#[tokio::test]
async fn authorizations() {
    let server = MockServer::start().await;
    route(
        &server,
        "GET",
        "/oauth2/@me/authorizations",
        json_answer(200, &fixture("authorizations.json")),
    )
    .await;
    let apps = client(&server).authorizations().await.expect("apps");
    assert_eq!(
        apps.len(),
        fixture_json("authorizations.json")
            .as_array()
            .expect("a list")
            .len()
    );
    assert_eq!(apps[0].application.id, Snowflake(1_533_494_601_170_563_080));
    assert_eq!(apps[0].scopes, ["identify", "guilds"]);
    assert_sent(&server, "GET", "/oauth2/@me/authorizations", None).await;
}

#[tokio::test]
async fn revoke_authorizations() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/oauth2/@me/authorizations/revoke",
        ResponseTemplate::new(204),
    )
    .await;
    let req: RevokeAuthorizationsRequest = request("authorizations_revoke_request.json");
    client(&server)
        .revoke_authorizations(&req)
        .await
        .expect("revoked");
    assert_sent(
        &server,
        "POST",
        "/oauth2/@me/authorizations/revoke",
        Some(fixture_json("authorizations_revoke_request.json")),
    )
    .await;
}

#[tokio::test]
async fn disable_account() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/disable",
        ResponseTemplate::new(204),
    )
    .await;
    client(&server)
        .disable_account(&SudoVerification::totp(Secret::new("123456")))
        .await
        .expect("disabled");
    assert_sent(
        &server,
        "POST",
        "/users/@me/disable",
        Some(json!({"mfa_method": "totp", "mfa_code": "123456"})),
    )
    .await;
}

#[tokio::test]
async fn delete_account() {
    // The fork the instance runs: 204, no body.
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/delete",
        ResponseTemplate::new(204),
    )
    .await;
    let answer = client(&server)
        .delete_account(&SudoVerification::default())
        .await
        .expect("deleted");
    assert_eq!(answer.value, AccountDeleteResponse::default());
    assert_sent(&server, "POST", "/users/@me/delete", Some(json!({}))).await;

    // The upstream server: `{pending_deletion_at}`.
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/delete",
        json_answer(200, &fixture("account_delete.json")),
    )
    .await;
    let answer = client(&server)
        .delete_account(&SudoVerification::password(Secret::new("EXAMPLE-PASSWORD")))
        .await
        .expect("deleted");
    assert!(answer.value.pending_deletion_at.is_some());
}

#[tokio::test]
async fn set_voice_activity_sharing() {
    let server = MockServer::start().await;
    route(
        &server,
        "PUT",
        "/users/@me/settings/voice-activity-sharing",
        json_answer(200, &fixture("user_me_account.json")),
    )
    .await;
    let req: VoiceActivitySharingRequest = request("voice_activity_sharing_request.json");
    let me = client(&server)
        .set_voice_activity_sharing(&req)
        .await
        .expect("set");
    assert!(me.last_voice_activity_sharing_change_at.is_some());
    assert_sent(
        &server,
        "PUT",
        "/users/@me/settings/voice-activity-sharing",
        Some(fixture_json("voice_activity_sharing_request.json")),
    )
    .await;
}

#[tokio::test]
async fn voice_activity_cooldown_keeps_its_code() {
    let server = MockServer::start().await;
    route(
        &server,
        "PUT",
        "/users/@me/settings/voice-activity-sharing",
        json_answer(400, &fixture("error_voice_activity_sharing_cooldown.json")),
    )
    .await;
    let error = client(&server)
        .set_voice_activity_sharing(&VoiceActivitySharingRequest {
            share_voice_activity: true,
        })
        .await
        .expect_err("on cooldown");
    assert_eq!(
        error.code(),
        Some(errors::validation::VOICE_ACTIVITY_SHARING_ON_COOLDOWN)
    );
    assert!(!error.is_sudo_verification_failure());
    assert!(!error.is_sudo_required());
}

#[tokio::test]
async fn request_harvest() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/harvest",
        json_answer(200, &fixture("harvest_created.json")),
    )
    .await;
    let created = client(&server).request_harvest().await.expect("requested");
    assert_eq!(created.harvest_id, HARVEST);
    assert_eq!(created.status, HarvestStatus::Pending);
    assert_sent(&server, "POST", "/users/@me/harvest", None).await;
}

#[tokio::test]
async fn request_filtered_harvest() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/harvest/filtered",
        json_answer(200, &fixture("harvest_created.json")),
    )
    .await;
    let filter: MessageFilter = request("harvest_filtered_request.json");
    let created = client(&server)
        .request_filtered_harvest(&filter)
        .await
        .expect("requested");
    assert_eq!(created.harvest_id, HARVEST);
    assert_sent(
        &server,
        "POST",
        "/users/@me/harvest/filtered",
        Some(fixture_json("harvest_filtered_request.json")),
    )
    .await;
}

#[tokio::test]
async fn latest_harvest() {
    let server = MockServer::start().await;
    route(
        &server,
        "GET",
        "/users/@me/harvest/latest",
        json_answer(200, &fixture("harvest_latest.json")),
    )
    .await;
    let latest = client(&server)
        .latest_harvest()
        .await
        .expect("latest")
        .expect("there is one");
    assert_eq!(latest.status, HarvestStatus::Processing);
    assert_sent(&server, "GET", "/users/@me/harvest/latest", None).await;

    // No export yet: `null`.
    let server = MockServer::start().await;
    route(
        &server,
        "GET",
        "/users/@me/harvest/latest",
        json_answer(200, "null"),
    )
    .await;
    assert!(
        client(&server)
            .latest_harvest()
            .await
            .expect("latest")
            .is_none()
    );
}

#[tokio::test]
async fn harvest_download() {
    let server = MockServer::start().await;
    let route_path = "/users/@me/harvest/1533494601170563090/download";
    route(
        &server,
        "GET",
        route_path,
        json_answer(200, &fixture("harvest_download.json")),
    )
    .await;
    let link = client(&server)
        .harvest_download(HARVEST)
        .await
        .expect("link");
    assert_eq!(
        link.download_url.expose_secret(),
        "https://example.invalid/EXAMPLE-EXPORT-LINK"
    );
    assert_sent(&server, "GET", route_path, None).await;
}

#[tokio::test]
async fn bulk_delete_my_messages() {
    let server = MockServer::start().await;
    route(
        &server,
        "POST",
        "/users/@me/messages/bulk-delete-mine",
        ResponseTemplate::new(202),
    )
    .await;
    let req: BulkDeleteMyMessagesRequest = request("bulk_delete_request.json");
    client(&server)
        .bulk_delete_my_messages(&req)
        .await
        .expect("scheduled");
    assert_sent(
        &server,
        "POST",
        "/users/@me/messages/bulk-delete-mine",
        Some(fixture_json("bulk_delete_request.json")),
    )
    .await;
}

#[tokio::test]
async fn sudo_refusal_is_lifted_as_the_existing_calls_lift_it() {
    let refusal = fixture("error_sudo_mode_required.json");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_answer(403, &refusal))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .respond_with(json_answer(403, &refusal))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .respond_with(json_answer(403, &refusal))
        .mount(&server)
        .await;
    let api = client(&server).with_sudo_token(SudoToken::new(SUDO_JWT));
    let none = SudoVerification::default;

    let refusals: Vec<(&str, ApiError)> = vec![
        (
            "change_password",
            api.change_password(&request("password_change_request.json"))
                .await
                .expect_err("refused"),
        ),
        (
            "create_recovery_kit",
            api.create_recovery_kit(&none()).await.expect_err("refused"),
        ),
        (
            "logout_sessions",
            api.logout_sessions(&request("sessions_logout_request.json"))
                .await
                .expect_err("refused"),
        ),
        (
            "enable_totp",
            api.enable_totp(&request("totp_enable_request.json"))
                .await
                .expect_err("refused"),
        ),
        (
            "disable_totp",
            api.disable_totp(&request("totp_disable_request.json"))
                .await
                .expect_err("refused"),
        ),
        (
            "backup_codes",
            api.backup_codes(&request("backup_codes_request.json"))
                .await
                .expect_err("refused"),
        ),
        (
            "rename_passkey",
            api.rename_passkey(
                "EXAMPLE-CREDENTIAL-ID-1",
                &request("passkey_rename_request.json"),
            )
            .await
            .expect_err("refused"),
        ),
        (
            "delete_passkey",
            api.delete_passkey("EXAMPLE-CREDENTIAL-ID-1", &none())
                .await
                .expect_err("refused"),
        ),
        (
            "disable_account",
            api.disable_account(&none()).await.expect_err("refused"),
        ),
        (
            "delete_account",
            api.delete_account(&none()).await.expect_err("refused"),
        ),
        (
            "bulk_delete_my_messages",
            api.bulk_delete_my_messages(&request("bulk_delete_request.json"))
                .await
                .expect_err("refused"),
        ),
    ];
    for (name, error) in &refusals {
        assert!(error.is_sudo_required(), "{name}: {error:?}");
        assert!(!error.is_sudo_verification_failure(), "{name}");
        assert_eq!(error.code(), Some(errors::SUDO_MODE_REQUIRED), "{name}");
    }
    // Every one of them is a sudo-capable request: it carried the identity check's token.
    let received = server.received_requests().await.expect("recorded");
    assert_eq!(received.len(), refusals.len());
    for sent in &received {
        assert_eq!(
            sent.headers
                .get(SUDO_MODE_HEADER)
                .and_then(|value| value.to_str().ok()),
            Some(SUDO_JWT),
            "{} {}",
            sent.method,
            sent.url.path()
        );
    }
}

#[tokio::test]
async fn non_sudo_calls_do_not_carry_the_sudo_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/auth/sessions"))
        .respond_with(json_answer(200, "[]"))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(json_answer(200, &fixture("user_me_account.json")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let api = client(&server).with_sudo_token(SudoToken::new(SUDO_JWT));
    api.sessions().await.expect("sessions");
    api.set_voice_activity_sharing(&VoiceActivitySharingRequest {
        share_voice_activity: true,
    })
    .await
    .expect("set");
    api.revoke_authorizations(&request("authorizations_revoke_request.json"))
        .await
        .expect("revoked");
    let received = server.received_requests().await.expect("recorded");
    assert_eq!(received.len(), 3);
    assert!(
        received
            .iter()
            .all(|sent| !sent.headers.contains_key(SUDO_MODE_HEADER))
    );
}

#[tokio::test]
async fn wrong_code_is_not_an_identity_check_failure() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_answer(400, &fixture("error_invalid_code.json")))
        .mount(&server)
        .await;
    let api = client(&server);
    let enable = api
        .enable_totp(&request("totp_enable_request.json"))
        .await
        .expect_err("wrong code");
    let disable = api
        .disable_totp(&request("totp_disable_request.json"))
        .await
        .expect_err("wrong code");
    for error in [enable, disable] {
        assert_eq!(
            error.code(),
            Some(errors::validation::INVALID_CODE),
            "{error:?}"
        );
        assert!(!error.is_sudo_verification_failure());
        assert!(!error.is_sudo_required());
        assert_eq!(error.to_string(), "HTTP 400: Invalid code.");
    }
}

#[tokio::test]
async fn refusals_keep_their_codes() {
    for (verb, route_path, fixture_name, code) in [
        (
            "POST",
            "/users/@me/delete",
            "error_user_owns_guilds.json",
            errors::USER_OWNS_GUILDS,
        ),
        (
            "POST",
            "/users/@me/mfa/totp/enable",
            "error_mfa_not_disabled.json",
            errors::TWO_FA_ALREADY_ENABLED,
        ),
    ] {
        let server = MockServer::start().await;
        route(
            &server,
            verb,
            route_path,
            json_answer(400, &fixture(fixture_name)),
        )
        .await;
        let api = client(&server);
        let error = if route_path.ends_with("/delete") {
            api.delete_account(&SudoVerification::default())
                .await
                .expect_err("refused")
        } else {
            api.enable_totp(&request("totp_enable_request.json"))
                .await
                .expect_err("refused")
        };
        assert_eq!(error.code(), Some(code), "{error:?}");
    }
}

#[tokio::test]
async fn no_call_is_retried() {
    // Every route answers 429 with a short wait that a `GET` elsewhere would sleep on and
    // send again; none of these calls is sent a second time.
    let server = MockServer::start().await;
    let limited = || {
        ResponseTemplate::new(429)
            .insert_header("retry-after", "0")
            .set_body_raw(
                r#"{"code":"RATE_LIMITED","message":"slow down","retry_after":0,"global":false}"#,
                "application/json",
            )
    };
    for verb in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
        Mock::given(method(verb))
            .respond_with(limited())
            .mount(&server)
            .await;
    }
    let api = client(&server);
    let none = SudoVerification::default;
    let mut outcomes: Vec<(&str, ApiError)> = Vec::new();
    macro_rules! call {
        ($name:literal, $call:expr) => {
            outcomes.push(($name, $call.await.map(drop).expect_err("rate limited")));
        };
    }
    call!(
        "change_password",
        api.change_password(&request("password_change_request.json"))
    );
    call!("recovery_kit_status", api.recovery_kit_status());
    call!("create_recovery_kit", api.create_recovery_kit(&none()));
    call!("sessions", api.sessions());
    call!(
        "logout_sessions",
        api.logout_sessions(&request("sessions_logout_request.json"))
    );
    call!(
        "enable_totp",
        api.enable_totp(&request("totp_enable_request.json"))
    );
    call!(
        "disable_totp",
        api.disable_totp(&request("totp_disable_request.json"))
    );
    call!(
        "backup_codes",
        api.backup_codes(&request("backup_codes_request.json"))
    );
    call!("passkeys", api.passkeys());
    call!(
        "rename_passkey",
        api.rename_passkey(
            "EXAMPLE-CREDENTIAL-ID-1",
            &request("passkey_rename_request.json")
        )
    );
    call!(
        "delete_passkey",
        api.delete_passkey("EXAMPLE-CREDENTIAL-ID-1", &none())
    );
    call!("authorizations", api.authorizations());
    call!(
        "revoke_authorizations",
        api.revoke_authorizations(&request("authorizations_revoke_request.json"))
    );
    call!("disable_account", api.disable_account(&none()));
    call!("delete_account", api.delete_account(&none()));
    call!(
        "set_voice_activity_sharing",
        api.set_voice_activity_sharing(&VoiceActivitySharingRequest {
            share_voice_activity: true
        })
    );
    call!("request_harvest", api.request_harvest());
    call!(
        "request_filtered_harvest",
        api.request_filtered_harvest(&request("harvest_filtered_request.json"))
    );
    call!("latest_harvest", api.latest_harvest());
    call!("harvest_download", api.harvest_download(HARVEST));
    call!(
        "bulk_delete_my_messages",
        api.bulk_delete_my_messages(&request("bulk_delete_request.json"))
    );
    assert_eq!(outcomes.len(), 21);
    for (name, error) in &outcomes {
        assert!(
            matches!(error, ApiError::RateLimited { .. }),
            "{name}: {error:?}"
        );
    }
    let received = server.received_requests().await.expect("recorded");
    assert_eq!(received.len(), outcomes.len(), "one send per call");
}

/// Every secret the request and answer fixtures hold.
const SECRETS: [&str; 15] = [
    "EXAMPLE-NEW-PASSWORD",
    "EXAMPLE-OLD-PASSWORD",
    "EXAMPLE-PASSWORD",
    "EXAMPLETOTPSECRETEXAMPLETOTPSECR",
    "123456",
    "test-0001",
    "EXAMPLE-RECOVERY-KEY",
    "EXAMPLE-SESSION-TOKEN",
    "EXAMPLE-SESSION-HASH",
    "198.51.100",
    "Exampleville",
    "EXAMPLE-EXPORT-LINK",
    "Example security key",
    "Example App",
    "1533494601170563073",
];

fn assert_quiet(name: &str, error: &ApiError) {
    for text in [error.to_string(), format!("{error:?}")] {
        for secret in SECRETS {
            assert!(!text.contains(secret), "{name}: {secret} leaked in {text}");
        }
    }
}

#[tokio::test]
async fn error_text_never_contains_the_body() {
    // Refusals: the server's error body names nothing of the request, and the request body
    // (passwords, codes, the filter) never reaches the error.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_answer(400, &fixture("error_invalid_code.json")))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .respond_with(json_answer(500, "<html>EXAMPLE-PASSWORD 123456</html>"))
        .mount(&server)
        .await;
    let api = client(&server);
    let mut errors: Vec<(&str, ApiError)> = vec![
        (
            "change_password",
            api.change_password(&request("password_change_request.json"))
                .await
                .expect_err("refused"),
        ),
        (
            "enable_totp",
            api.enable_totp(&request("totp_enable_request.json"))
                .await
                .expect_err("refused"),
        ),
        (
            "bulk_delete_my_messages",
            api.bulk_delete_my_messages(&request("bulk_delete_request.json"))
                .await
                .expect_err("refused"),
        ),
        (
            "rename_passkey",
            api.rename_passkey(
                "EXAMPLE-CREDENTIAL-ID-1",
                &request("passkey_rename_request.json"),
            )
            .await
            .expect_err("refused"),
        ),
    ];

    // Answers that do not decode: the decode error names no value of the body.
    let server = MockServer::start().await;
    let wrong_shape = |route_path: &str, body: Value| {
        Mock::given(path(format!("/api/v1{route_path}")))
            .respond_with(json_answer(200, &body.to_string()))
    };
    for mock in [
        wrong_shape(
            "/users/@me/password",
            json!({"token": ["EXAMPLE-SESSION-TOKEN"], "auth_session_id_hash": 7}),
        ),
        wrong_shape(
            "/users/@me/recovery-kit",
            json!({"recovery_key": {"EXAMPLE-RECOVERY-KEY": 1}, "created_at": "EXAMPLE-RECOVERY-KEY"}),
        ),
        wrong_shape(
            "/users/@me/mfa/backup-codes",
            json!({"backup_codes": [{"code": 1, "consumed": "test-0001"}]}),
        ),
        wrong_shape(
            "/auth/sessions",
            json!([{"id_hash": "EXAMPLE-SESSION-HASH-1", "masked_ip": 198, "current": "198.51.100.7"}]),
        ),
        wrong_shape(
            "/users/@me/harvest/1533494601170563090/download",
            json!({"download_url": "https://example.invalid/EXAMPLE-EXPORT-LINK", "expires_at": "EXAMPLE-EXPORT-LINK"}),
        ),
        wrong_shape(
            "/users/@me/mfa/webauthn/credentials",
            json!([{"id": "x", "name": "Example security key", "created_at": "Example security key"}]),
        ),
        wrong_shape(
            "/oauth2/@me/authorizations",
            json!([{"application": {"id": "Example App", "name": "Example App"}, "authorized_at": "x"}]),
        ),
    ] {
        mock.mount(&server).await;
    }
    let api = client(&server);
    errors.push((
        "change_password decode",
        api.change_password(&request("password_change_request.json"))
            .await
            .expect_err("undecodable"),
    ));
    errors.push((
        "create_recovery_kit decode",
        api.create_recovery_kit(&SudoVerification::default())
            .await
            .expect_err("undecodable"),
    ));
    errors.push((
        "backup_codes decode",
        api.backup_codes(&request("backup_codes_request.json"))
            .await
            .expect_err("undecodable"),
    ));
    errors.push((
        "sessions decode",
        api.sessions().await.expect_err("undecodable"),
    ));
    errors.push((
        "harvest_download decode",
        api.harvest_download(HARVEST)
            .await
            .expect_err("undecodable"),
    ));
    errors.push((
        "passkeys decode",
        api.passkeys().await.expect_err("undecodable"),
    ));
    errors.push((
        "authorizations decode",
        api.authorizations().await.expect_err("undecodable"),
    ));
    for (name, error) in &errors {
        assert_quiet(name, error);
    }
    assert!(
        errors[4..]
            .iter()
            .all(|(_, error)| matches!(error, ApiError::Decode(_))),
        "the wrong shapes are decode errors"
    );
}

#[tokio::test]
async fn these_calls_are_not_shown_to_the_observer() {
    // `--record` writes what the observer sees; passwords, codes, the recovery key, the new
    // token, the session list and the export link must not reach it.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/password"))
        .respond_with(json_answer(200, &fixture("password_change.json")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/auth/sessions"))
        .respond_with(json_answer(200, &fixture("sessions.json")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/api/v1/users/@me/harvest/1533494601170563090/download",
        ))
        .respond_with(json_answer(200, &fixture("harvest_download.json")))
        .mount(&server)
        .await;
    let seen = Arc::new(Mutex::new(0_usize));
    let sink = Arc::clone(&seen);
    let api = client(&server).with_observer(Arc::new(move |_| {
        *sink.lock().expect("observer lock") += 1;
    }));
    api.change_password(&request("password_change_request.json"))
        .await
        .expect("changed");
    api.sessions().await.expect("sessions");
    api.harvest_download(HARVEST).await.expect("link");
    assert_eq!(*seen.lock().expect("observer lock"), 0);
}
