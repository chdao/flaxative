//! "Import Discord template" on the devserver (#1533): its copy of the template address answers
//! each test code as documented, and `POST /guilds` with a `template` builds it, refuses what
//! the server refuses, and refuses the `flaxrefused` template. What the new community holds
//! is checked end to end in `apps/flaxative/tests/template_import_e2e.rs`. Nothing here leaves the
//! loopback interface.

use std::path::PathBuf;

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, REFUSED_NAME, hostile_template};
use fluxer_proto::{LoginRequest, LoginResponse};
use reqwest::StatusCode;
use reqwest::header::AUTHORIZATION;
use serde_json::{Value, json};
use uuid::Uuid;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

const STUDY_GROUP: &str = include_str!("../../../fixtures/templates/study_group.json");

async fn signed_in() -> (DevServer, String) {
    let server = DevServer::spawn(&fixtures(), "dailyuse");
    let api = ApiClient::new(server.instance_url.clone(), Uuid::nil());
    let LoginResponse::Ok(session) = api
        .login(&LoginRequest {
            login: DEMO_LOGIN.to_owned(),
            password: DEMO_PASSWORD.to_owned(),
        })
        .await
        .expect("login")
    else {
        panic!("the demo login asked for MFA");
    };
    (server, session.token)
}

async fn template(
    server: &DevServer,
    code: &str,
) -> (StatusCode, reqwest::header::HeaderMap, Vec<u8>) {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client");
    let response = client
        .get(format!("{}_templates/{code}", server.instance_url))
        .send()
        .await
        .expect("answer");
    let status = response.status();
    let headers = response.headers().clone();
    (
        status,
        headers,
        response.bytes().await.expect("body").to_vec(),
    )
}

#[tokio::test]
async fn the_template_address_answers_each_test_code() {
    let (server, _) = signed_in().await;
    let (status, _, body) = template(&server, "flaxdemo").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, STUDY_GROUP.as_bytes());
    let (status, _, body) = template(&server, "flaxpartial").await;
    assert_eq!(status, StatusCode::OK);
    let partial: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(
        partial["serialized_source_guild"]["name"],
        fluxer_devserver::PARTIAL_NAME
    );
    let (status, _, body) = template(&server, "flaxhostile").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.len() < 4 * 1024 * 1024, "the hostile one fits the cap");
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("json"),
        hostile_template()
    );
    let (status, _, body) = template(&server, "flaxdanger").await;
    assert_eq!(status, StatusCode::OK);
    let danger: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(danger, fluxer_devserver::dangerous_template());
    let everyone: u64 = danger["serialized_source_guild"]["roles"][0]["permissions"]
        .as_str()
        .and_then(|bits| bits.parse().ok())
        .expect("bits");
    assert_ne!(everyone & (1 << 3), 0, "@everyone is an administrator");
    let (status, _, body) = template(&server, "flaxhuge").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.len() > 4 * 1024 * 1024);
    let (status, headers, _) = template(&server, "flaxslow").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        headers.get("retry-after").map(|v| v.as_bytes()),
        Some(&b"30"[..])
    );
    let (status, _, body) = template(&server, "flaxbroken").await;
    assert_eq!(status, StatusCode::OK);
    assert!(serde_json::from_slice::<Value>(&body).is_err());
    let (status, headers, _) = template(&server, "flaxmoved").await;
    assert_eq!(status, StatusCode::FOUND);
    assert!(headers.contains_key("location"));
    let (status, _, _) = template(&server, "flaxdown").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, _, _) = template(&server, "nosuchtemplate").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

async fn create(server: &DevServer, token: &str, template: Value) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .post(format!("{}api/v1/guilds", server.instance_url))
        .header(AUTHORIZATION, token)
        .json(&json!({"name": "From a template", "template": template}))
        .send()
        .await
        .expect("answer");
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn post_guilds_builds_or_refuses_the_template() {
    let (server, token) = signed_in().await;
    let study: Value = serde_json::from_str(STUDY_GROUP).expect("fixture");
    let source = study["serialized_source_guild"].clone();

    let (status, guild) = create(&server, &token, source.clone()).await;
    assert_eq!(status, StatusCode::OK, "{guild}");
    assert_eq!(guild["name"], "From a template");
    assert!(guild["system_channel_id"].is_string());

    // What the server's schema refuses refuses the whole template.
    for broken in [
        {
            let mut t = source.clone();
            t["channels"][1]["name"] = json!("x".repeat(101));
            t
        },
        {
            let mut t = source.clone();
            t["channels"][2]["id"] = t["channels"][1]["id"].clone();
            t
        },
        {
            let mut t = source.clone();
            t["roles"][1]["permissions"] = json!("not bits");
            t
        },
        {
            let mut t = source.clone();
            t["channels"] = json!(
                (0..501)
                    .map(|id| json!({"id": id, "type": 0}))
                    .collect::<Vec<_>>()
            );
            t
        },
        {
            let mut t = source.clone();
            t["name"] = json!(REFUSED_NAME);
            t
        },
    ] {
        let (status, body) = create(&server, &token, broken).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "GUILD_TEMPLATE_INVALID");
    }
}
