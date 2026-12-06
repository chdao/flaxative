//! Message sends with files and the presigned upload flow against `wiremock` (Text chat 5).
//!
//! Shapes: `fork:fluxer_api/src/api/channel/services/message/MessageRequestParser.ts`
//! (multipart), `AttachmentUploadService.ts` and `fork:fluxer_app/src/features/messaging/upload/`
//! (presigned), `fork:fluxer_api/src/api/attachment/AttachmentController.ts` (refresh-urls).

use std::io;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use fluxer_api::{
    ApiClient, ApiError, Exchange, Observer, Progress, RefreshedUrl, UploadBody, UploadFile,
};
use fluxer_proto::models::{
    AttachmentPayload, AttachmentPayloadId, CompleteUpload, CompleteUploadsRequest, PresignItem,
    PresignRequest, PresignResponse, UploadMode,
};
use fluxer_proto::{EditMessageRequest, SendMessageRequest, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MESSAGE_ATTACHMENTS: &str = include_str!("../../../fixtures/rest/message_attachments.json");
const MESSAGE_DEFAULT: &str = include_str!("../../../fixtures/rest/message_default.json");
const PRESIGNED_UPLOADS: &str = include_str!("../../../fixtures/rest/presigned_uploads.json");
const ATTACHMENTS_COMPLETE: &str = include_str!("../../../fixtures/rest/attachments_complete.json");
const REFRESH_URLS: &str = include_str!("../../../fixtures/rest/refresh_urls.json");

/// The host of the fixture's presigned URLs; tests point it at the mock server.
const FIXTURE_UPLOAD_ORIGIN: &str = "https://fluxer-uploads.s3.example.invalid";

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const CHANNEL: Snowflake = Snowflake(1_533_494_601_355_112_451);
const MESSAGE: Snowflake = Snowflake(1_569_823_346_768_498_692);
const MESSAGES_PATH: &str = "/api/v1/channels/1533494601355112451/messages";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

/// The signed-in client, with an observer that records the URL and bodies of every exchange
/// it is shown.
fn observed_client(server: &MockServer) -> (ApiClient, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let observer: Observer = Arc::new(move |exchange: &Exchange<'_>| {
        let request = exchange
            .request_body
            .map(|body| String::from_utf8_lossy(body).into_owned())
            .unwrap_or_default();
        let response = String::from_utf8_lossy(exchange.response_body).into_owned();
        sink.lock().expect("observer lock").push(format!(
            "{} {} {request} {response}",
            exchange.method, exchange.url
        ));
    });
    (client(server).with_observer(observer), seen)
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn no_progress() -> Progress {
    Arc::new(|_, _| {})
}

/// The `(sent, total)` pairs a progress hook was called with.
type ProgressCalls = Arc<Mutex<Vec<(u64, u64)>>>;

/// A progress hook and the calls it records.
fn recording_progress() -> (Progress, ProgressCalls) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&calls);
    let progress: Progress = Arc::new(move |sent, total| {
        sink.lock().expect("progress lock").push((sent, total));
    });
    (progress, calls)
}

