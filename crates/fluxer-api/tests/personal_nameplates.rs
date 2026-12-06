//! Personal name banner calls against `wiremock` (personal name banners client plan, Task 2):
//! method, path and body of each route as the fork's `feat-personal-nameplates` gives them
//! (`fluxer_docs/.../http-api/member-cosmetics.mdx`, "Personal name banners"), answered with the
//! shared fixtures of `fixtures/cosmetics/personal`.
//!
//! The replace and delete routes name the caller's **slot**, never a banner id (lesson b of the
//! game icons build). Every server here is a local `MockServer`; nothing is sent to a real
//! instance.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{MyGuildCosmetics, PersonalNameplates, PersonalUpload};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const MY_NAMEPLATES: &str = include_str!("../../../fixtures/cosmetics/personal/my_nameplates.json");
const MY_GUILD_COSMETICS: &str =
    include_str!("../../../fixtures/cosmetics/personal/my_guild_cosmetics.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const GUILD: Snowflake = Snowflake(1_440_000_000_000_000_001);
const PERSONAL: &str = "1445000000000000001";
const LIST_PATH: &str = "/api/v1/users/@me/nameplates";
const MY_GUILD_PATH: &str = "/api/v1/guilds/1440000000000000001/members/@me/cosmetics";
const IMAGE: &str = "data:image/png;base64,iVBORw0KGgo=";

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

fn first_banner() -> String {
    let list: serde_json::Value = serde_json::from_str(MY_NAMEPLATES).expect("fixture");
    list["nameplates"][0].to_string()
}

fn upload() -> PersonalUpload {
    PersonalUpload {
        image: IMAGE.to_owned(),
    }
}

/// A client whose observer counts the exchanges it is shown.
fn observed(server: &MockServer) -> (ApiClient, Arc<Mutex<usize>>) {
    let count = Arc::new(Mutex::new(0_usize));
    let seen = Arc::clone(&count);
    let api = client(server).with_observer(Arc::new(move |_| {
        *seen.lock().expect("observer lock") += 1;
    }));
    (api, count)
}

#[tokio::test]
async fn each_call_uses_its_route_and_method() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LIST_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, MY_NAMEPLATES))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(LIST_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"image": IMAGE})))
        .respond_with(json_body(200, &first_banner()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/users/@me/nameplates/0"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"image": IMAGE})))
        .respond_with(json_body(200, &first_banner()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/users/@me/nameplates/0"))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(MY_GUILD_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, MY_GUILD_COSMETICS))
        .expect(1)
        .mount(&server)
        .await;

    // None of these exchanges reaches the observer: they pair the account with its banners.
    let (api, seen) = observed(&server);
    let list = api.personal_nameplates().await.expect("list");
    let expected: PersonalNameplates = serde_json::from_str(MY_NAMEPLATES).expect("fixture");
    assert_eq!(list, expected);

    let created = api
        .upload_personal_nameplate(&upload())
        .await
        .expect("uploaded");
    assert_eq!(created, expected.nameplates[0]);
    let replaced = api
        .replace_personal_nameplate(0, &upload())
        .await
        .expect("replaced");
    assert_eq!(replaced, expected.nameplates[0]);
    api.delete_personal_nameplate(0).await.expect("deleted");

    let mine = api.my_guild_cosmetics(GUILD).await.expect("mine");
    let expected: MyGuildCosmetics = serde_json::from_str(MY_GUILD_COSMETICS).expect("fixture");
    assert_eq!(mine, expected);
    assert_eq!(*seen.lock().expect("observer lock"), 0);
}

/// Lesson (b): the paths that change a banner hold the caller's slot, never the banner id.
#[tokio::test]
async fn replace_and_delete_paths_hold_the_slot_not_an_id() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(json_body(200, &first_banner()))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let api = client(&server);
    for slot in [0_u8, 1, 9] {
        api.replace_personal_nameplate(slot, &upload())
            .await
            .expect("replaced");
        api.delete_personal_nameplate(slot).await.expect("deleted");
    }
    let requests: Vec<Request> = server.received_requests().await.expect("recorded");
    let paths: Vec<(String, String)> = requests
        .iter()
        .map(|request| (request.method.to_string(), request.url.path().to_owned()))
        .collect();
    assert_eq!(
        paths,
        [
            ("PUT", "/api/v1/users/@me/nameplates/0"),
            ("DELETE", "/api/v1/users/@me/nameplates/0"),
            ("PUT", "/api/v1/users/@me/nameplates/1"),
            ("DELETE", "/api/v1/users/@me/nameplates/1"),
            ("PUT", "/api/v1/users/@me/nameplates/9"),
            ("DELETE", "/api/v1/users/@me/nameplates/9"),
        ]
        .map(|(method, path)| (method.to_owned(), path.to_owned()))
    );
    for request in &requests {
        assert!(!request.url.as_str().contains(PERSONAL), "{}", request.url);
        assert!(request.url.query().is_none(), "{}", request.url);
    }
}

#[tokio::test]
async fn max_personal_maps_to_its_code() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LIST_PATH))
        .respond_with(json_body(
            400,
            r#"{"code":"MAX_PERSONAL_NAMEPLATES","message":"You have reached the maximum number of personal name banners"}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .upload_personal_nameplate(&upload())
        .await
        .expect_err("full");
    assert!(
        matches!(&error, ApiError::Http { status: 400, .. }),
        "{error:?}"
    );
    assert_eq!(error.code(), Some("MAX_PERSONAL_NAMEPLATES"));
}

/// A slot still being deleted answers 503 `SERVICE_UNAVAILABLE` with `Retry-After`: the error
/// keeps the wait, as a 429 keeps its own, and the write is not sent again.
#[tokio::test]
async fn busy_503_keeps_retry_after() {
    let server = MockServer::start().await;
    let busy = ResponseTemplate::new(503)
        .insert_header("retry-after", "5")
        .set_body_raw(
            r#"{"code":"SERVICE_UNAVAILABLE","message":"Try again in a moment"}"#,
            "application/json",
        );
    Mock::given(method("POST"))
        .and(path(LIST_PATH))
        .respond_with(busy.clone())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/users/@me/nameplates/0"))
        .respond_with(busy)
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let upload_error = api
        .upload_personal_nameplate(&upload())
        .await
        .expect_err("busy");
    let replace_error = api
        .replace_personal_nameplate(0, &upload())
        .await
        .expect_err("busy");
    for error in [upload_error, replace_error] {
        assert!(
            matches!(
                &error,
                ApiError::Unavailable { retry_after, code: Some(code), message }
                    if *retry_after == Duration::from_secs(5)
                        && code == "SERVICE_UNAVAILABLE"
                        && message == "Try again in a moment"
            ),
            "{error:?}"
        );
        assert_eq!(error.code(), Some("SERVICE_UNAVAILABLE"));
        assert_eq!(error.retry_after(), Some(Duration::from_secs(5)));
    }
}

/// A 503 that names no wait stays the plain HTTP error every other 503 is today; a 429 keeps
/// its own shape.
#[tokio::test]
async fn a_503_without_retry_after_is_unchanged() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LIST_PATH))
        .respond_with(json_body(
            503,
            r#"{"code":"SERVICE_UNAVAILABLE","message":"busy"}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;
    for bad in ["soon", "-3", ""] {
        Mock::given(method("PUT"))
            .and(path(format!("/api/v1/users/@me/nameplates/{}", bad.len())))
            .respond_with(
                ResponseTemplate::new(503)
                    .insert_header("retry-after", bad)
                    .set_body_raw(r#"{"code":"SERVICE_UNAVAILABLE"}"#, "application/json"),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("DELETE"))
        .and(path("/api/v1/users/@me/nameplates/0"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "7")
                .set_body_raw(r#"{"code":"RATE_LIMITED"}"#, "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let error = api
        .upload_personal_nameplate(&upload())
        .await
        .expect_err("busy");
    assert!(
        matches!(&error, ApiError::Http { status: 503, code: Some(code), .. } if code == "SERVICE_UNAVAILABLE"),
        "{error:?}"
    );
    assert_eq!(error.retry_after(), None);
    for bad in ["soon", "-3", ""] {
        let slot = u8::try_from(bad.len()).expect("small");
        let error = api
            .replace_personal_nameplate(slot, &upload())
            .await
            .expect_err("busy");
        assert!(
            matches!(&error, ApiError::Http { status: 503, .. }),
            "{bad:?}: {error:?}"
        );
    }
    let error = api.delete_personal_nameplate(0).await.expect_err("limited");
    assert!(
        matches!(error, ApiError::RateLimited { retry_after } if retry_after == Duration::from_secs(7)),
        "{error:?}"
    );
}

#[tokio::test]
async fn garbage_answers_are_errors_not_panics() {
    let server = MockServer::start().await;
    for (verb, route) in [
        ("GET", LIST_PATH),
        ("POST", LIST_PATH),
        ("PUT", "/api/v1/users/@me/nameplates/0"),
        ("GET", MY_GUILD_PATH),
    ] {
        Mock::given(method(verb))
            .and(path(route))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw("<html>not json</html>", "text/html"),
            )
            .mount(&server)
            .await;
    }
    let api = client(&server);
    assert!(matches!(
        api.personal_nameplates().await,
        Err(ApiError::Decode(_))
    ));
    assert!(matches!(
        api.upload_personal_nameplate(&upload()).await,
        Err(ApiError::Decode(_))
    ));
    assert!(matches!(
        api.replace_personal_nameplate(0, &upload()).await,
        Err(ApiError::Decode(_))
    ));
    assert!(matches!(
        api.my_guild_cosmetics(GUILD).await,
        Err(ApiError::Decode(_))
    ));

    // JSON of the wrong shape: a banner with a bad hash is an error for the single answers,
    // and a dropped entry for the list.
    let server = MockServer::start().await;
    let bad = json!({"id": PERSONAL, "asset": "../x", "animated": true, "slot": 0}).to_string();
    Mock::given(method("POST"))
        .and(path(LIST_PATH))
        .respond_with(json_body(200, &bad))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(LIST_PATH))
        .respond_with(json_body(
            200,
            &json!({"nameplates": [serde_json::from_str::<serde_json::Value>(&bad).unwrap()], "limits": "x"})
                .to_string(),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(MY_GUILD_PATH))
        .respond_with(json_body(200, r#""nope""#))
        .mount(&server)
        .await;
    let api = client(&server);
    let error = api
        .upload_personal_nameplate(&upload())
        .await
        .expect_err("bad hash");
    assert!(matches!(error, ApiError::Decode(_)), "{error:?}");
    // The decode error names no hash or id.
    let text = error.to_string();
    assert!(!text.contains(PERSONAL) && !text.contains("../x"), "{text}");
    let list = api.personal_nameplates().await.expect("lenient list");
    assert!(list.nameplates.is_empty());
    assert!(matches!(
        api.my_guild_cosmetics(GUILD).await,
        Err(ApiError::Decode(_))
    ));
}

/// The two personal reads are not sent again on a 429 (review nit): a re-send after the
/// wait would leave outside the core's capability gate, which may have closed meanwhile (a
/// `READY` without the feature). The store asks again on its own schedule.
#[tokio::test]
async fn personal_reads_are_not_sent_again_after_a_429() {
    let server = MockServer::start().await;
    for route in [LIST_PATH, MY_GUILD_PATH] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(
                ResponseTemplate::new(429)
                    .insert_header("retry-after", "1")
                    .set_body_raw(r#"{"code":"RATE_LIMITED"}"#, "application/json"),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    let api = client(&server);
    let list = api.personal_nameplates().await.expect_err("limited");
    assert!(matches!(list, ApiError::RateLimited { .. }), "{list:?}");
    let mine = api.my_guild_cosmetics(GUILD).await.expect_err("limited");
    assert!(matches!(mine, ApiError::RateLimited { .. }), "{mine:?}");
    server.verify().await;
}

/// #1546: the uploads with progress send the same JSON body and report its bytes, ending at
/// `(total, total)`; never decreasing; a large body moves in several steps.
#[tokio::test]
async fn uploads_report_their_progress() {
    let server = MockServer::start().await;
    let big = PersonalUpload {
        image: format!("data:image/png;base64,{}", "A".repeat(300 * 1024)),
    };
    for (verb, route) in [
        ("POST", LIST_PATH.to_owned()),
        ("PUT", format!("{LIST_PATH}/0")),
    ] {
        Mock::given(method(verb))
            .and(path(route))
            .and(header("authorization", TOKEN))
            .and(body_json(json!({ "image": big.image })))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(first_banner(), "application/json"),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    let api = client(&server);
    let total = serde_json::to_vec(&big).expect("json").len() as u64;
    for replace in [false, true] {
        let seen: Arc<Mutex<Vec<(u64, u64)>>> = Arc::default();
        let log = Arc::clone(&seen);
        let progress: fluxer_api::Progress = Arc::new(move |sent, of| {
            log.lock().expect("lock").push((sent, of));
        });
        if replace {
            api.replace_personal_nameplate_with_progress(0, &big, progress)
                .await
                .expect("replaced");
        } else {
            api.upload_personal_nameplate_with_progress(&big, progress)
                .await
                .expect("uploaded");
        }
        let seen = seen.lock().expect("lock").clone();
        assert!(seen.len() > 2, "several steps: {seen:?}");
        assert!(seen.iter().all(|(_, of)| *of == total));
        assert!(seen.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        assert_eq!(seen.last(), Some(&(total, total)));
    }
}
