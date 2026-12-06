//! "Forgot your password?" of the devserver (#1350), through `fluxer-api`: the
//! `forgot_password`, `forgot_password_expired` and `forgot_password_email` scenarios, the
//! recovery kit (with and without a second factor, a used key), the reset link (valid once,
//! expired) and the discovery document each announces.

use std::path::PathBuf;

use fluxer_api::{ApiClient, ApiError, FormOutcome};
use fluxer_devserver::{
    COMMON_PASSWORD, DEMO_LOGIN, DevServer, MFA_CODE, MFA_LOGIN, RECOVERY_KEY, RESET_TOKEN,
    RESET_TOKEN_MFA,
};
use fluxer_proto::{LoginResponse, MfaTotpRequest, RecoverAccountRequest, ResetPasswordRequest};
use secrecy::SecretString;
use uuid::Uuid;

fn spawn(scenario: &str) -> DevServer {
    DevServer::spawn(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures"),
        scenario,
    )
}

fn anonymous(server: &DevServer) -> ApiClient {
    ApiClient::new(server.instance_url.clone(), Uuid::nil())
}

fn kit(login: &str, key: &str, password: &str) -> RecoverAccountRequest {
    RecoverAccountRequest {
        login: login.to_owned(),
        recovery_key: key.to_owned(),
        password: password.to_owned(),
    }
}

fn reset(token: &str, password: &str) -> ResetPasswordRequest {
    ResetPasswordRequest {
        token: token.to_owned(),
        password: password.to_owned(),
    }
}

fn field(outcome: &FormOutcome<impl std::fmt::Debug>) -> (String, String) {
    let FormOutcome::Refused(fields) = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    (fields[0].path.clone(), fields[0].message.clone())
}

#[tokio::test]
async fn discovery_says_how_people_sign_in() {
    let server = spawn("forgot_password");
    let doc = anonymous(&server).discover().await.expect("discover");
    assert_eq!(doc.features["account_identity"], "username");
    assert_eq!(doc.features["emails_enabled"], false);
    let server = spawn("forgot_password_email");
    let doc = anonymous(&server).discover().await.expect("discover");
    assert_eq!(doc.features["account_identity"], "email");
    assert_eq!(doc.features["emails_enabled"], true);
}

#[tokio::test]
async fn the_recovery_key_sets_a_new_password_once_and_ends_the_sessions() {
    let server = spawn("forgot_password");
    let api = anonymous(&server);
    // The session the scenario starts with.
    let before = api
        .login(&fluxer_proto::LoginRequest {
            login: DEMO_LOGIN.to_owned(),
            password: "demo".to_owned(),
        })
        .await
        .expect("login");
    let LoginResponse::Ok(before) = before else {
        panic!("expected a session");
    };
    let outcome = api
        .recover_account(&kit(
            DEMO_LOGIN,
            &RECOVERY_KEY.to_lowercase().replace('-', " "),
            "a new password",
        ))
        .await
        .expect("recover");
    let FormOutcome::Answered(answer) = outcome else {
        panic!("expected an answer, got {outcome:?}");
    };
    let LoginResponse::Ok(session) = answer.login else {
        panic!("expected a session");
    };
    assert_ne!(answer.recovery_key, RECOVERY_KEY);
    assert_eq!(answer.recovery_key.len(), 39);
    // The new session works, the old one no longer.
    api.with_token(SecretString::from(session.token))
        .me()
        .await
        .expect("the new session");
    let old = api
        .with_token(SecretString::from(before.token))
        .me()
        .await
        .expect_err("the old session ended");
    assert!(matches!(old, ApiError::Unauthorized), "{old:?}");
    // The key is used: it no longer works.
    let again = api
        .recover_account(&kit(DEMO_LOGIN, RECOVERY_KEY, "another password"))
        .await
        .expect("an outcome");
    assert_eq!(
        field(&again),
        (
            "recovery_key".to_owned(),
            "Invalid username or recovery key.".to_owned()
        )
    );
}