/// A body made of `chunks`, delivered one at a time like the runtime's file reader.
fn chunked_body(chunks: &[&'static [u8]]) -> UploadBody {
    let items: Vec<io::Result<Bytes>> = chunks
        .iter()
        .map(|chunk| Ok(Bytes::from_static(chunk)))
        .collect();
    UploadBody::new(futures_util::stream::iter(items))
}

fn file(name: &str, content_type: &str, data: &'static [u8]) -> UploadFile {
    UploadFile {
        name: name.to_owned(),
        content_type: content_type.to_owned(),
        size: data.len() as u64,
        body: UploadBody::from_bytes(Bytes::from_static(data)),
    }
}

/// The presigned fixture with its upload URLs on the mock server.
fn presign_response(server: &MockServer) -> String {
    PRESIGNED_UPLOADS.replace(FIXTURE_UPLOAD_ORIGIN, &server.uri())
}

/// One part of a `multipart/form-data` body.
#[derive(Debug)]
struct FormPart {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    data: Vec<u8>,
}

/// Splits a `multipart/form-data` request into its parts (enough of RFC 7578 for what
/// reqwest writes: quoted `name` and `filename`, CRLF line ends).
fn form_parts(request: &Request) -> Vec<FormPart> {
    let content_type = request
        .headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .expect("content-type header");
    assert!(
        content_type.starts_with("multipart/form-data"),
        "content type {content_type}"
    );
    let boundary = content_type
        .split("boundary=")
        .nth(1)
        .expect("boundary")
        .trim_matches('"');
    let delimiter = format!("--{boundary}");
    let body = &request.body;
    let mut parts = Vec::new();
    let mut sections = split_bytes(body, delimiter.as_bytes());
    sections.remove(0); // preamble
    for section in sections {
        if section.starts_with(b"--") {
            break; // closing delimiter
        }
        let section = section.strip_prefix(b"\r\n").expect("CRLF after delimiter");
        let split = find(section, b"\r\n\r\n").expect("part headers end");
        let headers = String::from_utf8_lossy(&section[..split]).into_owned();
        let data = section[split + 4..]
            .strip_suffix(b"\r\n")
            .expect("CRLF before delimiter")
            .to_vec();
        let mut part = FormPart {
            name: String::new(),
            filename: None,
            content_type: None,
            data,
        };
        for line in headers.split("\r\n") {
            let lower = line.to_ascii_lowercase();
            if lower.starts_with("content-disposition:") {
                part.name = quoted(line, "name=").expect("part name");
                part.filename = quoted(line, "filename=");
            } else if lower.starts_with("content-type:") {
                part.content_type = Some(line["content-type:".len()..].trim().to_owned());
            }
        }
        parts.push(part);
    }
    parts
}

/// The quoted value after `key` (`name="x"` → `x`), not matching inside `filename=`.
fn quoted(line: &str, key: &str) -> Option<String> {
    let mut from = 0;
    while let Some(at) = line[from..].find(key) {
        let start = from + at;
        let preceded_ok = start == 0 || matches!(line.as_bytes()[start - 1], b' ' | b';');
        if preceded_ok {
            let rest = &line[start + key.len()..];
            let rest = rest.strip_prefix('"')?;
            let end = rest.find('"')?;
            return Some(rest[..end].to_owned());
        }
        from = start + key.len();
    }
    None
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn split_bytes<'a>(mut haystack: &'a [u8], needle: &[u8]) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    while let Some(at) = find(haystack, needle) {
        out.push(&haystack[..at]);
        haystack = &haystack[at + needle.len()..];
    }
    out.push(haystack);
    out
}

fn received(server_requests: &[Request], method_name: &str) -> Vec<Request> {
    server_requests
        .iter()
        .filter(|request| request.method.as_str() == method_name)
        .cloned()
        .collect()
}

fn assert_no_instance_headers(request: &Request) {
    for name in request.headers.keys() {
        let name = name.as_str().to_ascii_lowercase();
        assert_ne!(name, "authorization", "a presigned PUT carries no token");
        assert!(
            !name.starts_with("x-fluxer-"),
            "a presigned PUT carries no {name} header"
        );
    }
}

#[tokio::test]
async fn multipart_body_has_payload_json_and_indexed_files() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(MESSAGES_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, MESSAGE_ATTACHMENTS))
        .expect(1)
        .mount(&server)
        .await;

    let request = SendMessageRequest {
        content: "look".to_owned(),
        nonce: "n-0042".to_owned(),
        // The caller's ids are replaced by the part indices; the second file has no entry.
        attachments: vec![AttachmentPayload {
            id: AttachmentPayloadId::Index(7),
            filename: "SPOILER_cat.png".to_owned(),
            upload_filename: None,
            file_size: None,
            content_type: None,
            title: Some("SPOILER_cat.png".to_owned()),
            description: Some("a cat".to_owned()),
            flags: 8,
            duration: None,
            waveform: None,
        }],
        ..SendMessageRequest::default()
    };
    let files = vec![
        file("SPOILER_cat.png", "image/png", b"\x89PNG fake"),
        file("notes.txt", "text/plain", b"hello\r\n--not-a-boundary\r\n"),
    ];
    let message = client(&server)
        .send_message_with_files(CHANNEL, &request, files, no_progress())
        .await
        .expect("send with files");
    assert!(!message.attachments.is_empty());

    let requests = server.received_requests().await.expect("recording");
    let parts = form_parts(&requests[0]);
    let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
    assert_eq!(names, ["payload_json", "files[0]", "files[1]"]);

    let payload: Value = serde_json::from_slice(&parts[0].data).expect("payload_json is JSON");
    assert_eq!(
        payload,
        json!({
            "content": "look",
            "nonce": "n-0042",
            "attachments": [
                {"id": "0", "filename": "SPOILER_cat.png", "title": "SPOILER_cat.png",
                 "description": "a cat", "flags": 8},
                {"id": "1", "filename": "notes.txt", "flags": 0}
            ]
        })
    );
    assert_eq!(parts[1].filename.as_deref(), Some("SPOILER_cat.png"));
    assert_eq!(parts[1].content_type.as_deref(), Some("image/png"));
    assert_eq!(parts[1].data, b"\x89PNG fake");
    assert_eq!(parts[2].filename.as_deref(), Some("notes.txt"));
    assert_eq!(parts[2].content_type.as_deref(), Some("text/plain"));
    assert_eq!(parts[2].data, b"hello\r\n--not-a-boundary\r\n");
}

