//! The unread counts runtime arm (unread counts plan, Task 13) against an in-process
//! `DevServer` playing `fixtures/scenarios/unread_counts*.toml`: `ApiRequest::UnreadCounts`
//! reaches `POST /read-states/unread-counts` and its answer comes back as
//! `ApiResult::UnreadCounts`; a 503, a 404 and a 429 come back as the errors the planner reads.
//! The request is handed to `dailyuse_rt::perform` here, which is where the runtime sends it
//! (`runtime::perform`); the store's planner, which emits it, is Task 12's. Nothing here leaves
//! the loopback interface.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use flaxative::upload_rt::FileReader;
use flaxative_core::{ApiRequest, ApiResult};
use fluxer_api::{ApiClient, ApiError};
use fluxer_devserver::DevServer;
use fluxer_proto::models::{UnreadCountEntry, UnreadCountsRequest, UnreadCountsResponse};
use fluxer_proto::{LoginRequest, LoginResponse, Snowflake};

/// Channels of `fixtures/unread_counts/*.json`.
const THREE_NEW: Snowflake = Snowflake(1_554_245_923_565_994_501);
const FORTY_TWO: Snowflake = Snowflake(1_554_245_923_565_994_502);
const PINGS: Snowflake = Snowflake(1_554_245_923_565_994_504);
const NEVER_OPENED: Snowflake = Snowflake(1_554_245_923_565_994_506);
/// "Back Room" #staff-only, which the user may not view (`refuse`).
const STAFF_ONLY: Snowflake = Snowflake(1_554_245_923_565_994_508);
/// Their newest messages.
const THREE_NEW_NEWEST: Snowflake = Snowflake(1_554_451_005_440_000_000);
const NEVER_OPENED_NEWEST: Snowflake = Snowflake(1_554_660_720_640_000_000);
const ROUTE: &str = "/api/v1/read-states/unread-counts";

/// The id of a message `age` places before `newest` (30 s apart, as the scenario generates).
fn older(newest: Snowflake, age: u64) -> Snowflake {
    let ms = newest.0 >> 22;
    Snowflake((ms - age * 30_000) << 22)
}

/// What the client and the API log, at every level, from every thread. The devserver's own
/// lines are left out: they are not the client's.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("warn,flaxative=trace,flaxative_core=trace,fluxer_api=trace")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The devserver playing `scenario` and an API client signed in as the demo user.
async fn signed_in(scenario: &str) -> (DevServer, ApiClient) {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let server = DevServer::spawn(&fixtures, scenario);
    let api = ApiClient::new(server.instance_url.clone(), uuid::Uuid::nil());
    let LoginResponse::Ok(session) = api
        .login(&LoginRequest {
            login: fluxer_devserver::DEMO_LOGIN.to_owned(),
            password: fluxer_devserver::DEMO_PASSWORD.to_owned(),
        })
        .await
        .expect("the demo login")
    else {
        panic!("the demo login asked for MFA");
    };
    let client = api.with_token(secrecy::SecretString::from(session.token));
    server.request_log().clear();
    (server, client)
}

async fn ask(client: &ApiClient, channels: &[Snowflake]) -> Result<ApiResult, ApiError> {
    let request = ApiRequest::UnreadCounts(UnreadCountsRequest {
        channel_ids: channels.to_vec(),
    });
    flaxative::dailyuse_rt::perform(client, &FileReader::default(), request).await
}

/// The paths of the POSTs the server saw.
fn posts(server: &DevServer) -> Vec<String> {
    server
        .request_log()
        .entries()
        .into_iter()
        .filter(|request| request.method == "POST")
        .map(|request| request.path)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_request_reaches_the_devserver_and_the_answer_comes_back() {
    let (server, client) = signed_in("unread_counts").await;
    let answer = ask(&client, &[THREE_NEW, STAFF_ONLY, NEVER_OPENED])
        .await
        .expect("the route answers");
    // In request order; #staff-only, which the user may not view, is left out.
    let ApiResult::UnreadCounts(UnreadCountsResponse { unread_counts }) = answer else {
        panic!("not the counts: {answer:?}");
    };
    assert_eq!(
        unread_counts,
        [
            UnreadCountEntry {
                channel_id: THREE_NEW,
                last_message_id: Some(older(THREE_NEW_NEWEST, 3)),
                unread_count: 3,
                unread_through: Some(THREE_NEW_NEWEST),
            },
            UnreadCountEntry {
                channel_id: NEVER_OPENED,
                last_message_id: None,
                unread_count: 4,
                unread_through: Some(NEVER_OPENED_NEWEST),
            },
        ]
    );
    // One request, sent once.
    assert_eq!(posts(&server), [ROUTE.to_owned()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_503_comes_back_as_a_failure() {
    // The first two calls of `unread_counts_flaky` answer 503: each is sent once and reported;
    // the retries are the planner's, not the runtime's.
    let (server, client) = signed_in("unread_counts_flaky").await;
    for _ in 0..2 {
        match ask(&client, &[THREE_NEW]).await {
            Err(ApiError::Http { status: 503, .. } | ApiError::Unavailable { .. }) => {}
            other => panic!("not a 503: {other:?}"),
        }
    }
    assert_eq!(posts(&server), [ROUTE.to_owned(), ROUTE.to_owned()]);
    let answer = ask(&client, &[THREE_NEW])
        .await
        .expect("the third call counts");
    assert!(
        matches!(&answer, ApiResult::UnreadCounts(response) if response.unread_counts.len() == 1),
        "{answer:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_404_comes_back_as_missing() {
    // A server without the route (an upstream one, or the fork before Task 4 deployed).
    let (server, client) = signed_in("unread_counts_upstream").await;
    let error = ask(&client, &[THREE_NEW])
        .await
        .expect_err("no route on an upstream server");
    assert!(error.is_missing_endpoint(), "{error:?}");
    assert!(
        matches!(error, ApiError::Http { status: 404, .. }),
        "{error:?}"
    );
    // No fallback: one request.
    assert_eq!(posts(&server), [ROUTE.to_owned()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_429_comes_back_with_its_wait() {
    // The route allows 10 calls per 10 s; the eleventh is a 429 the planner sits out.
    let (_server, client) = signed_in("unread_counts").await;
    for _ in 0..10 {
        ask(&client, &[THREE_NEW]).await.expect("within the limit");
    }
    match ask(&client, &[THREE_NEW]).await {
        Err(ApiError::RateLimited { retry_after }) => assert!(!retry_after.is_zero()),
        other => panic!("not a 429: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_log_names_no_channel_name_or_message() {
    let logs = logs();
    let (_server, client) = signed_in("unread_counts").await;
    ask(
        &client,
        &[THREE_NEW, FORTY_TWO, PINGS, STAFF_ONLY, NEVER_OPENED],
    )
    .await
    .expect("the route answers");
    let (_server, flaky) = signed_in("unread_counts_flaky").await;
    ask(&flaky, &[PINGS]).await.expect_err("a 503");
    let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
    assert!(
        text.contains("unread counts"),
        "the arm logs what it did:\n{text}"
    );
    for secret in [
        // Channel and community names.
        "three-new",
        "forty-two",
        "Pings",
        "staff-only",
        "never-opened",
        "Three New",
        "Back Room",
        // Messages of #pings.
        "Morning all",
        "got a sec",
        "review this one",
    ] {
        assert!(!text.contains(secret), "the log names {secret:?}:\n{text}");
    }
}
