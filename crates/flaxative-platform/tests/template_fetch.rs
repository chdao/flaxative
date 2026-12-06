//! The template lookup (#1533): through a fake HTTP layer, that one address and nothing else
//! is ever asked for, and how each answer reads; through the real client against a local
//! server, that it sends no account data, follows no redirect and stops at the size cap.
//! Nothing here leaves the loopback interface.

use std::sync::{Arc, Mutex};

use flaxative_platform::template::{
    HttpAnswer, HttpFailure, ReqwestTemplateHttp, TemplateEndpoint, TemplateHttp, fetch_template,
    generic_user_agent,
};
use fluxer_proto::models::{MAX_TEMPLATE_BYTES, TemplateCode, TemplateFetchError};
use futures_util::future::BoxFuture;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const STUDY_GROUP: &str = include_str!("../../../fixtures/templates/study_group.json");

/// Records every address asked for and answers with `answer`.
struct Fake {
    asked: Mutex<Vec<Url>>,
    answer: Result<HttpAnswer, HttpFailure>,
}

impl Fake {
    fn new(answer: Result<HttpAnswer, HttpFailure>) -> Arc<Self> {
        Arc::new(Self {
            asked: Mutex::new(Vec::new()),
            answer,
        })
    }

    fn asked(&self) -> Vec<String> {
        self.asked
            .lock()
            .expect("lock")
            .iter()
            .map(Url::to_string)
            .collect()
    }
}

impl TemplateHttp for Fake {
    fn get(
        &self,
        url: Url,
        max_bytes: usize,
    ) -> BoxFuture<'static, Result<HttpAnswer, HttpFailure>> {
        assert_eq!(max_bytes, MAX_TEMPLATE_BYTES);
        self.asked.lock().expect("lock").push(url);
        let answer = self.answer.clone();
        Box::pin(async move { answer })
    }
}

fn ok(status: u16, body: &str) -> Result<HttpAnswer, HttpFailure> {
    Ok(HttpAnswer {
        status,
        retry_after: None,
        body: body.as_bytes().to_vec(),
    })
}

fn code(text: &str) -> TemplateCode {
    TemplateCode::new(text).expect("a code")
}

#[tokio::test]
async fn only_the_template_address_is_ever_asked_for() {
    let fake = Fake::new(ok(200, STUDY_GROUP));
    let endpoint = TemplateEndpoint::discord();
    for name in ["flaxdemo", "AbC123", &"z".repeat(64)] {
        let document = fetch_template(fake.as_ref(), &endpoint, &code(name))
            .await
            .expect("a document");
        assert_eq!(document.name, "Study Group");
    }
    assert_eq!(
        fake.asked(),
        [
            "https://discord.com/api/v10/guilds/templates/flaxdemo".to_owned(),
            "https://discord.com/api/v10/guilds/templates/AbC123".to_owned(),
            format!(
                "https://discord.com/api/v10/guilds/templates/{}",
                "z".repeat(64)
            ),
        ]
    );
    for url in fake.asked() {
        let url = Url::parse(&url).expect("url");
        assert_eq!(url.host_str(), Some("discord.com"));
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.port(), None);
        assert_eq!(url.query(), None);
        assert_eq!(url.fragment(), None);
        assert!(url.username().is_empty() && url.password().is_none());
    }
}

#[tokio::test]
async fn the_devserver_endpoint_is_loopback_only() {
    for refused in [
        "https://discord.com/api/v10/guilds/templates/",
        "http://example.com/_templates/",
        "http://10.0.0.1/_templates/",
        "http://127.0.0.1:9/_templates",
        "http://127.0.0.1:9/_templates/?x=1",
        "http://user@127.0.0.1:9/_templates/",
        "https://127.0.0.1:9/_templates/",
    ] {
        assert_eq!(
            TemplateEndpoint::loopback(Url::parse(refused).expect("url")),
            None,
            "{refused}"
        );
    }
    let endpoint =
        TemplateEndpoint::loopback(Url::parse("http://127.0.0.1:4100/_templates/").expect("url"))
            .expect("loopback");
    assert_eq!(
        endpoint.url(&code("flaxdemo")).as_str(),
        "http://127.0.0.1:4100/_templates/flaxdemo"
    );
}