#[tokio::test]
async fn progress_reaches_total_monotonically() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(MESSAGES_PATH))
        .respond_with(json_body(200, MESSAGE_ATTACHMENTS))
        .mount(&server)
        .await;

    let first: [&'static [u8]; 3] = [&[1; 4096], &[2; 4096], &[3; 100]];
    let second: [&'static [u8]; 2] = [&[4; 5000], &[5; 7]];
    let files = vec![
        UploadFile {
            name: "a.bin".to_owned(),
            content_type: "application/octet-stream".to_owned(),
            size: 4096 + 4096 + 100,
            body: chunked_body(&first),
        },
        UploadFile {
            name: "b.bin".to_owned(),
            content_type: "application/octet-stream".to_owned(),
            size: 5007,
            body: chunked_body(&second),
        },
    ];
    let total = 4096 + 4096 + 100 + 5007;
    let (progress, calls) = recording_progress();
    let request = SendMessageRequest {
        nonce: "n-0043".to_owned(),
        ..SendMessageRequest::default()
    };
    client(&server)
        .send_message_with_files(CHANNEL, &request, files, progress)
        .await
        .expect("send with files");

    let calls = calls.lock().expect("progress lock").clone();
    assert!(
        calls.len() >= 2,
        "progress is reported as the body goes out: {calls:?}"
    );
    assert!(calls.iter().all(|&(_, t)| t == total));
    assert!(
        calls.windows(2).all(|pair| pair[0].0 <= pair[1].0),
        "monotonic: {calls:?}"
    );
    assert!(calls.iter().all(|&(sent, _)| sent <= total));
    assert_eq!(calls.last(), Some(&(total, total)));

    let requests = server.received_requests().await.expect("recording");
    let parts = form_parts(&requests[0]);
    assert_eq!(parts[1].data.len(), 4096 + 4096 + 100);
    assert_eq!(parts[2].data.len(), 5007);
}

#[tokio::test]
async fn presign_then_put_without_auth_then_send() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/attachments"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"attachments": [
            {"id": "0", "filename": "cat.png", "file_size": 48213, "content_type": "image/png"}
        ]})))
        .respond_with(json_body(200, &presign_response(&server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(
            "/attachments/uploads/1554245923565993984/8a1f3c/cat.png",
        ))
        .and(query_param("X-Amz-Signature", "deadbeef"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MESSAGES_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "nonce": "n-0044",
            "attachments": [{
                "id": "0", "filename": "cat.png",
                "upload_filename": "attachments/uploads/1554245923565993984/8a1f3c/cat.png",
                "file_size": 48213, "content_type": "image/png", "title": "cat.png", "flags": 0
            }]
        })))
        .respond_with(json_body(200, MESSAGE_ATTACHMENTS))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let plan: PresignResponse = api
        .presign_attachments(
            CHANNEL,
            &PresignRequest {
                attachments: vec![PresignItem {
                    id: 0,
                    filename: "cat.png".to_owned(),
                    file_size: 48213,
                    content_type: "image/png".to_owned(),
                }],
            },
        )
        .await
        .expect("presign");
    let upload = &plan.attachments[0];
    assert_eq!(upload.content_type, "image/png");
    let UploadMode::Singlepart { upload_url } = &upload.upload_mode else {
        panic!("the first fixture item is singlepart");
    };

    static DATA: [u8; 48213] = [7; 48213];
    let (progress, calls) = recording_progress();
    api.put_upload(
        upload_url,
        &upload.content_type,
        UploadBody::from_bytes(Bytes::from_static(&DATA)),
        DATA.len() as u64,
        progress,
    )
    .await
    .expect("put");
    assert_eq!(
        calls.lock().expect("progress lock").last(),
        Some(&(48213, 48213))
    );

    let requests = server.received_requests().await.expect("recording");
    let puts = received(&requests, "PUT");
    assert_eq!(puts.len(), 1);
    assert_no_instance_headers(&puts[0]);
    assert_eq!(
        puts[0]
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/png"),
        "the presigned URL signs the server's content type"
    );
    assert_eq!(puts[0].body.len(), 48213);

    let send = SendMessageRequest {
        nonce: "n-0044".to_owned(),
        attachments: vec![AttachmentPayload {
            id: AttachmentPayloadId::Index(upload.id),
            filename: "cat.png".to_owned(),
            upload_filename: Some(upload.upload_filename.clone()),
            file_size: Some(48213),
            content_type: Some(upload.content_type.clone()),
            title: Some("cat.png".to_owned()),
            description: None,
            flags: 0,
            duration: None,
            waveform: None,
        }],
        ..SendMessageRequest::default()
    };
    api.send_message(CHANNEL, &send).await.expect("send");
}