#[tokio::test]
async fn an_unknown_user_is_answered_as_a_wrong_key() {
    let server = spawn("forgot_password");
    let api = anonymous(&server);
    let unknown = api
        .recover_account(&kit("nobody", RECOVERY_KEY, "a new password"))
        .await
        .expect("an outcome");
    let wrong = api
        .recover_account(&kit(
            DEMO_LOGIN,
            "AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA",
            "a new password",
        ))
        .await
        .expect("an outcome");
    assert_eq!(field(&unknown), field(&wrong));
}

#[tokio::test]
async fn a_weak_password_is_refused_on_its_field() {
    let server = spawn("forgot_password");
    let api = anonymous(&server);
    for password in ["short", COMMON_PASSWORD] {
        let outcome = api
            .recover_account(&kit(DEMO_LOGIN, RECOVERY_KEY, password))
            .await
            .expect("an outcome");
        assert_eq!(field(&outcome).0, "password");
    }
    // The key still works after those.
    let outcome = api
        .recover_account(&kit(DEMO_LOGIN, RECOVERY_KEY, "a new password"))
        .await
        .expect("an outcome");
    assert!(matches!(outcome, FormOutcome::Answered(_)));
}

#[tokio::test]
async fn a_two_factor_account_is_asked_for_its_code() {
    let server = spawn("forgot_password");
    let api = anonymous(&server);
    let outcome = api
        .recover_account(&kit(MFA_LOGIN, RECOVERY_KEY, "a new password"))
        .await
        .expect("recover");
    let FormOutcome::Answered(answer) = outcome else {
        panic!("expected an answer, got {outcome:?}");
    };
    let LoginResponse::Mfa { ticket, .. } = answer.login else {
        panic!("expected a challenge");
    };
    api.login_totp(&MfaTotpRequest {
        code: MFA_CODE.to_owned(),
        ticket,
    })
    .await
    .expect("the code completes it");
}

#[tokio::test]
async fn an_email_instance_has_no_recovery_kits() {
    let server = spawn("forgot_password_email");
    let error = anonymous(&server)
        .recover_account(&kit(DEMO_LOGIN, RECOVERY_KEY, "a new password"))
        .await
        .expect_err("refused");
    let ApiError::Http { code, .. } = error else {
        panic!("expected the server's error, got {error:?}");
    };
    assert_eq!(code.as_deref(), Some("USERNAME_SIGN_IN_ONLY"));
}

#[tokio::test]
async fn the_reset_link_works_once() {
    let server = spawn("forgot_password");
    let api = anonymous(&server);
    assert!(api.validate_reset_token(RESET_TOKEN).await.expect("check"));
    let outcome = api
        .reset_password(&reset(RESET_TOKEN, "a new password"))
        .await
        .expect("reset");
    let FormOutcome::Answered(LoginResponse::Ok(session)) = outcome else {
        panic!("expected a session, got {outcome:?}");
    };
    api.with_token(SecretString::from(session.token))
        .me()
        .await
        .expect("the new session");
    // Used: invalid now, and refused on `token`.
    assert!(!api.validate_reset_token(RESET_TOKEN).await.expect("check"));
    let again = api
        .reset_password(&reset(RESET_TOKEN, "a new password"))
        .await
        .expect("an outcome");
    assert_eq!(field(&again).0, "token");
}