#[tokio::test]
async fn each_answer_reads_as_its_failure() {
    let endpoint = TemplateEndpoint::discord();
    let cases: Vec<(Result<HttpAnswer, HttpFailure>, TemplateFetchError)> = vec![
        (ok(404, "{}"), TemplateFetchError::NotFound),
        (
            Ok(HttpAnswer {
                status: 429,
                retry_after: Some(30),
                body: Vec::new(),
            }),
            TemplateFetchError::RateLimited {
                retry_after_secs: Some(30),
            },
        ),
        (
            ok(429, r#"{"message":"slow down","retry_after":2.2}"#),
            TemplateFetchError::RateLimited {
                retry_after_secs: Some(3),
            },
        ),
        (
            Ok(HttpAnswer {
                status: 429,
                retry_after: Some(1_000_000),
                body: Vec::new(),
            }),
            TemplateFetchError::RateLimited {
                retry_after_secs: Some(3600),
            },
        ),
        (
            ok(429, "nope"),
            TemplateFetchError::RateLimited {
                retry_after_secs: None,
            },
        ),
        (ok(302, ""), TemplateFetchError::Status(302)),
        (ok(401, "{}"), TemplateFetchError::Status(401)),
        (ok(503, ""), TemplateFetchError::Status(503)),
        (ok(200, "<html>"), TemplateFetchError::Unreadable),
        (ok(200, "{}"), TemplateFetchError::Unreadable),
        (Err(HttpFailure::Network), TemplateFetchError::Network),
        (Err(HttpFailure::TooLarge), TemplateFetchError::TooLarge),
        (
            Ok(HttpAnswer {
                status: 200,
                retry_after: None,
                body: vec![b' '; MAX_TEMPLATE_BYTES + 1],
            }),
            TemplateFetchError::TooLarge,
        ),
    ];
    for (answer, expected) in cases {
        let fake = Fake::new(answer);
        assert_eq!(
            fetch_template(fake.as_ref(), &endpoint, &code("flaxdemo")).await,
            Err(expected)
        );
        assert_eq!(fake.asked().len(), 1);
    }
}

#[tokio::test]
async fn the_real_client_sends_no_account_data_and_follows_no_redirect() {
    let server = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/_templates/flaxdemo"))
        .respond_with(ResponseTemplate::new(200).set_body_string(STUDY_GROUP))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/_templates/flaxmoved"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/stolen", elsewhere.uri()).as_str())
                .insert_header("Set-Cookie", "session=1; Path=/"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(STUDY_GROUP))
        .mount(&elsewhere)
        .await;
    let endpoint = TemplateEndpoint::loopback(
        Url::parse(&format!("{}/_templates/", server.uri())).expect("url"),
    )
    .expect("loopback");
    let http = ReqwestTemplateHttp::new();

    assert_eq!(
        fetch_template(&http, &endpoint, &code("flaxmoved")).await,
        Err(TemplateFetchError::Status(302))
    );
    let document = fetch_template(&http, &endpoint, &code("flaxdemo"))
        .await
        .expect("a document");
    assert_eq!(document.code, "flaxdemo");

    assert!(
        elsewhere
            .received_requests()
            .await
            .expect("recorded")
            .is_empty(),
        "the redirect was not followed"
    );
    let received = server.received_requests().await.expect("recorded");
    assert_eq!(received.len(), 2);
    for request in &received {
        let headers: Vec<String> = request
            .headers
            .keys()
            .map(|name| name.as_str().to_ascii_lowercase())
            .collect();
        // An allowlist: anything else (a token, a cookie, a referrer, a client name or any
        // header added later) fails the test.
        for header in &headers {
            assert!(
                [
                    "host",
                    "user-agent",
                    "accept",
                    "accept-encoding",
                    "connection"
                ]
                .contains(&header.as_str()),
                "unexpected header {header}"
            );
        }
        assert_eq!(
            request
                .headers
                .get("user-agent")
                .and_then(|v| v.to_str().ok()),
            Some(generic_user_agent())
        );
        assert!(!generic_user_agent().to_ascii_lowercase().contains("fluxer"));
        assert!(
            !generic_user_agent()
                .to_ascii_lowercase()
                .contains("flaxative")
        );
        assert_eq!(
            request.headers.get("accept").and_then(|v| v.to_str().ok()),
            Some("application/json")
        );
        assert_eq!(request.method.as_str(), "GET");
        assert!(request.body.is_empty());
    }
}

#[tokio::test]
async fn the_real_client_stops_at_the_cap() {
    // Announced too large: refused before reading.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/_templates/flaxhuge"))
        .respond_with(
            ResponseTemplate::new(200).set_body_bytes(vec![b'x'; MAX_TEMPLATE_BYTES + 10]),
        )
        .mount(&server)
        .await;
    let endpoint = TemplateEndpoint::loopback(
        Url::parse(&format!("{}/_templates/", server.uri())).expect("url"),
    )
    .expect("loopback");
    assert_eq!(
        fetch_template(&ReqwestTemplateHttp::new(), &endpoint, &code("flaxhuge")).await,
        Err(TemplateFetchError::TooLarge)
    );
}

/// A server that answers once with a chunked body of `size` bytes and no `Content-Length`,
/// so only the cap while reading can stop it.
async fn chunked_server(size: usize) -> Url {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        let mut request = [0_u8; 4096];
        let _ = socket.read(&mut request).await;
        let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                    Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        if socket.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        let chunk = vec![b' '; 1024];
        let mut sent = 0;
        while sent < size {
            let frame = format!("{:x}\r\n", chunk.len());
            if socket.write_all(frame.as_bytes()).await.is_err()
                || socket.write_all(&chunk).await.is_err()
                || socket.write_all(b"\r\n").await.is_err()
            {
                return;
            }
            sent += chunk.len();
        }
        let _ = socket.write_all(b"0\r\n\r\n").await;
    });
    Url::parse(&format!("http://{address}/_templates/flaxhuge")).expect("url")
}

#[tokio::test]
async fn the_real_client_stops_a_chunked_body_at_the_cap() {
    // No `Content-Length`: the bytes are counted as they come.
    let url = chunked_server(64 * 1024).await;
    assert_eq!(
        ReqwestTemplateHttp::new().get(url, 16 * 1024).await,
        Err(HttpFailure::TooLarge)
    );
    // Under the cap, the same server's body is read whole.
    let url = chunked_server(8 * 1024).await;
    let answer = ReqwestTemplateHttp::new()
        .get(url, 16 * 1024)
        .await
        .expect("an answer");
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body.len(), 8 * 1024);
}