#[tokio::test]
async fn multipart_presign_parts_and_complete() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/attachments"))
        .respond_with(json_body(200, &presign_response(&server)))
        .mount(&server)
        .await;
    for part in ["1", "2"] {
        Mock::given(method("PUT"))
            .and(path("/x"))
            .and(query_param("partNumber", part))
            .respond_with(ResponseTemplate::new(200).insert_header("etag", "\"e\""))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path(
            "/api/v1/channels/1533494601355112451/attachments/complete",
        ))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"uploads": [{
            "upload_filename": "attachments/uploads/1554245923565993984/9b2e4d/talk.mp4",
            "upload_id": "2~mUlTiPaRtUpLoAdId"
        }]})))
        .respond_with(json_body(200, ATTACHMENTS_COMPLETE))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let plan = api
        .presign_attachments(
            CHANNEL,
            &PresignRequest {
                attachments: vec![PresignItem {
                    id: 1,
                    filename: "talk.mp4".to_owned(),
                    file_size: 20_971_520,
                    content_type: "video/mp4".to_owned(),
                }],
            },
        )
        .await
        .expect("presign");
    let upload = &plan.attachments[1];
    let UploadMode::Multipart {
        upload_id,
        part_size,
        parts,
    } = &upload.upload_mode
    else {
        panic!("the second fixture item is multipart");
    };
    assert_eq!(*part_size, 10_485_760);
    for part in parts {
        let chunk = Bytes::from(vec![u8::try_from(part.part_number).expect("small"); 1024]);
        api.put_upload_part(&part.upload_url, chunk)
            .await
            .expect("part");
    }
    api.complete_uploads(
        CHANNEL,
        &CompleteUploadsRequest {
            uploads: vec![CompleteUpload {
                upload_filename: upload.upload_filename.clone(),
                upload_id: upload_id.clone(),
            }],
        },
    )
    .await
    .expect("complete");

    let requests = server.received_requests().await.expect("recording");
    let puts = received(&requests, "PUT");
    assert_eq!(puts.len(), 2);
    for put in &puts {
        assert_no_instance_headers(put);
        assert_eq!(put.body.len(), 1024);
    }
}

#[tokio::test]
async fn put_error_has_no_url_in_message() {
    let server = MockServer::start().await;
    // S3 answers a bad signature with an XML body that echoes the request.
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(403).set_body_string(
            "<Error><Code>SignatureDoesNotMatch</Code><StringToSign>X-Amz-Signature=secret</StringToSign></Error>",
        ))
        .mount(&server)
        .await;
    let api = client(&server);
    let url = SecretString::from(format!(
        "{}/attachments/uploads/1/2/cat.png?X-Amz-Signature=secret",
        server.uri()
    ));

    let error = api
        .put_upload(
            &url,
            "image/png",
            UploadBody::from_bytes(Bytes::from_static(b"png")),
            3,
            no_progress(),
        )
        .await
        .expect_err("403");
    assert!(
        matches!(error, ApiError::Http { status: 403, .. }),
        "{error:?}"
    );
    let part_error = api
        .put_upload_part(&url, Bytes::from_static(b"part"))
        .await
        .expect_err("403");

    // Nothing listens on port 9 of localhost: a transport error.
    let unreachable = SecretString::from(
        "http://127.0.0.1:9/attachments/uploads/1/2/cat.png?X-Amz-Signature=secret",
    );
    let transport = api
        .put_upload(
            &unreachable,
            "image/png",
            UploadBody::from_bytes(Bytes::from_static(b"png")),
            3,
            no_progress(),
        )
        .await
        .expect_err("connection refused");
    assert!(matches!(transport, ApiError::Transport(_)), "{transport:?}");
    let part_transport = api
        .put_upload_part(&unreachable, Bytes::from_static(b"part"))
        .await
        .expect_err("connection refused");

    for error in [&error, &part_error, &transport, &part_transport] {
        for text in [error.to_string(), format!("{error:?}")] {
            assert!(!text.contains("secret"), "{text}");
            assert!(!text.contains("cat.png"), "{text}");
            assert!(!text.contains("attachments/uploads"), "{text}");
        }
    }
}

