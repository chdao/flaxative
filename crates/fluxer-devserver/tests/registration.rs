//! `POST /auth/register` of the devserver (#1349), through `fluxer-api`: the `registration`,
//! `registration_refused`, `registration_under_age` (#1352) and `registration_closed`
//! scenarios, and the discovery document each announces.

use std::path::PathBuf;

use fluxer_api::{ApiClient, ApiError, RegisterOutcome};
use fluxer_devserver::DevServer;
use fluxer_proto::{RegisterRequest, RegisterResponse, RegistrationMode};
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

fn form() -> RegisterRequest {
    RegisterRequest {
        email: Some("ada@example.com".to_owned()),
        global_name: Some("Ada".to_owned()),
        password: Some("correct horse battery staple".to_owned()),
        date_of_birth: Some("1990-12-10".to_owned()),
        consent: true,
        ..RegisterRequest::default()
    }
}

#[tokio::test]
async fn an_open_instance_signs_the_new_account_in() {
    let server = spawn("registration");
    let api = anonymous(&server);
    let policy = api.discover().await.expect("discover").registration();
    assert_eq!(policy.mode, RegistrationMode::Open);
    assert!(policy.collect_date_of_birth);

    let outcome = api.register(&form()).await.expect("register");
    let RegisterOutcome::Answered(RegisterResponse::Ok(session)) = outcome else {
        panic!("expected a session, got {outcome:?}");
    };
    // The session is a real one: the token opens the account.
    let me = api
        .with_token(SecretString::from(session.token))
        .me()
        .await
        .expect("me");
    assert_eq!(me.id, session.user_id);
}

#[tokio::test]
async fn the_basic_scenario_registers_too() {
    let server = spawn("basic");
    let api = anonymous(&server);
    assert!(
        !api.discover()
            .await
            .expect("discover")
            .registration()
            .collect_date_of_birth
    );
    assert!(matches!(
        api.register(&form()).await.expect("register"),
        RegisterOutcome::Answered(RegisterResponse::Ok(_))
    ));
}

#[tokio::test]
async fn a_refused_form_names_its_fields() {
    let server = spawn("registration_refused");
    let outcome = anonymous(&server)
        .register(&form())
        .await
        .expect("an answer");
    let RegisterOutcome::Refused(fields) = outcome else {
        panic!("expected field errors, got {outcome:?}");
    };
    let paths: Vec<&str> = fields.iter().map(|field| field.path.as_str()).collect();
    assert_eq!(paths, ["email", "password"]);
}

/// `registration_under_age` (#1352): the date of birth refused as under the minimum age,
/// with the code the client blocks registration on.
#[tokio::test]
async fn an_under_age_date_of_birth_is_refused_with_its_code() {
    let server = spawn("registration_under_age");
    let api = anonymous(&server);
    assert!(
        api.discover()
            .await
            .expect("discover")
            .registration()
            .collect_date_of_birth
    );
    let RegisterOutcome::Refused(fields) = api.register(&form()).await.expect("an answer") else {
        panic!("expected field errors");
    };
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].path, "date_of_birth");
    assert_eq!(
        fields[0].code.as_deref(),
        Some(fluxer_proto::errors::validation::MUST_BE_MINIMUM_AGE)
    );
}

#[tokio::test]
async fn a_closed_instance_says_so_and_refuses() {
    let server = spawn("registration_closed");
    let api = anonymous(&server);
    let policy = api.discover().await.expect("discover").registration();
    assert_eq!(policy.mode, RegistrationMode::Closed);
    assert!(policy.admin_registration_urls_enabled);
    match api.register(&form()).await {
        Err(ApiError::Http { status, code, .. }) => {
            assert_eq!(status, 403);
            assert_eq!(code.as_deref(), Some("REGISTRATION_CLOSED"));
        }
        other => panic!("expected 403 REGISTRATION_CLOSED, got {other:?}"),
    }
}

/// #1550: an admin's registration link's code lets the form through on a closed instance; any
/// other code is refused as an invalid link.
#[tokio::test]
async fn a_closed_instance_takes_an_admin_registration_link() {
    let server = spawn("registration_closed");
    let api = anonymous(&server);
    let linked = RegisterRequest {
        registration_url_code: Some("devserver-admin-link".to_owned()),
        ..form()
    };
    let outcome = api.register(&linked).await.expect("register");
    assert!(
        matches!(outcome, RegisterOutcome::Answered(RegisterResponse::Ok(_))),
        "{outcome:?}"
    );
    let unknown = RegisterRequest {
        registration_url_code: Some("not-a-link".to_owned()),
        ..form()
    };
    match api.register(&unknown).await {
        Err(ApiError::Http { status, code, .. }) => {
            assert_eq!(status, 400);
            assert_eq!(code.as_deref(), Some("REGISTRATION_URL_INVALID"));
        }
        other => panic!("expected 400 REGISTRATION_URL_INVALID, got {other:?}"),
    }
}

#[tokio::test]
async fn a_body_that_is_not_a_form_is_a_validation_error() {
    let server = spawn("registration");
    let response = reqwest::Client::new()
        .post(
            server
                .instance_url
                .join("api/v1/auth/register")
                .expect("URL"),
        )
        .header("content-type", "application/json")
        .body("[1, 2]")
        .send()
        .await
        .expect("an answer");
    assert_eq!(response.status(), 400);
}

#[tokio::test]
async fn an_approval_instance_keeps_the_account_waiting() {
    let server = spawn("registration_approval");
    let api = anonymous(&server);
    assert_eq!(
        api.discover().await.expect("discover").registration().mode,
        RegistrationMode::Approval
    );
    assert!(matches!(
        api.register(&form()).await.expect("register"),
        RegisterOutcome::Answered(RegisterResponse::PendingApproval { .. })
    ));
}

/// The username helpers (#1351): a suggestion from the display name, and on a username
/// instance whether a name is free (the demo user's is not, whatever its case); an instance
/// with tags does not answer the availability.
#[tokio::test]
async fn the_username_helpers_answer() {
    let server = spawn("registration_usernames");
    let client = anonymous(&server);
    assert_eq!(
        client
            .username_suggestions("Charlie D.")
            .await
            .expect("suggestions"),
        ["charlie_d"]
    );
    assert!(
        client
            .username_suggestions("¡¿!")
            .await
            .expect("none")
            .is_empty()
    );
    assert!(
        client
            .username_availability("someone_new")
            .await
            .expect("free")
    );
    assert!(
        !client
            .username_availability("CHARLIE")
            .await
            .expect("taken")
    );
    let server = spawn("registration");
    assert!(
        anonymous(&server)
            .username_availability("someone_new")
            .await
            .is_err()
    );
}