#[tokio::test]
async fn a_reset_link_of_a_two_factor_account_asks_for_the_code() {
    let server = spawn("forgot_password");
    let api = anonymous(&server);
    let outcome = api
        .reset_password(&reset(RESET_TOKEN_MFA, "a new password"))
        .await
        .expect("reset");
    assert!(
        matches!(outcome, FormOutcome::Answered(LoginResponse::Mfa { .. })),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn an_expired_link_is_invalid() {
    let server = spawn("forgot_password_expired");
    let api = anonymous(&server);
    assert!(!api.validate_reset_token(RESET_TOKEN).await.expect("check"));
    let outcome = api
        .reset_password(&reset(RESET_TOKEN, "a new password"))
        .await
        .expect("an outcome");
    assert_eq!(field(&outcome).0, "token");
}

#[tokio::test]
async fn the_basic_scenario_has_no_valid_reset_link() {
    let server = spawn("basic");
    assert!(
        !anonymous(&server)
            .validate_reset_token(RESET_TOKEN)
            .await
            .expect("check")
    );
}

fn mfa_ticket(answer: FormOutcome<fluxer_proto::RecoverAccountResponse>) -> String {
    let FormOutcome::Answered(answer) = answer else {
        panic!("expected an answer");
    };
    let LoginResponse::Mfa { ticket, .. } = answer.login else {
        panic!("expected a challenge");
    };
    ticket
}

#[tokio::test]
async fn a_two_factor_recovery_takes_effect_only_with_the_code() {
    let server = spawn("forgot_password");
    let api = anonymous(&server);
    let ticket = mfa_ticket(
        api.recover_account(&kit(MFA_LOGIN, RECOVERY_KEY, "a new password"))
            .await
            .expect("recover"),
    );
    // A wrong code keeps the ticket.
    let error = api
        .login_totp(&MfaTotpRequest {
            code: "999999".to_owned(),
            ticket: ticket.clone(),
        })
        .await
        .expect_err("a wrong code");
    let ApiError::Http { code, .. } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(code.as_deref(), Some("INVALID_CODE"));
    // Not applied yet: the old key still opens the kit (another recovery takes it).
    api.login_totp(&MfaTotpRequest {
        code: MFA_CODE.to_owned(),
        ticket,
    })
    .await
    .expect("the code applies it");
    let again = api
        .recover_account(&kit(DEMO_LOGIN, RECOVERY_KEY, "another password"))
        .await
        .expect("an outcome");
    assert_eq!(
        field(&again).0,
        "recovery_key",
        "applied: the old key is used"
    );
}

#[tokio::test]
async fn a_kit_changed_before_the_code_kills_the_ticket() {
    let server = spawn("forgot_password");
    let api = anonymous(&server);
    let ticket = mfa_ticket(
        api.recover_account(&kit(MFA_LOGIN, RECOVERY_KEY, "a new password"))
            .await
            .expect("recover"),
    );
    // The same key used meanwhile (it still worked: nothing was applied).
    let other = api
        .recover_account(&kit(DEMO_LOGIN, RECOVERY_KEY, "another password"))
        .await
        .expect("an outcome");
    assert!(matches!(other, FormOutcome::Answered(_)));
    let request = MfaTotpRequest {
        code: MFA_CODE.to_owned(),
        ticket,
    };
    let error = api.login_totp(&request).await.expect_err("the kit changed");
    assert!(
        matches!(&error, ApiError::Http { message, .. } if message == "Invalid username or recovery key."),
        "{error:?}"
    );
    let error = api
        .login_totp(&request)
        .await
        .expect_err("the ticket is gone");
    assert!(
        matches!(&error, ApiError::Http { message, .. } if message.starts_with("Session timed out")),
        "{error:?}"
    );
}

/// `POST /auth/forgot` (#1461): a 204 on an email instance, a refused address on `email`, the
/// sixth request for one address rate limited, and no such request on a username instance.
#[tokio::test]
async fn the_reset_email_is_asked_for_on_an_email_instance() {
    let request = |email: &str| fluxer_proto::ForgotPasswordRequest {
        email: email.to_owned(),
    };
    let server = spawn("forgot_password_email");
    let client = anonymous(&server);
    for _ in 0..5 {
        let sent = client
            .forgot_password(&request("someone@example.com"))
            .await
            .expect("sent");
        assert!(matches!(sent, FormOutcome::Answered(())), "{sent:?}");
    }
    let limited = client
        .forgot_password(&request("Someone@Example.com"))
        .await
        .expect_err("a sixth for the address");
    assert!(
        matches!(limited, ApiError::RateLimited { .. }),
        "{limited:?}"
    );
    let refused = client
        .forgot_password(&request("someone@nomail.invalid"))
        .await
        .expect("answered");
    assert_eq!(field(&refused).0, "email");
    let refused = client
        .forgot_password(&request("not an address"))
        .await
        .expect("answered");
    assert_eq!(field(&refused).0, "email");
    let server = spawn("forgot_password");
    let error = anonymous(&server)
        .forgot_password(&request("someone@example.com"))
        .await
        .expect_err("a username instance");
    assert!(!matches!(error, ApiError::RateLimited { .. }), "{error:?}");
}