#[tokio::test]
async fn observer_never_sees_upload_urls() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/attachments"))
        .respond_with(json_body(200, &presign_response(&server)))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(
            "/api/v1/channels/1533494601355112451/attachments/complete",
        ))
        .respond_with(json_body(200, ATTACHMENTS_COMPLETE))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/attachments/refresh-urls"))
        .respond_with(json_body(200, REFRESH_URLS))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MESSAGES_PATH))
        .respond_with(json_body(200, MESSAGE_ATTACHMENTS))
        .mount(&server)
        .await;

    let (api, seen) = observed_client(&server);
    let plan = api
        .presign_attachments(
            CHANNEL,
            &PresignRequest {
                attachments: vec![PresignItem {
                    id: 0,
                    filename: "cat.png".to_owned(),
                    file_size: 3,
                    content_type: "image/png".to_owned(),
                }],
            },
        )
        .await
        .expect("presign");
    for upload in &plan.attachments {
        match &upload.upload_mode {
            UploadMode::Singlepart { upload_url } => api
                .put_upload(
                    upload_url,
                    &upload.content_type,
                    UploadBody::from_bytes(Bytes::from_static(b"png")),
                    3,
                    no_progress(),
                )
                .await
                .expect("put"),
            UploadMode::Multipart { parts, .. } => {
                for part in parts {
                    api.put_upload_part(&part.upload_url, Bytes::from_static(b"part"))
                        .await
                        .expect("part");
                }
            }
        }
    }
    api.complete_uploads(
        CHANNEL,
        &CompleteUploadsRequest {
            uploads: vec![CompleteUpload {
                upload_filename: "attachments/uploads/1554245923565993984/9b2e4d/talk.mp4"
                    .to_owned(),
                upload_id: "2~mUlTiPaRtUpLoAdId".to_owned(),
            }],
        },
    )
    .await
    .expect("complete");
    let attachment_url =
        Url::parse("https://fluxer.forked.io/media/attachments/1533494601355112451/1569899999000000001/settings-panel.png?ex=6935b1c0&is=69346040&hm=4f1d")
            .expect("url");
    api.refresh_attachment_urls(&[attachment_url])
        .await
        .expect("refresh");
    api.send_message_with_files(
        CHANNEL,
        &SendMessageRequest {
            nonce: "n-0045".to_owned(),
            ..SendMessageRequest::default()
        },
        vec![file("cat.png", "image/png", b"png")],
        no_progress(),
    )
    .await
    .expect("send with files");

    let seen = seen.lock().expect("observer lock");
    assert!(
        seen.is_empty(),
        "upload calls are not shown to the observer: {seen:?}"
    );
}

#[tokio::test]
async fn edit_with_flags_suppresses_embeds() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/channels/1533494601355112451/messages/1569823346768498692",
        ))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"flags": 4})))
        .respond_with(json_body(200, MESSAGE_DEFAULT))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .edit_message(
            CHANNEL,
            MESSAGE,
            &EditMessageRequest {
                content: None,
                flags: Some(4),
                attachments: None,
                allowed_mentions: None,
            },
        )
        .await
        .expect("edit");
}

/// Answers `refresh-urls` the way the server does: one entry per URL, in order.
struct EchoRefresh;

impl Respond for EchoRefresh {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).expect("JSON body");
        let urls = body["attachment_urls"].as_array().expect("attachment_urls");
        let refreshed: Vec<Value> = urls
            .iter()
            .map(|url| {
                let url = url.as_str().expect("string");
                json!({"original": url, "refreshed": format!("{url}&fresh=1")})
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "refreshed_urls": refreshed }))
    }
}

