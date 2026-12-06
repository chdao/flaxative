//! Browser sign-in of the devserver (#1534): the app's side through `fluxer-api`, the
//! browser's side as the web app calls it (`POST /auth/handoff/complete` with the browser's
//! session token), and the `passkey` login.

use std::path::PathBuf;

use fluxer_api::{ApiClient, ApiError};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, PASSKEY_LOGIN};
use fluxer_proto::{HandoffStatusRequest, LoginRequest, LoginResponse};
use serde_json::{Value, json};
use uuid::Uuid;

fn spawn() -> DevServer {
    DevServer::spawn(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures"),
        "basic",
    )
}

fn anonymous(server: &DevServer) -> ApiClient {
    ApiClient::new(server.instance_url.clone(), Uuid::nil())
}

fn secret(poll_secret: &str) -> HandoffStatusRequest {
    HandoffStatusRequest {
        poll_secret: poll_secret.to_owned(),
        grant: None,
    }
}

/// The browser, signed in as the demo user: its token and user id.
async fn browser_session(server: &DevServer) -> (String, String) {
    let answer = anonymous(server)
        .login(&LoginRequest {
            login: DEMO_LOGIN.to_owned(),
            password: DEMO_PASSWORD.to_owned(),
        })
        .await
        .expect("login");
    let LoginResponse::Ok(token) = answer else {
        panic!("the demo login has no second factor");
    };
    (token.token, token.user_id.to_string())
}

/// The web app's `POST /auth/handoff/complete`.
async fn approve(server: &DevServer, token: &str, body: Value) -> u16 {
    reqwest::Client::new()
        .post(
            server
                .instance_url
                .join("api/v1/auth/handoff/complete")
                .expect("url"),
        )
        .header("Authorization", token)
        .json(&body)
        .send()
        .await
        .expect("complete")
        .status()
        .as_u16()
}

#[tokio::test]
async fn the_app_collects_the_session_the_browser_approved_once() {
    let server = spawn();
    let app = anonymous(&server);
    let started = app.initiate_handoff().await.expect("initiate");
    assert_eq!(started.return_method.as_deref(), Some("code"));
    let code = fluxer_proto::models::parse_handoff_code(&started.code).expect("a code");
    let poll_secret = started.poll_secret.expect("a poll secret");
    let pending = app
        .handoff_status(&code, &secret(&poll_secret))
        .await
        .expect("status");
    assert_eq!(pending.status, "pending");

    let (token, user_id) = browser_session(&server).await;
    assert_eq!(
        approve(
            &server,
            &token,
            json!({"code": started.code, "user_id": user_id, "return_method": "code"})
        )
        .await,
        204
    );
    // A wrong secret learns nothing, as on the server.
    let stranger = app
        .handoff_status(&code, &secret("not-the-secret"))
        .await
        .expect("status");
    assert_eq!(stranger.status, "pending");
    assert_eq!(stranger.token, None);
    let done = app
        .handoff_status(&code, &secret(&poll_secret))
        .await
        .expect("status");
    assert_eq!(done.status, "completed");
    // A session of the app's own, not the browser's (#1547).
    let app_token = done.token.clone().expect("a token");
    assert_ne!(app_token, token);
    assert_eq!(done.user.expect("a user").id.to_string(), user_id);
    // Handed out once.
    let again = app
        .handoff_status(&code, &secret(&poll_secret))
        .await
        .expect("status");
    assert_eq!(again.status, "expired");
    assert_eq!(again.token, None);
}

#[tokio::test]
async fn deny_and_cancel_end_the_hand_off() {
    let server = spawn();
    let app = anonymous(&server);
    let started = app.initiate_handoff().await.expect("initiate");
    let poll_secret = started.poll_secret.clone().expect("secret");
    let status = reqwest::Client::new()
        .post(
            server
                .instance_url
                .join(&format!("api/v1/auth/handoff/{}/deny", started.code))
                .expect("url"),
        )
        .send()
        .await
        .expect("deny")
        .status();
    assert_eq!(status.as_u16(), 204);
    let denied = app
        .handoff_status(&started.code, &secret(&poll_secret))
        .await
        .expect("status");
    assert_eq!(denied.status, "denied");

    let started = app.initiate_handoff().await.expect("initiate");
    let poll_secret = started.poll_secret.clone().expect("secret");
    assert!(matches!(
        app.cancel_handoff(&started.code, "wrong").await,
        Err(ApiError::Http { status: 400, .. })
    ));
    app.cancel_handoff(&started.code, &poll_secret)
        .await
        .expect("cancel");
    // A withdrawn code cannot be approved.
    let (token, user_id) = browser_session(&server).await;
    assert_eq!(
        approve(
            &server,
            &token,
            json!({"code": started.code, "user_id": user_id, "return_method": "code"})
        )
        .await,
        400
    );
}

#[tokio::test]
async fn approving_needs_the_browsers_session_and_its_own_user() {
    let server = spawn();
    let app = anonymous(&server);
    let started = app.initiate_handoff().await.expect("initiate");
    let (token, user_id) = browser_session(&server).await;
    let body = json!({"code": started.code, "user_id": user_id, "return_method": "code"});
    assert_eq!(approve(&server, "not-a-token", body.clone()).await, 401);
    let mut other = body.clone();
    other["user_id"] = "1".into();
    assert_eq!(approve(&server, &token, other).await, 401);
    let mut deep_link = body.clone();
    deep_link["return_method"] = "deep_link".into();
    assert_eq!(approve(&server, &token, deep_link).await, 400);
    assert_eq!(approve(&server, &token, body.clone()).await, 204);
    // Approved once.
    assert_eq!(approve(&server, &token, body).await, 400);
}

#[tokio::test]
async fn the_passkey_login_asks_for_a_passkey_only() {
    let server = spawn();
    let answer = anonymous(&server)
        .login(&LoginRequest {
            login: PASSKEY_LOGIN.to_owned(),
            password: DEMO_PASSWORD.to_owned(),
        })
        .await
        .expect("login");
    let LoginResponse::Mfa {
        allowed_methods,
        totp,
        webauthn,
        ..
    } = answer
    else {
        panic!("expected a second-factor challenge");
    };
    assert_eq!(allowed_methods, vec!["webauthn".to_owned()]);
    assert!(!totp && webauthn);
}