#[tokio::test]
async fn refresh_urls_shape() {
    let server = MockServer::start().await;
    let fixture: Value = serde_json::from_str(REFRESH_URLS).expect("refresh_urls.json");
    let originals: Vec<Url> = fixture["refreshed_urls"]
        .as_array()
        .expect("refreshed_urls")
        .iter()
        .map(|entry| Url::parse(entry["original"].as_str().expect("original")).expect("url"))
        .collect();
    Mock::given(method("POST"))
        .and(path("/api/v1/attachments/refresh-urls"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "attachment_urls": originals.iter().map(Url::as_str).collect::<Vec<_>>()
        })))
        .respond_with(json_body(200, REFRESH_URLS))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let refreshed: Vec<RefreshedUrl> = api
        .refresh_attachment_urls(&originals)
        .await
        .expect("refresh");
    assert_eq!(refreshed.len(), 2);
    assert_eq!(refreshed[0].original, originals[0].as_str());
    assert!(refreshed[0].refreshed.contains("ex=6940d2a8"));
    // A URL that is not one of the instance's comes back unchanged.
    assert_eq!(refreshed[1].refreshed, refreshed[1].original);
    // Signed URLs are credentials.
    assert!(!format!("{:?}", refreshed[0]).contains("hm="));

    // Nothing to refresh: no request.
    assert!(
        api.refresh_attachment_urls(&[])
            .await
            .expect("empty")
            .is_empty()
    );
}

#[tokio::test]
async fn refresh_urls_batches_of_fifty_in_order() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/attachments/refresh-urls"))
        .respond_with(EchoRefresh)
        .expect(3)
        .mount(&server)
        .await;

    let urls: Vec<Url> = (0..120)
        .map(|n| {
            Url::parse(&format!(
                "https://fluxer.forked.io/media/attachments/1/{n}/f.png?ex=1"
            ))
            .expect("url")
        })
        .collect();
    let refreshed = client(&server)
        .refresh_attachment_urls(&urls)
        .await
        .expect("refresh");
    assert_eq!(refreshed.len(), 120);
    for (url, entry) in urls.iter().zip(&refreshed) {
        assert_eq!(entry.original, url.as_str());
        assert_eq!(entry.refreshed, format!("{url}&fresh=1"));
    }
    let requests = server.received_requests().await.expect("recording");
    let sizes: Vec<usize> = requests
        .iter()
        .map(|request| {
            let body: Value = serde_json::from_slice(&request.body).expect("JSON");
            body["attachment_urls"].as_array().expect("array").len()
        })
        .collect();
    assert_eq!(sizes, [50, 50, 20]);
}

#[tokio::test]
async fn delete_attachment_path() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(
            "/api/v1/channels/1533494601355112451/messages/1569823346768498692/attachments/1569899999000000001",
        ))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .delete_attachment(CHANNEL, MESSAGE, Snowflake(1_569_899_999_000_000_001))
        .await
        .expect("delete attachment");
}

#[tokio::test]
async fn send_429_surfaces_rate_limited() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(MESSAGES_PATH))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "2")
                .set_body_json(
                    json!({"code": "RATE_LIMITED", "message": "slow down", "retry_after": 2}),
                ),
        )
        .expect(2)
        .mount(&server)
        .await;

    let api = client(&server);
    let plain = api
        .send_message(
            CHANNEL,
            &SendMessageRequest {
                content: "hi".to_owned(),
                nonce: "n-0046".to_owned(),
                ..SendMessageRequest::default()
            },
        )
        .await
        .expect_err("429");
    assert!(
        matches!(plain, ApiError::RateLimited { retry_after } if retry_after.as_secs() == 2),
        "{plain:?}"
    );

    let with_files = api
        .send_message_with_files(
            CHANNEL,
            &SendMessageRequest {
                nonce: "n-0047".to_owned(),
                ..SendMessageRequest::default()
            },
            vec![file("cat.png", "image/png", b"png")],
            no_progress(),
        )
        .await
        .expect_err("429");
    assert!(
        matches!(with_files, ApiError::RateLimited { .. }),
        "{with_files:?}"
    );
    // Neither send is repeated: exactly two requests reached the server (`expect(2)`).
}

#[test]
fn upload_body_and_file_debug_hide_content() {
    let body = UploadBody::from_bytes(Bytes::from_static(b"secret-bytes"));
    assert!(!format!("{body:?}").contains("secret-bytes"));
    let upload = file("cat.png", "image/png", b"secret-bytes");
    let text = format!("{upload:?}");
    assert!(!text.contains("secret-bytes"));
    assert!(text.contains("cat.png"));
}
